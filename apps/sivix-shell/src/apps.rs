//! Installed apps, running windows and app icons — Mirage's logic, without egui.
//!
//! App ids use Mirage's scheme ("app:<AppsFolder parsing name>", "path:<file>",
//! "url:<uri>") plus "exe:<path>" for running programs that aren't in Start.
//! Enumerating Start's app list and extracting icons are slow COM calls, so both run
//! on their own STA thread and post WM_APPS when results are ready.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use sivix_platform::shell::{self, AppEntry};
use sivix_platform::sys::{self, WinInfo};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const APPS_CATALOG: usize = 0;
pub const APPS_ICON: usize = 1;
/// Window snapshots for the Activities overview are ready (see `grab`).
pub const APPS_THUMB: usize = 2;

#[derive(Default)]
pub struct Catalog {
    pub apps: Vec<AppEntry>,
    by_parsing: HashMap<String, usize>,
    by_exe: HashMap<String, usize>,
    by_aumid: HashMap<String, usize>,
}

impl Catalog {
    pub fn new(apps: Vec<AppEntry>) -> Self {
        let mut c = Catalog::default();
        for (i, a) in apps.iter().enumerate() {
            c.by_parsing.insert(a.parsing.to_lowercase(), i);
            if let Some(e) = &a.exe {
                c.by_exe.entry(e.clone()).or_insert(i);
            }
            if let Some(id) = &a.aumid {
                c.by_aumid.entry(id.to_lowercase()).or_insert(i);
            }
        }
        c.apps = apps;
        c
    }

    pub fn is_loaded(&self) -> bool {
        !self.apps.is_empty()
    }

    /// Which app a window belongs to: (id, display name). Same rules as Mirage's dock.
    pub fn identify(&self, w: &WinInfo) -> (String, String) {
        let hit = w
            .aumid
            .as_ref()
            .and_then(|a| {
                let a = a.to_lowercase();
                self.by_aumid.get(&a).or_else(|| self.by_parsing.get(&a))
            })
            .or_else(|| self.by_exe.get(&w.exe));
        if let Some(&i) = hit {
            let a = &self.apps[i];
            return (format!("app:{}", a.parsing), a.name.clone());
        }
        let stem = std::path::Path::new(&w.exe)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let name = if stem.is_empty() {
            w.title.clone()
        } else {
            pretty(&stem)
        };
        (format!("exe:{}", w.exe), name)
    }

    pub fn name_for(&self, id: &str) -> String {
        if let Some(p) = id.strip_prefix("app:") {
            if let Some(&i) = self.by_parsing.get(&p.to_lowercase()) {
                return self.apps[i].name.clone();
            }
        }
        let path = id.split_once(':').map(|(_, p)| p).unwrap_or(id);
        std::path::Path::new(path)
            .file_stem()
            .map(|s| pretty(&s.to_string_lossy()))
            .unwrap_or_else(|| path.to_string())
    }

    /// Executable behind an id, for matching windows to pinned non-Start entries.
    pub fn exe_for(&self, id: &str) -> Option<String> {
        if let Some(p) = id.strip_prefix("app:") {
            return self
                .by_parsing
                .get(&p.to_lowercase())
                .and_then(|&i| self.apps[i].exe.clone());
        }
        let p = id
            .strip_prefix("path:")
            .or_else(|| id.strip_prefix("exe:"))?;
        let l = p.to_lowercase();
        l.ends_with(".exe").then_some(l)
    }

    pub fn find_by_name(&self, name: &str) -> Option<String> {
        self.apps
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .map(|a| format!("app:{}", a.parsing))
    }
}

fn pretty(stem: &str) -> String {
    let mut c = stem.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Where the shell can get an icon for an id.
pub fn icon_source(id: &str) -> String {
    if let Some(p) = id.strip_prefix("app:") {
        shell::appsfolder_path(p)
    } else {
        id.split_once(':')
            .map(|(_, p)| p.to_string())
            .unwrap_or_else(|| id.to_string())
    }
}

pub fn launch(id: &str) -> bool {
    if let Some(p) = id.strip_prefix("app:") {
        sys::launch_appsfolder(p)
    } else if let Some(u) = id.strip_prefix("url:") {
        sys::shell_open(u, None)
    } else {
        let p = id.split_once(':').map(|(_, p)| p).unwrap_or(id);
        sys::shell_open(p, None)
    }
}

/// A decoded icon ready for the GPU: premultiplied BGRA.
pub struct IconPixels {
    pub id: String,
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}

fn to_bgra_premul(px: &shell::Rgba) -> Vec<u8> {
    let mut out = Vec::with_capacity(px.pixels.len());
    for p in px.pixels.chunks_exact(4) {
        let (r, g, b, a) = (p[0] as u32, p[1] as u32, p[2] as u32, p[3] as u32);
        if px.premultiplied {
            out.extend_from_slice(&[b as u8, g as u8, r as u8, a as u8]);
        } else {
            let m = |c: u32| ((c * a + 127) / 255) as u8;
            out.extend_from_slice(&[m(b), m(g), m(r), a as u8]);
        }
    }
    out
}

/// Background loader for the app list and icons.
pub struct Loader {
    icon_tx: Sender<(String, u32)>,
    pub catalog: Arc<Mutex<Option<Vec<AppEntry>>>>,
    pub icons: Arc<Mutex<Vec<IconPixels>>>,
}

impl Loader {
    pub fn start(notify: HWND, msg: u32) -> Self {
        let catalog = Arc::new(Mutex::new(None));
        let icons = Arc::new(Mutex::new(Vec::new()));
        let target = notify.0 as isize;
        let post = move |kind: usize| unsafe {
            let _ = PostMessageW(Some(HWND(target as *mut _)), msg, WPARAM(kind), LPARAM(0));
        };
        {
            let c = catalog.clone();
            let _ = std::thread::Builder::new()
                .name("sivix-catalog".into())
                .spawn(move || {
                    shell::com_init();
                    let apps = shell::enumerate_apps();
                    *c.lock().unwrap() = Some(apps);
                    post(APPS_CATALOG);
                });
        }
        let (icon_tx, icon_rx) = channel::<(String, u32)>();
        {
            let out = icons.clone();
            let _ = std::thread::Builder::new()
                .name("sivix-icons".into())
                .spawn(move || {
                    shell::com_init();
                    while let Ok((id, size)) = icon_rx.recv() {
                        if let Some(px) = shell::shell_icon(&icon_source(&id), size as i32) {
                            out.lock().unwrap().push(IconPixels {
                                id,
                                w: px.width as u32,
                                h: px.height as u32,
                                bgra: to_bgra_premul(&px),
                            });
                            post(APPS_ICON);
                        }
                    }
                });
        }
        Self {
            icon_tx,
            catalog,
            icons,
        }
    }

    pub fn request_icon(&self, id: &str, size_px: u32) {
        let _ = self.icon_tx.send((id.to_string(), size_px));
    }
}

/// Running app windows grouped by app id, in first-seen (z-order) order.
pub fn running(catalog: &Catalog) -> Vec<(String, String, Vec<WinInfo>)> {
    let mut out: Vec<(String, String, Vec<WinInfo>)> = Vec::new();
    for w in sys::list_app_windows() {
        let (id, name) = catalog.identify(&w);
        match out.iter_mut().find(|(i, _, _)| *i == id) {
            Some(e) => e.2.push(w),
            None => out.push((id, name, vec![w])),
        }
    }
    out
}
