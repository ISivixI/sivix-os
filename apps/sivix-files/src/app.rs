//! The Files window: state, geometry and drawing. Input lives in `input.rs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sivix_compositor::{now_seconds, Align, Color, FrameClock, Gpu, Layer, Painter, WindowTarget, Weight};
use sivix_files_core::fmt::{human_size, item_count, when, Stamp};
use sivix_files_core::{
    breadcrumbs, folder_style, read_dir, search, sort_entries, Entry, History, Kind, Layout,
    Rect, Selection, SortKey, TextEdit, ViewMode,
};
use sivix_theme::motion::Animated;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

use crate::icons::{self, fit, Pic};
use crate::shellops::{self, Drive, Places};
use crate::theme::*;
use crate::thumbs::{Done, Job, Worker};

pub const STARRED: &str = "sivix:starred";

pub fn is_starred(p: &Path) -> bool {
    p.as_os_str() == STARRED
}

// --- What the pointer is over ---------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    None,
    Back,
    Forward,
    Up,
    Crumb(usize),
    Pill,
    Field,
    SearchBtn,
    Refresh,
    ViewBtn,
    MenuBtn,
    Min,
    Max,
    Close,
    Side(usize),
    Item(usize),
    Blank,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    List,
    Search,
    Path,
    Rename,
}

pub struct Rename {
    pub path: PathBuf,
    pub old: String,
    pub te: TextEdit,
}

#[derive(Default, Clone, Copy)]
pub struct Dirty {
    pub side: bool,
    pub header: bool,
    pub content: bool,
    pub status: bool,
    /// Sizes or positions changed.
    pub layout: bool,
    /// Opacity/offset animations need applying.
    pub anim: bool,
}

impl Dirty {
    pub fn all() -> Self {
        Self {
            side: true,
            header: true,
            content: true,
            status: true,
            layout: true,
            anim: true,
        }
    }
}

pub enum Thumb {
    Pending,
    Missing,
    Ready {
        w: u32,
        h: u32,
        bgra: Vec<u8>,
        bmp: Option<ID2D1Bitmap1>,
    },
}

// --- Geometry -------------------------------------------------------------------------

pub struct Geom {
    pub back: Rect,
    pub fwd: Rect,
    pub up: Rect,
    pub refresh: Rect,
    pub pill: Rect,
    pub field: Option<Rect>,
    pub search: Rect,
    pub view: Rect,
    pub menu: Rect,
    pub min: Rect,
    pub max: Rect,
    pub close: Rect,
}

pub enum Target {
    Path(PathBuf),
    Trash,
    None,
}

pub struct SideEntry {
    pub rect: Rect,
    pub label: String,
    pub icon: &'static str,
    pub tint: Color,
    pub target: Target,
    pub drive: Option<(f32, String)>,
    pub heading: bool,
}

pub const SIDE_ITEM_H: f32 = 38.0;
const BTN: f32 = 36.0;

// --- The app --------------------------------------------------------------------------

pub enum Count {
    Pending,
    Done(Option<usize>),
}

#[derive(Default)]
pub struct Caches {
    pub thumbs: HashMap<PathBuf, Thumb>,
    pub counts: HashMap<PathBuf, Count>,
}

pub struct Gfx {
    pub gpu: Gpu,
    pub target: WindowTarget,
    pub clock: FrameClock,
    pub side: Layer,
    pub header: Layer,
    pub content: Layer,
    pub status: Layer,
    pub cache: Caches,
}

pub struct State {
    pub hwnd: HWND,
    pub scale: f32,
    /// Client size in physical pixels.
    pub pw: u32,
    pub ph: u32,
    pub maximized: bool,
    /// Window size (logical px) while not maximized, kept for the saved preferences.
    pub norm_size: Option<(u32, u32)>,
    pub places: Places,
    pub drives: Vec<Drive>,
    pub starred: Vec<PathBuf>,
    pub hist: History,
    pub all: Vec<Entry>,
    pub items: Vec<Entry>,
    pub folders: usize,
    pub layout: Layout,
    pub load_error: Option<String>,
    pub sel: Selection,
    pub hover: Hit,
    pub mouse_down: Option<Hit>,
    pub mode: ViewMode,
    pub sort: SortKey,
    pub asc: bool,
    pub show_hidden: bool,
    pub scroll: Animated,
    pub focus: Focus,
    pub search: Option<TextEdit>,
    pub path_edit: Option<TextEdit>,
    pub rename: Option<Rename>,
    pub caret_on: bool,
    pub entering: Animated,
    pub open_anim: Animated,
    pub purge_pending: bool,
    pub purge_all: bool,
    pub worker: Worker,
    pub free: Option<u64>,
    pub now: Stamp,
    pub reveal: Option<String>,
    pub pending_high: Option<u16>,
    pub last_frame: Option<f64>,
    pub dirty: Dirty,
    pub tracking: bool,
    /// A context menu to show once no borrow of the app is held (menus run a nested loop).
    pub menu_req: Option<(Vec<sivix_platform::sys::MenuItem>, i32, i32)>,
    /// Messages for the user, shown the same way.
    pub notices: Vec<String>,
}

pub struct App {
    pub gfx: Gfx,
    pub st: State,
}

impl State {
    pub fn lw(&self) -> f32 {
        self.pw as f32 / self.scale
    }
    pub fn lh(&self) -> f32 {
        self.ph as f32 / self.scale
    }
    pub fn view_w(&self) -> f32 {
        (self.lw() - SIDE_W).max(100.0)
    }
    pub fn view_h(&self) -> f32 {
        (self.lh() - HEADER_H - STATUS_H).max(100.0)
    }
    pub fn loc(&self) -> &Path {
        self.hist.current()
    }
    pub fn max_scroll(&self) -> f32 {
        (self.layout.content_height() - self.view_h()).max(0.0)
    }

    pub fn geom(&self) -> Geom {
        let w = self.lw();
        let y = (HEADER_H - BTN) / 2.0;
        let r = |x: f32| Rect::new(x, y, BTN, BTN);
        let close = r(w - 10.0 - BTN);
        let max = r(close.x - BTN);
        let min = r(max.x - BTN);
        let menu = r(min.x - 14.0 - BTN);
        let view = r(menu.x - BTN - 2.0);
        let search = r(view.x - BTN - 2.0);
        let x0 = SIDE_W + 16.0;
        let back = r(x0);
        let fwd = r(x0 + BTN + 2.0);
        let up = r(x0 + 2.0 * (BTN + 2.0));
        let refresh = r(x0 + 3.0 * (BTN + 2.0));
        let left = refresh.x + BTN + 12.0;
        let field = self
            .search
            .is_some()
            .then(|| Rect::new(search.x - 8.0 - 230.0, y, 230.0, BTN));
        let right = field.map(|f| f.x).unwrap_or(search.x) - 10.0;
        Geom {
            back,
            fwd,
            up,
            refresh,
            pill: Rect::new(left, y, (right - left).max(80.0), BTN),
            field,
            search,
            view,
            menu,
            min,
            max,
            close,
        }
    }

    /// Clickable path segments, laid out inside the pill (window coordinates).
    pub fn crumb_rects(&self, gpu: &Gpu) -> Vec<(Rect, PathBuf, String)> {
        let g = self.geom();
        let loc = self.loc().to_path_buf();
        let list: Vec<(String, PathBuf)> = if is_starred(&loc) {
            vec![("Starred".to_string(), loc.clone())]
        } else {
            breadcrumbs(&loc, Some(&self.places.home))
        };
        let size = 14.0;
        let sep = 18.0;
        let widths: Vec<f32> = list
            .iter()
            .map(|(n, _)| gpu.fonts.measure(n, size, Weight::Medium).0 + 16.0)
            .collect();
        let avail = g.pill.w - 20.0;
        // Too long: drop the leading segments (the full path is one click away).
        let mut start = 0;
        let total = |s: usize| widths[s..].iter().sum::<f32>() + sep * (widths.len() - s) as f32;
        while start + 1 < list.len() && total(start) > avail {
            start += 1;
        }
        let mut x = g.pill.x + 10.0;
        let mut out = Vec::new();
        for i in start..list.len() {
            out.push((
                Rect::new(x, g.pill.y + 4.0, widths[i], g.pill.h - 8.0),
                list[i].1.clone(),
                list[i].0.clone(),
            ));
            x += widths[i] + sep;
        }
        out
    }

    pub fn side_list(&self) -> Vec<SideEntry> {
        let mut v = Vec::new();
        let mut y = 76.0;
        let mut add = |v: &mut Vec<SideEntry>, label: &str, icon: &'static str, tint: u32, target: Target| {
            v.push(SideEntry {
                rect: Rect::new(10.0, y, SIDE_W - 20.0, SIDE_ITEM_H),
                label: label.to_string(),
                icon,
                tint: Color::hex(tint),
                target,
                drive: None,
                heading: false,
            });
            y += SIDE_ITEM_H + 2.0;
        };
        let p = &self.places;
        add(
            &mut v,
            "Recent",
            "document-open-recent",
            0xb9b9c2,
            Target::Path(recent_dir()),
        );
        add(&mut v, "Starred", "starred", 0xf5c211, Target::Path(PathBuf::from(STARRED)));
        add(&mut v, "Home", "user-home", 0x62a0ea, Target::Path(p.home.clone()));
        let named: [(&str, &'static str, &Option<PathBuf>); 6] = [
            ("Desktop", "user-desktop", &p.desktop),
            ("Documents", "folder-documents", &p.documents),
            ("Downloads", "folder-download", &p.downloads),
            ("Music", "folder-music", &p.music),
            ("Pictures", "folder-pictures", &p.pictures),
            ("Videos", "folder-videos", &p.videos),
        ];
        for (label, icon, path) in named {
            if let Some(path) = path {
                let tint = folder_style(label).map(|s| s.0).unwrap_or(0x62a0ea);
                add(&mut v, label, icon, tint, Target::Path(path.clone()));
            }
        }
        add(&mut v, "Trash", "user-trash", 0xb9b9c2, Target::Trash);
        if !self.drives.is_empty() {
            y += 14.0;
            v.push(SideEntry {
                rect: Rect::new(10.0, y, SIDE_W - 20.0, 22.0),
                label: "DEVICES".into(),
                icon: "",
                tint: Color::WHITE,
                target: Target::None,
                drive: None,
                heading: true,
            });
            y += 28.0;
            for d in &self.drives {
                let used = if d.total > 0 {
                    1.0 - d.free as f32 / d.total as f32
                } else {
                    0.0
                };
                let free = format!("{} free", human_size(d.free));
                v.push(SideEntry {
                    rect: Rect::new(10.0, y, SIDE_W - 20.0, 56.0),
                    label: d.label.clone(),
                    icon: if d.removable {
                        "drive-removable-media"
                    } else {
                        "drive-harddisk"
                    },
                    tint: Color::hex(0xb9b9c2),
                    target: Target::Path(d.root.clone()),
                    drive: Some((used, free)),
                    heading: false,
                });
                y += 58.0;
            }
        }
        v
    }

    pub fn hit_at(&self, gpu: &Gpu, x: f32, y: f32) -> Hit {
        let (w, h) = (self.lw(), self.lh());
        if x < 0.0 || y < 0.0 || x >= w || y >= h {
            return Hit::None;
        }
        if x < SIDE_W {
            for (i, e) in self.side_list().iter().enumerate() {
                if !e.heading && e.rect.contains(x, y) {
                    return Hit::Side(i);
                }
            }
            return Hit::None;
        }
        if y < HEADER_H {
            let g = self.geom();
            for (r, hit) in [
                (g.back, Hit::Back),
                (g.fwd, Hit::Forward),
                (g.up, Hit::Up),
                (g.refresh, Hit::Refresh),
                (g.search, Hit::SearchBtn),
                (g.view, Hit::ViewBtn),
                (g.menu, Hit::MenuBtn),
                (g.min, Hit::Min),
                (g.max, Hit::Max),
                (g.close, Hit::Close),
            ] {
                if r.contains(x, y) {
                    return hit;
                }
            }
            if g.field.is_some_and(|f| f.contains(x, y)) {
                return Hit::Field;
            }
            if g.pill.contains(x, y) {
                for (i, (r, _, _)) in self.crumb_rects(gpu).iter().enumerate() {
                    if r.contains(x, y) {
                        return Hit::Crumb(i);
                    }
                }
                return Hit::Pill;
            }
            return Hit::None;
        }
        if y < h - STATUS_H {
            let cy = y - HEADER_H + self.scroll.value();
            return match self.layout.hit(x - SIDE_W, cy) {
                Some(i) => Hit::Item(i),
                None => Hit::Blank,
            };
        }
        Hit::None
    }

    // --- Items ------------------------------------------------------------------------

    pub fn relayout(&mut self) {
        let files = self.items.len() - self.folders;
        self.layout = Layout::new(self.mode, self.view_w(), self.folders, files);
        let m = self.max_scroll();
        if self.scroll.target() > m {
            self.scroll.snap(m);
        }
        self.dirty.content = true;
        self.dirty.status = true;
    }

    /// Rebuilds the visible list from `all` (after sorting, searching or reloading).
    pub fn refilter(&mut self) {
        self.items = match self.search.as_ref().filter(|s| !s.is_empty()) {
            Some(q) => search(&self.all, &q.text())
                .into_iter()
                .map(|i| self.all[i].clone())
                .collect(),
            None => self.all.clone(),
        };
        self.folders = self.items.iter().take_while(|e| e.is_dir).count();
        self.sel.retain_below(self.items.len());
        self.relayout();
    }

    pub fn resort(&mut self) {
        sort_entries(&mut self.all, self.sort, self.asc);
        self.refilter();
    }

    pub fn read_location(&self, loc: &Path) -> Result<Vec<Entry>, String> {
        if is_starred(loc) {
            return Ok(self
                .starred
                .iter()
                .filter_map(|p| std::fs::metadata(p).ok().map(|m| Entry::new(p, &m)))
                .collect());
        }
        read_dir(loc, self.show_hidden).map_err(|e| match e.kind() {
            std::io::ErrorKind::PermissionDenied => "You don't have permission to open this folder.".into(),
            std::io::ErrorKind::NotFound => "This folder no longer exists.".into(),
            _ => e.to_string(),
        })
    }

    /// Loads the current history location into the list.
    pub fn load_current(&mut self, keep_scroll: bool) {
        let loc = self.loc().to_path_buf();
        let selected: Vec<String> = self
            .sel
            .indices()
            .iter()
            .filter_map(|&i| self.items.get(i).map(|e| e.name.clone()))
            .collect();
        match self.read_location(&loc) {
            Ok(v) => {
                self.all = v;
                self.load_error = None;
            }
            Err(e) => {
                self.all.clear();
                self.load_error = Some(e);
            }
        }
        if !keep_scroll {
            // Queued jobs for the old folder are dropped, so forget they were requested.
            self.worker.new_folder();
            self.purge_pending = true;
        }
        self.free = if is_starred(&loc) {
            None
        } else {
            shellops::disk_space(&loc).map(|d| d.0)
        };
        self.now = shellops::now();
        let scroll = self.scroll.value();
        self.sel.clear();
        self.rename = None;
        if self.focus == Focus::Rename {
            self.focus = Focus::List;
        }
        sort_entries(&mut self.all, self.sort, self.asc);
        self.refilter();
        if keep_scroll {
            for name in &selected {
                if let Some(i) = self.items.iter().position(|e| &e.name == name) {
                    self.sel.click(i, true, false);
                }
            }
            let m = self.max_scroll();
            self.scroll.snap(scroll.min(m));
        } else {
            self.scroll.snap(0.0);
            if let Some(name) = self.reveal.take() {
                if let Some(i) = self.items.iter().position(|e| e.name == name) {
                    self.sel.select_only(i);
                    let y = self.layout.scroll_to_show(i, 0.0, self.view_h());
                    self.scroll.snap(y);
                }
            }
        }
        self.dirty = Dirty::all();
    }

    pub fn selected_entries(&self) -> Vec<&Entry> {
        self.sel
            .indices()
            .into_iter()
            .filter_map(|i| self.items.get(i))
            .collect()
    }

    pub fn status_left(&self) -> String {
        let sel = self.selected_entries();
        if sel.is_empty() {
            return String::new();
        }
        let files: u64 = sel.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
        let has_files = sel.iter().any(|e| !e.is_dir);
        if has_files {
            format!("{} selected, {}", sel.len(), human_size(files))
        } else {
            format!("{} selected", sel.len())
        }
    }

    pub fn status_right(&self) -> String {
        let mut s = item_count(self.items.len());
        if let Some(f) = self.free {
            s.push_str(&format!(" · {} free", human_size(f)));
        }
        s
    }

    pub fn is_starred_path(&self, p: &Path) -> bool {
        self.starred.iter().any(|s| s == p)
    }
}

pub fn recent_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(|a| PathBuf::from(a).join("Microsoft\\Windows\\Recent"))
        .unwrap_or_default()
}

pub fn starred_file() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(|a| PathBuf::from(a).join("SivixFiles\\starred.json"))
        .unwrap_or_default()
}

pub fn load_starred() -> Vec<PathBuf> {
    std::fs::read_to_string(starred_file())
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .map(|v| v.into_iter().map(PathBuf::from).collect())
        .unwrap_or_default()
}

pub fn save_starred(v: &[PathBuf]) {
    let f = starred_file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let list: Vec<String> = v.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    if let Ok(t) = serde_json::to_string_pretty(&list) {
        let _ = std::fs::write(f, t);
    }
}

pub fn prefs_file() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(|a| PathBuf::from(a).join("SivixFiles\\settings.txt"))
        .unwrap_or_default()
}

pub fn load_prefs() -> sivix_files_core::Prefs {
    std::fs::read_to_string(prefs_file())
        .map(|t| sivix_files_core::Prefs::parse(&t))
        .unwrap_or_default()
}

impl State {
    /// Writes the choices worth remembering (sort, view, hidden files, window size).
    /// Small and rare (only on a change), so it is written straight away.
    pub fn save_prefs(&self) {
        let f = prefs_file();
        if f.as_os_str().is_empty() {
            return;
        }
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let p = sivix_files_core::Prefs {
            mode: self.mode,
            sort: self.sort,
            ascending: self.asc,
            show_hidden: self.show_hidden,
            size: self.norm_size,
            maximized: self.maximized,
        };
        let _ = std::fs::write(f, p.to_text());
    }
}

// --- Drawing --------------------------------------------------------------------------

fn button_bg(p: &Painter, r: Rect, hovered: bool, pressed_now: bool, radius: f32) {
    if pressed_now {
        p.fill_rrect(r.x, r.y, r.w, r.h, radius, pressed());
    } else if hovered {
        p.fill_rrect(r.x, r.y, r.w, r.h, radius, hover());
    }
}

fn icon_in(p: &Painter, name: &str, r: Rect, size: f32, c: Color) {
    p.icon(name, r.x + (r.w - size) / 2.0, r.y + (r.h - size) / 2.0, size, c);
}

pub fn draw_side(p: &mut Painter, st: &State) {
    let w = SIDE_W;
    p.fill_rect(0.0, 0.0, w, st.lh(), side_bg());
    p.fill_rect(w - 1.0, 0.0, 1.0, st.lh(), separator());
    // App mark + title.
    p.fill_rrect_vgradient(18.0, 18.0, 28.0, 28.0, 8.0, Color::hex(0xf2434c), Color::hex(0xc9141d));
    icons::folder_colored(p, 23.0, 23.0, 18.0, Color::WHITE, None);
    p.text("Files", 56.0, 16.0, 120.0, 32.0, 16.0, Weight::Semibold, Align::Leading, text());

    let loc = st.loc().to_path_buf();
    for (i, e) in st.side_list().iter().enumerate() {
        let r = e.rect;
        if e.heading {
            p.text(&e.label, r.x + 12.0, r.y, r.w, r.h, 11.5, Weight::Semibold, Align::Leading, faint());
            continue;
        }
        let current = matches!(&e.target, Target::Path(t) if *t == loc);
        if current {
            p.fill_rrect(r.x, r.y, r.w, r.h, 10.0, selected());
        } else if st.hover == Hit::Side(i) {
            p.fill_rrect(r.x, r.y, r.w, r.h, 10.0, hover());
        }
        if let Some((used, free)) = &e.drive {
            p.icon(e.icon, r.x + 12.0, r.y + 8.0, 18.0, e.tint);
            let label = fit(p, &e.label, 13.5, Weight::Medium, r.w - 56.0);
            p.text(&label, r.x + 42.0, r.y + 4.0, r.w - 50.0, 22.0, 13.5, Weight::Medium, Align::Leading, text());
            let (bx, by, bw) = (r.x + 42.0, r.y + 29.0, r.w - 54.0);
            p.fill_rrect(bx, by, bw, 4.0, 2.0, Color::WHITE.with_alpha(0.12));
            p.fill_rrect(bx, by, (bw * used.clamp(0.0, 1.0)).max(4.0), 4.0, 2.0, accent());
            p.text(free, bx, by + 5.0, bw, 16.0, 11.0, Weight::Regular, Align::Leading, dim());
        } else {
            p.icon(e.icon, r.x + 12.0, r.y + (r.h - 18.0) / 2.0, 18.0, e.tint);
            p.text(&e.label, r.x + 42.0, r.y, r.w - 50.0, r.h, 14.0, Weight::Medium, Align::Leading, text());
        }
    }
}

/// A single-line text field's contents: selection, text and caret.
#[allow(clippy::too_many_arguments)]
pub fn draw_edit(
    p: &Painter,
    te: &TextEdit,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    size: f32,
    caret_on: bool,
    c: Color,
) {
    let full = te.text();
    let width = |s: &str| p.measure(s, size, Weight::Regular).0;
    let caret_x = width(&te.before_caret());
    // Keep the caret in view when the text is wider than the box.
    let shift = (caret_x - (w - 6.0)).max(0.0);
    p.push_clip(x, y, w, h);
    if let Some((a, b)) = te.selection() {
        let pre = |n: usize| -> f32 { width(&full.chars().take(n).collect::<String>()) };
        let (x0, x1) = (pre(a), pre(b));
        p.fill_rrect(x - shift + x0, y + 3.0, x1 - x0, h - 6.0, 4.0, accent().with_alpha(0.55));
    }
    p.text(&full, x - shift, y, w + shift, h, size, Weight::Regular, Align::Leading, c);
    if caret_on {
        p.fill_rect(x - shift + caret_x, y + 5.0, 1.5, h - 10.0, c);
    }
    p.pop_clip();
}

pub fn draw_header(p: &mut Painter, st: &State, gpu: &Gpu) {
    let w = st.lw() - SIDE_W;
    p.fill_rect(0.0, 0.0, w, HEADER_H, header_bg());
    p.fill_rect(0.0, HEADER_H - 1.0, w, 1.0, separator());
    let off = |r: Rect| Rect::new(r.x - SIDE_W, r.y, r.w, r.h);
    let g = st.geom();
    let hv = |h: Hit| st.hover == h;
    let down = |h: Hit| st.mouse_down.as_ref() == Some(&h);

    let nav = [
        (g.back, Hit::Back, "go-previous", st.hist.can_back()),
        (g.fwd, Hit::Forward, "go-next", st.hist.can_forward()),
        (g.up, Hit::Up, "go-up", !is_starred(st.loc()) && st.loc().parent().is_some()),
        (g.refresh, Hit::Refresh, "view-refresh", true),
    ];
    for (r, hit, icon, enabled) in nav {
        let r = off(r);
        if enabled {
            button_bg(p, r, hv(hit.clone()), down(hit), 10.0);
        }
        icon_in(p, icon, r, 16.0, if enabled { icon_color() } else { icon_dim() });
    }

    // Path pill.
    let pill = off(g.pill);
    p.fill_rrect(pill.x, pill.y, pill.w, pill.h, 10.0, Color::BLACK.with_alpha(0.22));
    if st.focus == Focus::Path {
        p.stroke_rrect(pill.x, pill.y, pill.w, pill.h, 10.0, accent(), 1.5);
        if let Some(te) = &st.path_edit {
            draw_edit(p, te, pill.x + 14.0, pill.y, pill.w - 28.0, pill.h, 14.0, st.caret_on, text());
        }
    } else {
        let crumbs = st.crumb_rects(gpu);
        let last = crumbs.len().saturating_sub(1);
        for (i, (r, _, name)) in crumbs.iter().enumerate() {
            let r = off(*r);
            if st.hover == Hit::Crumb(i) {
                p.fill_rrect(r.x, r.y, r.w, r.h, 7.0, hover());
            }
            let col = if i == last { text() } else { dim() };
            p.text(name, r.x, r.y, r.w, r.h, 14.0, if i == last { Weight::Semibold } else { Weight::Medium }, Align::Center, col);
            if i != last {
                p.text("›", r.x + r.w, r.y, 18.0, r.h, 15.0, Weight::Regular, Align::Center, faint());
            }
        }
    }

    // Search.
    if let Some(f) = g.field {
        let f = off(f);
        p.fill_rrect(f.x, f.y, f.w, f.h, 10.0, Color::BLACK.with_alpha(0.22));
        p.stroke_rrect(f.x, f.y, f.w, f.h, 10.0, accent(), 1.5);
        let te = st.search.as_ref();
        p.icon("system-search", f.x + 10.0, f.y + 10.0, 16.0, icon_dim());
        if let Some(te) = te {
            if te.is_empty() {
                p.text("Search", f.x + 34.0, f.y, f.w - 44.0, f.h, 14.0, Weight::Regular, Align::Leading, faint());
            }
            draw_edit(p, te, f.x + 34.0, f.y, f.w - 44.0, f.h, 14.0, st.caret_on && st.focus == Focus::Search, text());
        }
    }
    let sb = off(g.search);
    if st.search.is_some() {
        p.fill_rrect(sb.x, sb.y, sb.w, sb.h, 10.0, selected());
    } else {
        button_bg(p, sb, hv(Hit::SearchBtn), down(Hit::SearchBtn), 10.0);
    }
    icon_in(p, "system-search", sb, 16.0, icon_color());

    let vb = off(g.view);
    button_bg(p, vb, hv(Hit::ViewBtn), down(Hit::ViewBtn), 10.0);
    let vicon = if st.mode == ViewMode::Grid { "view-list" } else { "view-grid" };
    icon_in(p, vicon, vb, 16.0, icon_color());
    let mb = off(g.menu);
    button_bg(p, mb, hv(Hit::MenuBtn), down(Hit::MenuBtn), 10.0);
    icon_in(p, "open-menu", mb, 16.0, icon_color());

    // Window buttons.
    for (r, hit, icon) in [
        (g.min, Hit::Min, "window-minimize"),
        (g.max, Hit::Max, if st.maximized { "window-restore" } else { "window-maximize" }),
        (g.close, Hit::Close, "window-close"),
    ] {
        let r = off(r);
        if hv(hit.clone()) || down(hit.clone()) {
            let c = if hit == Hit::Close { Color::hex(0xe01b24) } else { pressed() };
            p.fill_circle(r.x + r.w / 2.0, r.y + r.h / 2.0, 14.0, c);
        }
        icon_in(p, icon, r, 14.0, icon_color());
    }
}

fn icon_color() -> Color {
    icon()
}

pub fn draw_status(p: &mut Painter, st: &State) {
    let w = st.lw() - SIDE_W;
    p.fill_rect(0.0, 0.0, w, STATUS_H, header_bg());
    p.fill_rect(0.0, 0.0, w, 1.0, separator());
    let left = st.status_left();
    p.text(&left, 20.0, 0.0, w / 2.0 - 20.0, STATUS_H, 12.5, Weight::Regular, Align::Leading, dim());
    p.text(&st.status_right(), w / 2.0, 0.0, w / 2.0 - 20.0, STATUS_H, 12.5, Weight::Regular, Align::Trailing, dim());
}

/// What the content pass learned it needs from the background worker.
pub struct Wanted {
    pub jobs: Vec<Job>,
}

pub fn draw_content(
    p: &mut Painter,
    st: &State,
    cache: &mut Caches,
    wanted: &mut Wanted,
) {
    let Caches { thumbs, counts } = cache;
    let (w, h) = (st.view_w(), st.view_h());
    p.fill_rect(0.0, 0.0, w, h, content_bg());
    let scroll = st.scroll.value();

    if st.items.is_empty() {
        let msg = if let Some(e) = &st.load_error {
            e.clone()
        } else if st.search.as_ref().is_some_and(|s| !s.is_empty()) {
            "No results".to_string()
        } else if is_starred(st.loc()) {
            "Nothing starred yet. Right-click an item and choose Star.".to_string()
        } else {
            "This folder is empty".to_string()
        };
        p.text(&msg, 0.0, h / 2.0 - 20.0, w, 40.0, 15.0, Weight::Medium, Align::Center, dim());
        return;
    }

    p.push_clip(0.0, 0.0, w, h);
    for (title, y) in st.layout.headings() {
        p.text(
            &title.to_uppercase(),
            sivix_files_core::grid::PAD + 4.0,
            y - scroll,
            300.0,
            sivix_files_core::grid::SECTION_H,
            11.5,
            Weight::Semibold,
            Align::Leading,
            faint(),
        );
    }

    let list = st.layout.mode == ViewMode::List;
    for i in st.layout.visible(scroll - 4.0, scroll + h + 4.0) {
        let Some(e) = st.items.get(i) else { continue };
        let mut r = st.layout.rect(i);
        r.y -= scroll;
        let is_sel = st.sel.contains(i);
        let hovered = st.hover == Hit::Item(i);
        let radius = if list { 9.0 } else { 14.0 };
        if is_sel {
            p.fill_rrect(r.x, r.y, r.w, r.h, radius, selected());
            p.stroke_rrect(r.x + 0.75, r.y + 0.75, r.w - 1.5, r.h - 1.5, radius, accent(), 1.5);
        } else if hovered {
            p.fill_rrect(r.x, r.y, r.w, r.h, radius, hover());
        }
        let renaming = st.rename.as_ref().filter(|rn| rn.path == e.path);

        // Thumbnails and counts, fetched lazily for what is on screen.
        let mut pic: Option<Pic> = None;
        if e.kind.has_preview() {
            let entry = thumbs.entry(e.path.clone()).or_insert_with(|| {
                wanted.jobs.push(Job::Thumb {
                    path: e.path.clone(),
                    icon: e.kind == Kind::Executable,
                });
                Thumb::Pending
            });
            if let Thumb::Ready { w, h, bgra, bmp } = entry {
                if bmp.is_none() {
                    *bmp = p.create_bitmap(*w, *h, bgra);
                    if bmp.is_some() {
                        *bgra = Vec::new();
                    }
                }
            }
            if let Thumb::Ready { w, h, bmp: Some(b), .. } = entry {
                pic = Some(Pic { bmp: b, w: *w, h: *h });
            }
        }
        let meta = if e.is_dir {
            match counts.get(&e.path) {
                Some(Count::Done(Some(n))) => item_count(*n),
                Some(Count::Done(None)) => "—".to_string(),
                Some(Count::Pending) => String::new(),
                None => {
                    counts.insert(e.path.clone(), Count::Pending);
                    wanted.jobs.push(Job::Count { path: e.path.clone() });
                    String::new()
                }
            }
        } else {
            human_size(e.size)
        };

        if list {
            let ic = 28.0;
            let (ix, iy) = (r.x + 12.0, r.y + (r.h - ic) / 2.0);
            if e.is_dir {
                icons::folder(p, ix, iy, ic, &e.name);
            } else {
                icons::file(p, ix, iy, ic, e, pic);
            }
            let kind_w = if w > 760.0 { 150.0 } else { 0.0 };
            let size_w = 90.0;
            let mod_w = 170.0;
            let right = r.x + r.w - 14.0;
            let name_w = (right - kind_w - size_w - mod_w) - (r.x + 52.0);
            if let Some(rn) = renaming {
                draw_rename(p, rn, r.x + 48.0, r.y + 6.0, name_w.max(80.0), r.h - 12.0, 14.0, st.caret_on);
            } else {
                let name = fit(p, &e.name, 14.0, Weight::Medium, name_w);
                p.text(&name, r.x + 52.0, r.y, name_w, r.h, 14.0, Weight::Medium, Align::Leading, text());
            }
            let mut cx = right;
            if kind_w > 0.0 {
                cx -= kind_w;
                p.text(e.kind.label(), cx, r.y, kind_w, r.h, 13.0, Weight::Regular, Align::Leading, dim());
            }
            cx -= size_w;
            p.text(&if e.is_dir { String::new() } else { meta.clone() }, cx, r.y, size_w - 12.0, r.h, 13.0, Weight::Regular, Align::Trailing, dim());
            cx -= mod_w;
            let modified = e
                .modified
                .and_then(shellops::stamp)
                .map(|t| when(t, st.now))
                .unwrap_or_default();
            p.text(&modified, cx, r.y, mod_w - 8.0, r.h, 13.0, Weight::Regular, Align::Leading, dim());
        } else {
            let s = 92.0;
            let (ix, iy) = (r.x + (r.w - s) / 2.0, r.y + 14.0);
            if e.is_dir {
                icons::folder(p, ix, iy, s, &e.name);
            } else {
                icons::file(p, ix, iy, s, e, pic);
            }
            if let Some(rn) = renaming {
                draw_rename(p, rn, r.x + 6.0, r.y + 108.0, r.w - 12.0, 26.0, 13.0, st.caret_on);
            } else {
                let name = fit(p, &e.name, 13.0, Weight::Medium, r.w - 16.0);
                p.text(&name, r.x + 8.0, r.y + 108.0, r.w - 16.0, 22.0, 13.0, Weight::Medium, Align::Center, text());
                p.text(&meta, r.x + 8.0, r.y + 130.0, r.w - 16.0, 18.0, 11.5, Weight::Regular, Align::Center, dim());
            }
        }
    }
    p.pop_clip();

    // Scrollbar.
    let total = st.layout.content_height();
    if total > h + 1.0 {
        let th = (h * h / total).max(36.0);
        let ty = (scroll / (total - h)).clamp(0.0, 1.0) * (h - th);
        p.fill_rrect(w - 9.0, ty + 2.0, 4.0, th - 4.0, 2.0, Color::WHITE.with_alpha(0.22));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rename(p: &Painter, rn: &Rename, x: f32, y: f32, w: f32, h: f32, size: f32, caret_on: bool) {
    p.fill_rrect(x, y, w, h, 7.0, Color::hex(0x141417));
    p.stroke_rrect(x, y, w, h, 7.0, accent(), 1.5);
    draw_edit(p, &rn.te, x + 8.0, y, w - 16.0, h, size, caret_on, text());
}

impl App {
    /// Redraws whatever changed and publishes it in one commit.
    pub fn flush(&mut self) {
        let d = std::mem::take(&mut self.st.dirty);
        if !(d.side || d.header || d.content || d.status || d.layout || d.anim) {
            return;
        }
        let (st, gfx) = (&mut self.st, &mut self.gfx);
        let s = st.scale;
        let (lw, lh) = (st.lw(), st.lh());
        let px = |v: f32| (v * s).ceil() as u32;
        let (side_w, hdr_h, stat_h) = (SIDE_W, HEADER_H, STATUS_H);
        let (cw, ch) = (lw - side_w, lh - hdr_h - stat_h);

        if d.layout {
            gfx.side.set_offset(0.0, 0.0);
            gfx.header.set_offset(side_w * s, 0.0);
            gfx.status.set_offset(side_w * s, (lh - stat_h) * s);
            gfx.content.set_offset(side_w * s, hdr_h * s);
        }
        if d.side {
            let _ = gfx.side.draw(&gfx.gpu, px(side_w), px(lh), s, |p| draw_side(p, st));
        }
        if d.header {
            let _ = gfx.header.draw(&gfx.gpu, px(cw), px(hdr_h), s, |p| draw_header(p, st, &gfx.gpu));
        }
        if d.status {
            let _ = gfx.status.draw(&gfx.gpu, px(cw), px(stat_h), s, |p| draw_status(p, st));
        }
        if d.content {
            if std::mem::take(&mut st.purge_all) {
                gfx.cache.thumbs.clear();
                gfx.cache.counts.clear();
                st.purge_pending = false;
            } else if std::mem::take(&mut st.purge_pending) {
                gfx.cache.thumbs.retain(|_, t| !matches!(t, Thumb::Pending));
                gfx.cache.counts.retain(|_, c| !matches!(c, Count::Pending));
            }
            let mut wanted = Wanted { jobs: Vec::new() };
            let cache = &mut gfx.cache;
            let _ = gfx.content.draw(&gfx.gpu, px(cw), px(ch), s, |p| {
                draw_content(p, st, cache, &mut wanted)
            });
            for j in wanted.jobs {
                st.worker.submit(j);
            }
        }
        // Content eases in after a navigation.
        let e = st.entering.value();
        gfx.content.set_opacity(e);
        gfx.content.set_offset_f(side_w * s, (hdr_h + (1.0 - e) * 10.0) * s);
        let o = st.open_anim.value();
        gfx.target.root.set_opacity(o);
        let _ = gfx.gpu.commit();
    }

    /// Starts the frame clock if anything is still moving.
    pub fn animate(&mut self) {
        if self.st.scroll.is_moving() || self.st.entering.is_moving() || self.st.open_anim.is_moving() {
            self.gfx.clock.request();
        }
    }

    pub fn on_frame(&mut self) {
        self.gfx.clock.ack();
        let now = now_seconds();
        let dt = self.st.last_frame.map(|t| (now - t) as f32).unwrap_or(1.0 / 120.0).min(0.05);
        self.st.last_frame = Some(now);
        let mut moving = false;
        let before = self.st.scroll.value();
        if self.st.scroll.step(dt) || self.st.scroll.value() != before {
            self.st.dirty.content = true;
            moving = true;
        }
        moving |= self.st.entering.step(dt);
        moving |= self.st.open_anim.step(dt);
        self.st.dirty.anim = true;
        self.flush();
        if !moving {
            self.gfx.clock.idle();
            self.st.last_frame = None;
        }
    }

    /// Thumbnails and counts arrived from the worker.
    pub fn on_worker(&mut self) {
        let done = self.st.worker.drain();
        if done.is_empty() {
            return;
        }
        for d in done {
            match d {
                Done::Thumb { path, w, h, bgra } => {
                    self.gfx.cache.thumbs.insert(path, Thumb::Ready { w, h, bgra, bmp: None });
                }
                Done::NoThumb { path } => {
                    self.gfx.cache.thumbs.insert(path, Thumb::Missing);
                }
                Done::Count { path, n } => {
                    self.gfx.cache.counts.insert(path, Count::Done(n));
                }
            }
        }
        if self.gfx.cache.thumbs.len() > 600 {
            // Keep memory bounded on huge folders; what's on screen is re-requested.
            self.gfx.cache.thumbs.retain(|_, t| matches!(t, Thumb::Missing));
        }
        if self.gfx.cache.counts.len() > 4000 {
            self.gfx.cache.counts.retain(|_, c| matches!(c, Count::Pending));
        }
        self.st.dirty.content = true;
        self.flush();
    }
}
