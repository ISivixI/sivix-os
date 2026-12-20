//! Mouse, keyboard and what a click on each kind of row does.

use std::time::{Duration, Instant};

use sivix_platform::{quick, sys};
use sivix_settings_core::{category, Action, Native, CATEGORIES, ENTRIES};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::*;
use crate::native::{self, Val};
use crate::theme::*;
use crate::updater::UpdateState;

pub const TIMER_CARET: usize = 1;

fn key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

fn clipboard_text(owner: windows::Win32::Foundation::HWND) -> Option<String> {
    unsafe {
        IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).ok()?;
        OpenClipboard(Some(owner)).ok()?;
        let mut text = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
            let hg = windows::Win32::Foundation::HGLOBAL(h.0);
            let p = GlobalLock(hg) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                text = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                let _ = GlobalUnlock(hg);
            }
        }
        let _ = CloseClipboard();
        text
    }
}

// When the slider last sent a value to Windows: volume and brightness are throttled
// while dragging, then sent exactly on release.
thread_local! {
    static LAST_SLIDER_WRITE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

impl App {
    fn pos(&self, lp: LPARAM) -> (f32, f32) {
        let (x, y) = (
            (lp.0 & 0xffff) as u16 as i16 as f32,
            ((lp.0 >> 16) & 0xffff) as u16 as i16 as f32,
        );
        (x / self.st.scale, y / self.st.scale)
    }

    fn mark_all(&mut self) {
        self.st.dirty.header = true;
        self.st.dirty.content = true;
    }

    pub fn notice(&mut self, text: impl Into<String>) {
        self.st.notices.push(text.into());
    }

    // --- Navigation ---------------------------------------------------------------

    fn transition(&mut self) {
        self.st.entering.snap(0.0);
        self.st.entering.set_target(1.0);
        self.st.scroll.snap(0.0);
        self.st.sel = 0;
        self.st.dirty = Dirty::all();
    }

    pub fn open_category(&mut self, c: usize) {
        self.st.query.set_text("");
        self.st.focus_search = false;
        self.st.view = View::Category(c);
        let wanted: Vec<Native> = ENTRIES
            .iter()
            .filter(|e| e.cat == CATEGORIES[c].id)
            .filter_map(|e| match e.action {
                Action::Switch(n) | Action::Slider(n) => Some(n),
                _ => None,
            })
            .collect();
        if !wanted.is_empty() {
            native::spawn_read(self.st.hwnd, wanted);
        }
        self.transition();
    }

    pub fn go_home(&mut self) {
        self.st.query.set_text("");
        self.st.focus_search = false;
        self.st.view = View::Home;
        self.transition();
    }

    pub fn back(&mut self) {
        if self.st.searching() {
            self.st.query.set_text("");
            self.st.focus_search = false;
            self.transition();
        } else if self.st.view != View::Home {
            self.go_home();
        }
    }

    /// `SivixSettings.exe <category id>` or `search:<words>`, also used by a second launch.
    pub fn open_arg(&mut self, arg: &str) {
        if let Some(q) = arg.strip_prefix("search:") {
            self.st.view = View::Home;
            self.st.query.set_text(q);
            self.st.focus_search = true;
            self.start_caret();
            self.transition();
        } else if let Some(c) = category(arg.trim()) {
            self.open_category(c);
        }
    }

    // --- Doing things -------------------------------------------------------------

    fn flip(&mut self, n: Native) {
        let Some(Val::On(on)) = self.st.val(n) else {
            return;
        };
        self.st.vals.insert(n, Some(Val::On(!on)));
        native::spawn_write(self.st.hwnd, n, Val::On(!on));
        self.mark_all();
    }

    fn set_level(&mut self, n: Native, level: f32, force: bool) {
        self.st.vals.insert(n, Some(Val::Level(level)));
        let due = LAST_SLIDER_WRITE.with(|t| t.get().is_none_or(|t| t.elapsed() > Duration::from_millis(120)));
        if force || due {
            LAST_SLIDER_WRITE.with(|t| t.set(Some(Instant::now())));
            native::spawn_write(self.st.hwnd, n, Val::Level(level));
        }
        self.st.dirty.content = true;
    }

    pub fn activate(&mut self, entry: usize) {
        match ENTRIES[entry].action {
            Action::Uri(u) => quick::open_settings_page(u),
            Action::Switch(n) => self.flip(n),
            Action::Slider(_) => {}
            Action::Run(cmd) => self.run(cmd),
        }
    }

    /// The banner on the home screen: install when something is ready, otherwise check.
    fn update_click(&mut self) {
        if self.st.update.busy() {
            return;
        }
        if matches!(self.st.update, UpdateState::Available(_)) {
            self.update_install();
        } else {
            self.update_check();
        }
    }

    fn update_check(&mut self) {
        if self.st.update.busy() {
            return;
        }
        self.st.update = UpdateState::Checking;
        crate::updater::spawn_check(self.st.hwnd);
        self.mark_all();
    }

    fn update_install(&mut self) {
        match self.st.update.clone() {
            UpdateState::Available(rel) => {
                sivix_core::log::line(&format!("update: installing {}", rel.tag));
                self.st.update = UpdateState::Downloading(rel.clone());
                crate::updater::spawn_stage(self.st.hwnd, rel);
                self.mark_all();
            }
            UpdateState::Downloading(_) | UpdateState::Installing(_) | UpdateState::Checking => {}
            UpdateState::UpToDate => self.notice(format!(
                "Sivix OS {} is already the latest version.",
                sivix_core::update::CURRENT
            )),
            _ => self.update_check(),
        }
    }

    /// The Linux category's entries. Everything that can change the PC is a separate,
    /// confirmed step, and practice mode is on until the person turns it off here.
    fn dualboot(&mut self, what: &str) {
        let shell = std::fs::read_to_string(sivix_core::shell_exe_file())
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|p| std::path::Path::new(p).exists());
        let Some(exe) = shell else {
            self.notice("Sivix OS isn't running from its usual place, so I can't find it. Start SivixOS.exe once and try again.");
            return;
        };
        let spawn = |args: &[&str]| {
            let _ = std::process::Command::new(&exe).args(args).spawn();
        };
        match what {
            "check" => {
                spawn(&["--dualboot-check"]);
                self.notice("Reading this PC now. The report opens in Notepad when it's done, and nothing is changed.");
            }
            "switch" => spawn(&["--dualboot-switch", "--for-real"]),
            "undo" => spawn(&["--dualboot-undo"]),
            "logs" => {
                let _ = std::process::Command::new("explorer.exe")
                    .arg(sivix_core::local_dir())
                    .spawn();
            }
            "dry-run:on" | "dry-run:off" => {
                let on = what.ends_with("on");
                if !on
                    && !sys::confirm(
                        "Turn practice mode off",
                        "After this, Sivix can really shrink your Windows partition and change which system boots. Back up anything you can't lose first. Turn it off?",
                    )
                {
                    return;
                }
                let mut cfg = sivix_core::config::Config::load();
                cfg.dualboot_dry_run = on;
                cfg.save();
                self.notice(if on {
                    "Practice mode is on. Sivix will check every change against your PC and carry none of them out."
                } else {
                    "Practice mode is off. The next install or switch really will change your PC."
                });
            }
            c if c.starts_with("mode:") => {
                let native = c.ends_with("native");
                spawn(&["--dualboot-mode", if native { "native" } else { "wsl" }]);
                self.notice(if native {
                    "The Linux menu now switches the whole PC over. Sivix OS restarts its top bar to pick it up."
                } else {
                    "The Linux menu now opens the Linux that runs inside Windows."
                });
            }
            c if c.starts_with("install:") => {
                let id = &c["install:".len()..];
                let Some(distro) = sivix_dualboot::catalog::find(id) else {
                    return;
                };
                let practice = sivix_core::config::Config::load().dualboot_dry_run;
                let question = format!(
                    "Sivix will download {} (about {} GB), shrink Windows by {} GB and give {} its own partition, then restart into its installer.\n\n{}\n\nGo ahead?",
                    distro.name,
                    distro.download_mib / 1024,
                    distro.recommended_gib,
                    distro.name,
                    if practice {
                        "Practice mode is on, so every step is checked against your disk and none of them is carried out."
                    } else {
                        "PRACTICE MODE IS OFF. This really will change your partitions. Back up anything you can't lose first."
                    }
                );
                if !sys::confirm(&format!("Install {}", distro.name), &question) {
                    return;
                }
                spawn(&[
                    "--dualboot-install",
                    id,
                    &distro.recommended_gib.to_string(),
                    "--for-real",
                ]);
                self.notice(format!(
                    "Started. {} is being downloaded first, which takes a while; the window shows how it's going.",
                    distro.name
                ));
            }
            _ => {}
        }
    }

    fn run(&mut self, cmd: &str) {
        let shell = std::fs::read_to_string(sivix_core::shell_exe_file()).ok().map(|s| s.trim().to_string());
        match cmd {
            "setup" | "restore" => match shell.filter(|p| std::path::Path::new(p).exists()) {
                Some(exe) => {
                    if cmd == "restore"
                        && !sys::confirm(
                            "Restore Windows",
                            "Stop Sivix OS, close Mirage and bring the Windows taskbar back?",
                        )
                    {
                        return;
                    }
                    let arg = if cmd == "setup" { "--setup" } else { "--restore" };
                    let _ = std::process::Command::new(exe).arg(arg).spawn();
                }
                None => self.notice("Sivix OS isn't running from its usual place, so I can't find it. Start SivixOS.exe once and try again."),
            },
            "debloat-undo" => match shell.filter(|p| std::path::Path::new(p).exists()) {
                Some(exe) => {
                    let _ = std::process::Command::new(exe).arg("--debloat-undo").spawn();
                }
                None => self.notice("Sivix OS isn't running from its usual place, so I can't find it. Start SivixOS.exe once and try again."),
            },
            c if c.starts_with("dualboot:") => self.dualboot(&c["dualboot:".len()..]),
            c if c.starts_with("widgets") => match shell.filter(|p| std::path::Path::new(p).exists()) {
                Some(exe) => {
                    let mut cmd = std::process::Command::new(exe);
                    match c.strip_prefix("widgets:") {
                        Some(what) => cmd.args(["--widgets", what]),
                        None => cmd.arg("--widgets-city"),
                    };
                    let _ = cmd.spawn();
                }
                None => self.notice("Sivix OS isn't running from its usual place, so I can't find it. Start SivixOS.exe once and try again."),
            },
            c if c.starts_with("files-look:") => {
                if let Some(look) = sivix_core::files_look::FilesLook::from_id(&c["files-look:".len()..]) {
                    let mut cfg = sivix_core::config::Config::load();
                    cfg.files_look = look;
                    cfg.save();
                    self.notice(format!(
                        "Files now uses the {} look. Open Files windows switch over right away.",
                        look.label()
                    ));
                }
            }
            c if c.starts_with("drag-fx:") => {
                if let Some(fx) = sivix_core::drag_fx::DragFx::from_id(&c["drag-fx:".len()..]) {
                    let mut cfg = sivix_core::config::Config::load();
                    cfg.drag_fx = fx;
                    cfg.save();
                    self.notice(format!(
                        "Dragging a window now uses: {}. It applies the next time you drag one.",
                        fx.label()
                    ));
                }
            }
            "update:check" => self.update_check(),
            "update:install" => self.update_install(),
            "update:notes" => {
                let page = match &self.st.update {
                    UpdateState::Available(r) | UpdateState::Downloading(r) | UpdateState::Installing(r) => r.page.clone(),
                    _ => sivix_core::update::RELEASES_PAGE.to_string(),
                };
                sys::shell_open(&page, None);
            }
            "mirage" => {
                let m = sivix_core::mirage_exe_path();
                if m.exists() {
                    sys::shell_open(&m.to_string_lossy(), None);
                } else {
                    self.notice("Mirage isn't installed yet. It is set up from the Sivix OS welcome tour.");
                }
            }
            "files" => {
                let f = sivix_core::files_exe_path();
                if f.exists() {
                    sys::shell_open(&f.to_string_lossy(), None);
                } else {
                    sys::shell_open("explorer.exe", None);
                }
            }
            _ => {}
        }
    }

    // --- Mouse --------------------------------------------------------------------

    pub fn mouse_move(&mut self, lp: LPARAM) {
        let (x, y) = self.pos(lp);
        if !self.st.tracking {
            self.st.tracking = true;
            let mut t = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.st.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
        }
        if let Some(Hit::Slider(e)) = self.st.mouse_down {
            if let (Action::Slider(n), Some(l)) = (ENTRIES[e].action, self.st.slider_level(e, x)) {
                self.set_level(n, l, false);
            }
            return;
        }
        let h = self.st.hit_at(x, y);
        if h != self.st.hover {
            self.st.hover = h;
            self.mark_all();
        }
    }

    pub fn mouse_leave(&mut self) {
        self.st.tracking = false;
        if self.st.hover != Hit::None {
            self.st.hover = Hit::None;
            self.mark_all();
        }
    }

    pub fn lbutton_down(&mut self, lp: LPARAM) {
        let (x, y) = self.pos(lp);
        let h = self.st.hit_at(x, y);
        self.st.mouse_down = Some(h);
        match h {
            Hit::Search => {
                self.st.focus_search = true;
                self.start_caret();
                self.place_caret(x);
            }
            Hit::Slider(e) => {
                self.st.focus_search = false;
                if let (Action::Slider(n), Some(l)) = (ENTRIES[e].action, self.st.slider_level(e, x)) {
                    if self.st.val(n).is_some() {
                        self.set_level(n, l, true);
                    }
                }
            }
            _ => self.st.focus_search = false,
        }
        self.mark_all();
    }

    fn place_caret(&mut self, x: f32) {
        let rect = if self.st.header_has_search() {
            self.st.header_search_rect()
        } else {
            // On the home screen the field is part of the scrolling content.
            let top = self.st.built.items.iter().find(|i| matches!(i.kind, Kind::SearchBox));
            match top {
                Some(i) => i.r,
                None => return,
            }
        };
        let start = rect.x + if self.st.header_has_search() { 12.0 } else { 20.0 } + 26.0;
        let (gpu, q) = (&self.gfx.gpu, &self.st.query);
        let size = if self.st.header_has_search() { 13.5 } else { 14.0 };
        let at = q.index_at(x - start, |s| gpu.fonts.measure(s, size, sivix_compositor::Weight::Regular).0);
        self.st.query.place_caret(at, false);
    }

    pub fn lbutton_up(&mut self, lp: LPARAM) {
        let (x, y) = self.pos(lp);
        let down = self.st.mouse_down.take();
        let Some(down) = down else { return };
        if let Hit::Slider(e) = down {
            if let (Action::Slider(n), Some(l)) = (ENTRIES[e].action, self.st.slider_level(e, x)) {
                if self.st.val(n).is_some() {
                    self.set_level(n, l, true);
                }
            }
            self.mark_all();
            return;
        }
        let up = self.st.hit_at(x, y);
        self.mark_all();
        if up != down {
            return;
        }
        match up {
            Hit::Back => self.back(),
            Hit::Min => unsafe {
                let _ = ShowWindow(self.st.hwnd, SW_MINIMIZE);
            },
            Hit::Max => self.toggle_maximize(),
            Hit::Close => unsafe {
                let _ = PostMessageW(Some(self.st.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            Hit::Update => self.update_click(),
            Hit::Card(c) => self.open_category(c),
            Hit::Row(e) => {
                if let Some(i) = self.st.built.rows.iter().position(|&r| r == e) {
                    self.st.sel = i;
                }
                self.activate(e);
            }
            _ => {}
        }
    }

    pub fn xbutton_up(&mut self, wp: WPARAM) {
        if (wp.0 >> 16) & 0xffff == 1 {
            self.back();
        }
    }

    pub fn wheel(&mut self, wp: WPARAM) {
        let delta = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32 / 120.0;
        let max = self.st.max_scroll();
        let t = (self.st.scroll.target() - delta * 110.0).clamp(0.0, max);
        self.st.scroll.set_target(t);
    }

    pub fn toggle_maximize(&mut self) {
        unsafe {
            let _ = ShowWindow(
                self.st.hwnd,
                if IsZoomed(self.st.hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE },
            );
        }
    }

    // --- Keyboard -----------------------------------------------------------------

    fn start_caret(&mut self) {
        self.st.caret_on = true;
        unsafe {
            SetTimer(Some(self.st.hwnd), TIMER_CARET, 530, None);
        }
    }

    fn query_changed(&mut self) {
        self.st.sel = 0;
        self.st.scroll.snap(0.0);
        self.st.caret_on = true;
        self.st.dirty = Dirty::all();
    }

    pub fn key_down(&mut self, wp: WPARAM) {
        let vk = VIRTUAL_KEY(wp.0 as u16);
        let (ctrl, shift, alt) = (key_down(VK_CONTROL), key_down(VK_SHIFT), key_down(VK_MENU));
        if alt && vk == VK_LEFT {
            self.back();
            return;
        }
        if ctrl && vk.0 == 'K' as u16 {
            self.st.focus_search = true;
            self.start_caret();
            self.mark_all();
            return;
        }
        match vk {
            VK_ESCAPE => {
                if self.st.searching() || self.st.view != View::Home {
                    self.back();
                } else if self.st.focus_search {
                    self.st.focus_search = false;
                    self.mark_all();
                }
                return;
            }
            VK_RETURN => {
                if self.st.searching() {
                    if let Some(&e) = self.st.built.rows.get(self.st.sel) {
                        self.activate(e);
                    }
                }
                return;
            }
            VK_DOWN | VK_UP if self.st.searching() => {
                let n = self.st.built.rows.len();
                if n > 0 {
                    self.st.sel = if vk == VK_DOWN { (self.st.sel + 1).min(n - 1) } else { self.st.sel.saturating_sub(1) };
                    // Keep the selected row on screen.
                    let top = HEADER_H + 24.0 + 28.0 + self.st.sel as f32 * ROW_H - self.st.scroll.target();
                    let view = self.st.lh();
                    if top < HEADER_H {
                        self.st.scroll.set_target((self.st.scroll.target() - (HEADER_H - top)).max(0.0));
                    } else if top + ROW_H > view {
                        self.st.scroll.set_target(self.st.scroll.target() + (top + ROW_H - view));
                    }
                    self.st.dirty.content = true;
                }
                return;
            }
            VK_NEXT | VK_PRIOR => {
                let page = self.st.view_h() * 0.85;
                let d = if vk == VK_NEXT { page } else { -page };
                let t = (self.st.scroll.target() + d).clamp(0.0, self.st.max_scroll());
                self.st.scroll.set_target(t);
                return;
            }
            VK_HOME if !self.st.focus_search => {
                self.st.scroll.set_target(0.0);
                return;
            }
            VK_END if !self.st.focus_search => {
                self.st.scroll.set_target(self.st.max_scroll());
                return;
            }
            _ => {}
        }
        if !self.st.focus_search {
            return;
        }
        let before = self.st.query.text();
        let hwnd = self.st.hwnd;
        let te = &mut self.st.query;
        match vk {
            VK_LEFT => te.left(shift),
            VK_RIGHT => te.right(shift),
            VK_HOME => te.home(shift),
            VK_END => te.end(shift),
            VK_BACK => te.backspace(),
            VK_DELETE => te.delete(),
            _ if ctrl && vk.0 == 'A' as u16 => te.select_all(),
            _ if ctrl && vk.0 == 'V' as u16 => {
                if let Some(t) = clipboard_text(hwnd) {
                    let one: String = t.chars().filter(|c| !c.is_control()).collect();
                    te.insert(&one);
                }
            }
            _ => {}
        }
        if self.st.query.text() != before {
            self.query_changed();
        } else {
            self.st.caret_on = true;
            self.mark_all();
        }
    }

    pub fn char_typed(&mut self, wp: WPARAM) {
        let unit = wp.0 as u16;
        if unit < 0x20 || unit == 0x7f || key_down(VK_CONTROL) || key_down(VK_MENU) {
            return;
        }
        let ch = if (0xd800..0xdc00).contains(&unit) {
            self.st.pending_high = Some(unit);
            return;
        } else if (0xdc00..0xe000).contains(&unit) {
            let Some(hi) = self.st.pending_high.take() else { return };
            char::decode_utf16([hi, unit]).next().and_then(|r| r.ok())
        } else {
            char::from_u32(unit as u32)
        };
        let Some(ch) = ch else { return };
        if !self.st.focus_search {
            // Typing anywhere starts a search, like GNOME Settings.
            if ch == ' ' {
                return;
            }
            self.st.focus_search = true;
            self.start_caret();
        }
        let before = self.st.query.text();
        self.st.query.insert(&ch.to_string());
        if self.st.query.text() != before {
            self.query_changed();
        }
    }

    pub fn caret_tick(&mut self) {
        if self.st.focus_search {
            self.st.caret_on = !self.st.caret_on;
            self.mark_all();
        }
    }
}

/// The header outside its buttons and search field drags the window.
pub fn caption_zone(st: &State, x: f32, y: f32) -> bool {
    y < HEADER_H && st.hit_at(x, y) == Hit::None
}
