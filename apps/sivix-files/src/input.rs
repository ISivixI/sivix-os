//! Mouse, keyboard, menus and file commands.

use std::path::PathBuf;

use sivix_core::files_look::FilesLook;
use sivix_files_core::ops::{unique_folder_name, validate_name};
use sivix_files_core::{parse_user_path, Dir, SortKey, TextEdit, ViewMode};
use sivix_platform::sys::MenuItem;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::*;
use crate::shellops;
use crate::theme::*;

pub const TIMER_CARET: usize = 1;

const CMD_OPEN: u32 = 1;
const CMD_CUT: u32 = 2;
const CMD_COPY: u32 = 3;
const CMD_PASTE: u32 = 4;
const CMD_RENAME: u32 = 5;
const CMD_TRASH: u32 = 6;
const CMD_COPYPATH: u32 = 7;
const CMD_STAR: u32 = 8;
const CMD_PROPS: u32 = 9;
const CMD_NEWFOLDER: u32 = 10;
const CMD_HIDDEN: u32 = 11;
const CMD_REFRESH: u32 = 12;
const CMD_SELALL: u32 = 13;
const CMD_SORT: u32 = 20; // 20..=23 by SortKey order below
const CMD_DESC: u32 = 24;

const SORTS: [(SortKey, &str); 4] = [
    (SortKey::Name, "Name"),
    (SortKey::Modified, "Modified"),
    (SortKey::Size, "Size"),
    (SortKey::Kind, "Type"),
];

fn key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

fn area(h: &Hit) -> (bool, bool, bool) {
    match h {
        Hit::Side(_) => (true, false, false),
        Hit::Item(_) | Hit::Blank => (false, false, true),
        Hit::None => (false, false, false),
        _ => (false, true, false),
    }
}

impl App {
    fn hit(&self, x: f32, y: f32) -> Hit {
        self.st.hit_at(&self.gfx.gpu, x, y)
    }

    fn mark(&mut self, h: &Hit) {
        let (s, hd, c) = area(h);
        self.st.dirty.side |= s;
        self.st.dirty.header |= hd;
        self.st.dirty.content |= c;
        // The Glass dock lives in the status layer.
        if matches!(h, Hit::Cmd(_)) {
            self.st.dirty.status = true;
        }
    }

    fn pos(&self, lp: LPARAM) -> (f32, f32) {
        let (x, y) = (
            (lp.0 & 0xffff) as u16 as i16 as f32,
            ((lp.0 >> 16) & 0xffff) as u16 as i16 as f32,
        );
        (x / self.st.scale, y / self.st.scale)
    }

    pub fn notice(&mut self, text: impl Into<String>) {
        self.st.notices.push(text.into());
    }

    // --- Navigation ---------------------------------------------------------------

    fn transition(&mut self) {
        self.st.entering.snap(0.0);
        self.st.entering.set_target(1.0);
        self.st.dirty.anim = true;
    }

    pub fn go(&mut self, path: PathBuf) {
        if !is_starred(&path) && !path.is_dir() {
            if path.is_file() {
                shellops::open(&path, self.st.hwnd);
            } else {
                self.notice("That location doesn't exist.");
            }
            return;
        }
        self.cancel_edit();
        self.close_search();
        self.st.hist.push(path);
        self.st.load_current(false);
        self.transition();
    }

    pub fn back(&mut self) {
        if self.st.hist.back().is_some() {
            self.cancel_edit();
            self.close_search();
            self.st.load_current(false);
            self.transition();
        }
    }

    pub fn forward(&mut self) {
        if self.st.hist.forward().is_some() {
            self.cancel_edit();
            self.close_search();
            self.st.load_current(false);
            self.transition();
        }
    }

    pub fn up(&mut self) {
        let loc = self.st.loc().to_path_buf();
        if is_starred(&loc) {
            return;
        }
        if let Some(parent) = loc.parent() {
            self.st.reveal = loc.file_name().map(|n| n.to_string_lossy().into_owned());
            self.go(parent.to_path_buf());
        }
    }

    pub fn refresh(&mut self) {
        self.st.load_current(true);
    }

    pub fn open_item(&mut self, i: usize) {
        let Some(e) = self.st.items.get(i).cloned() else { return };
        if e.is_dir {
            self.go(e.path);
        } else {
            shellops::open(&e.path, self.st.hwnd);
        }
    }

    fn open_selection(&mut self) {
        let idx = self.st.sel.indices();
        if idx.len() == 1 {
            self.open_item(idx[0]);
        } else {
            for i in idx.into_iter().take(10) {
                if let Some(e) = self.st.items.get(i) {
                    if !e.is_dir {
                        shellops::open(&e.path.clone(), self.st.hwnd);
                    }
                }
            }
        }
    }

    // --- Editing (rename, path, search) -------------------------------------------

    fn start_caret(&mut self) {
        self.st.caret_on = true;
        unsafe {
            SetTimer(Some(self.st.hwnd), TIMER_CARET, 530, None);
        }
    }

    fn editor(&mut self) -> Option<&mut TextEdit> {
        match self.st.focus {
            Focus::Search => self.st.search.as_mut(),
            Focus::Path => self.st.path_edit.as_mut(),
            Focus::Rename => self.st.rename.as_mut().map(|r| &mut r.te),
            Focus::List => None,
        }
    }

    fn dirty_editor(&mut self) {
        self.st.dirty.header = true;
        if self.st.focus == Focus::Rename {
            self.st.dirty.content = true;
        }
    }

    pub fn cancel_edit(&mut self) {
        match self.st.focus {
            Focus::Search => self.close_search(),
            Focus::Path => {
                self.st.path_edit = None;
                self.st.dirty.header = true;
            }
            Focus::Rename => {
                self.st.rename = None;
                self.st.dirty.content = true;
            }
            Focus::List => {}
        }
        self.st.focus = Focus::List;
        unsafe {
            let _ = KillTimer(Some(self.st.hwnd), TIMER_CARET);
        }
    }

    pub fn open_search(&mut self, initial: &str) {
        if self.st.search.is_none() || self.st.focus != Focus::Search {
            self.cancel_edit();
            if self.st.search.is_none() {
                self.st.search = Some(TextEdit::new(initial));
            }
            self.st.focus = Focus::Search;
            self.start_caret();
            self.st.dirty.header = true;
            self.st.refilter();
        }
    }

    pub fn close_search(&mut self) {
        if self.st.search.take().is_some() {
            if self.st.focus == Focus::Search {
                self.st.focus = Focus::List;
            }
            self.st.sel.clear();
            self.st.refilter();
            self.st.dirty.header = true;
        }
    }

    fn start_path_edit(&mut self) {
        self.cancel_edit();
        let loc = self.st.loc().to_string_lossy().into_owned();
        let mut te = TextEdit::new(if is_starred(self.st.loc()) { "" } else { &loc });
        te.select_all();
        self.st.path_edit = Some(te);
        self.st.focus = Focus::Path;
        self.start_caret();
        self.st.dirty.header = true;
    }

    pub fn begin_rename(&mut self, i: usize) {
        let Some(e) = self.st.items.get(i) else { return };
        let mut te = TextEdit::new(&e.name);
        if e.is_dir {
            te.select_all();
        } else {
            te.select_stem();
        }
        let r = Rename {
            path: e.path.clone(),
            old: e.name.clone(),
            te,
        };
        self.cancel_edit();
        self.st.rename = Some(r);
        self.st.focus = Focus::Rename;
        let y = self.st.layout.scroll_to_show(i, self.st.scroll.target(), self.st.view_h());
        self.st.scroll.set_target(y);
        self.start_caret();
        self.st.dirty.content = true;
    }

    fn commit_edit(&mut self) {
        match self.st.focus {
            Focus::Rename => self.commit_rename(),
            Focus::Path => {
                let text = self.st.path_edit.as_ref().map(|t| t.text()).unwrap_or_default();
                let home = self.st.places.home.clone();
                let parsed = parse_user_path(&text, Some(&home), |n| std::env::var(n).ok());
                self.cancel_edit();
                if let Some(p) = parsed {
                    self.go(p);
                }
            }
            Focus::Search => {
                // Enter in the search box: open the single result, or move into the list.
                if self.st.items.len() == 1 {
                    self.open_item(0);
                } else if !self.st.items.is_empty() {
                    self.st.focus = Focus::List;
                    self.st.sel.select_only(0);
                    self.st.dirty.content = true;
                    self.st.dirty.status = true;
                    self.st.dirty.header = true;
                }
            }
            Focus::List => {}
        }
    }

    fn commit_rename(&mut self) {
        let Some(r) = self.st.rename.take() else { return };
        self.st.focus = Focus::List;
        unsafe {
            let _ = KillTimer(Some(self.st.hwnd), TIMER_CARET);
        }
        self.st.dirty.content = true;
        let new = r.te.text().trim().to_string();
        if new == r.old {
            return;
        }
        if let Err(why) = validate_name(&new) {
            self.notice(why);
            return;
        }
        let to = r.path.with_file_name(&new);
        let case_only = new.eq_ignore_ascii_case(&r.old);
        if to.exists() && !case_only {
            self.notice(format!("\"{new}\" already exists in this folder."));
            return;
        }
        match std::fs::rename(&r.path, &to) {
            Ok(()) => {
                self.st.load_current(true);
                self.select_named(&new);
            }
            Err(e) => self.notice(format!("Couldn't rename: {e}")),
        }
    }

    fn select_named(&mut self, name: &str) {
        if let Some(i) = self.st.items.iter().position(|e| e.name == name) {
            self.st.sel.select_only(i);
            let y = self.st.layout.scroll_to_show(i, self.st.scroll.target(), self.st.view_h());
            self.st.scroll.set_target(y);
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
        let h = self.hit(x, y);
        if h != self.st.hover {
            let old = std::mem::replace(&mut self.st.hover, h.clone());
            self.mark(&old);
            self.mark(&h);
        }
    }

    pub fn mouse_leave(&mut self) {
        self.st.tracking = false;
        let old = std::mem::replace(&mut self.st.hover, Hit::None);
        self.mark(&old);
    }

    pub fn lbutton_down(&mut self, lp: LPARAM) {
        let (x, y) = self.pos(lp);
        let h = self.hit(x, y);
        self.st.mouse_down = Some(h.clone());
        let (ctrl, shift) = (key_down(VK_CONTROL), key_down(VK_SHIFT));
        // Clicking outside the text box being edited finishes the edit.
        let inside_edit = match (&self.st.focus, &h) {
            (Focus::Rename, Hit::Item(i)) => self
                .st
                .items
                .get(*i)
                .zip(self.st.rename.as_ref())
                .is_some_and(|(e, r)| e.path == r.path),
            (Focus::Path, Hit::Pill | Hit::Crumb(_)) => true,
            (_, Hit::Field) => true,
            _ => false,
        };
        if self.st.focus != Focus::List && !inside_edit {
            if self.st.focus == Focus::Rename {
                self.commit_rename();
            } else {
                self.cancel_edit_keep_search(&h);
            }
        }
        match h {
            Hit::Item(i) => {
                if inside_edit {
                    return;
                }
                if ctrl || shift {
                    self.st.sel.click(i, ctrl, shift);
                } else if !(self.st.sel.contains(i) && self.st.sel.len() > 1) {
                    self.st.sel.select_only(i);
                }
                self.st.dirty.content = true;
                self.st.dirty.status = true;
            }
            Hit::Blank => {
                if !self.st.sel.is_empty() {
                    self.st.sel.clear();
                    self.st.dirty.content = true;
                    self.st.dirty.status = true;
                }
            }
            Hit::Field => {
                if self.st.focus != Focus::Search {
                    self.cancel_edit();
                    self.st.focus = Focus::Search;
                    self.start_caret();
                }
                let fx = self.st.geom().field.map(|f| f.x + 34.0).unwrap_or(0.0);
                self.place_caret(x - fx);
            }
            Hit::Pill | Hit::Crumb(_) if self.st.focus == Focus::Path => {
                let px = self.st.geom().pill.x + 14.0;
                self.place_caret(x - px);
            }
            _ => {}
        }
        self.mark(&h);
    }

    /// Leaves path editing; keeps a search open (clicking the list shouldn't close it).
    fn cancel_edit_keep_search(&mut self, h: &Hit) {
        if self.st.focus == Focus::Search {
            // Clicking the list keeps the filter; anything in the header ends it on release.
            if matches!(h, Hit::Item(_) | Hit::Blank) {
                self.st.focus = Focus::List;
                unsafe {
                    let _ = KillTimer(Some(self.st.hwnd), TIMER_CARET);
                }
                self.st.dirty.header = true;
            }
        } else {
            self.cancel_edit();
        }
    }

    fn place_caret(&mut self, x: f32) {
        let size = 14.0;
        let fonts = &self.gfx.gpu.fonts;
        let width = |s: &str| fonts.measure(s, size, sivix_compositor::Weight::Regular).0;
        let focus = self.st.focus;
        let te = match focus {
            Focus::Search => self.st.search.as_mut(),
            Focus::Path => self.st.path_edit.as_mut(),
            _ => None,
        };
        if let Some(te) = te {
            let at = te.index_at(x.max(0.0), width);
            te.place_caret(at, false);
        }
        self.st.caret_on = true;
        self.st.dirty.header = true;
    }

    pub fn lbutton_dblclk(&mut self, lp: LPARAM) {
        let (x, y) = self.pos(lp);
        match self.hit(x, y) {
            Hit::Item(i) => {
                if self.st.focus == Focus::Rename {
                    return;
                }
                self.open_item(i);
            }
            Hit::Field | Hit::Pill if self.st.focus != Focus::List => {
                if let Some(te) = self.editor() {
                    te.select_all();
                }
                self.dirty_editor();
            }
            _ => self.lbutton_down(lp),
        }
    }

    pub fn lbutton_up(&mut self, lp: LPARAM) {
        let (x, y) = self.pos(lp);
        let up = self.hit(x, y);
        let down = self.st.mouse_down.take();
        if let Some(d) = &down {
            self.mark(d);
        }
        if down.as_ref() != Some(&up) {
            return;
        }
        let (ctrl, shift) = (key_down(VK_CONTROL), key_down(VK_SHIFT));
        match up {
            Hit::Back => self.back(),
            Hit::Forward => self.forward(),
            Hit::Up => self.up(),
            Hit::Crumb(i) => {
                let crumbs = self.st.crumb_rects(&self.gfx.gpu);
                if let Some((_, path, _)) = crumbs.get(i) {
                    if self.st.focus != Focus::Path {
                        self.go(path.clone());
                    }
                }
            }
            Hit::Pill => {
                if self.st.focus != Focus::Path {
                    self.start_path_edit();
                }
            }
            Hit::SearchBtn => {
                if self.st.search.is_some() {
                    self.close_search();
                } else {
                    self.open_search("");
                }
            }
            Hit::Refresh => self.command(CMD_REFRESH),
            Hit::Cmd(k) => self.run_cmd(k),
            Hit::Col(key) => {
                let at = SORTS.iter().position(|(k, _)| *k == key).unwrap_or(0) as u32;
                if self.st.sort == key {
                    self.command(CMD_DESC);
                } else {
                    self.command(CMD_SORT + at);
                }
            }
            Hit::ViewBtn => self.toggle_view(),
            Hit::MenuBtn => {
                let g = self.st.geom();
                let items = self.main_menu();
                self.request_menu(items, g.menu.x, g.menu.y + g.menu.h + 4.0);
            }
            Hit::Min => unsafe {
                let _ = ShowWindow(self.st.hwnd, SW_MINIMIZE);
            },
            Hit::Max => self.toggle_maximize(),
            Hit::Close => unsafe {
                let _ = PostMessageW(Some(self.st.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            Hit::Side(i) => {
                let list = self.st.side_list();
                match list.get(i).map(|e| &e.target) {
                    Some(Target::Path(p)) => self.go(p.clone()),
                    Some(Target::Trash) => {
                        shellops::open(std::path::Path::new("shell:RecycleBinFolder"), self.st.hwnd);
                    }
                    _ => {}
                }
            }
            // A click on one of several selected items (no modifier) narrows to it.
            Hit::Item(i) if !ctrl && !shift && self.st.sel.len() > 1 && self.st.sel.contains(i) => {
                self.st.sel.select_only(i);
                self.st.dirty.content = true;
                self.st.dirty.status = true;
            }
            _ => {}
        }
    }

    pub fn xbutton_up(&mut self, wp: WPARAM) {
        match (wp.0 >> 16) & 0xffff {
            1 => self.back(),
            2 => self.forward(),
            _ => {}
        }
    }

    pub fn wheel(&mut self, wp: WPARAM) {
        let delta = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32 / 120.0;
        let max = self.st.max_scroll();
        let t = (self.st.scroll.target() - delta * 120.0).clamp(0.0, max);
        self.st.scroll.set_target(t);
    }

    pub fn right_click(&mut self, lp: LPARAM) {
        let (x, y) = self.pos(lp);
        match self.hit(x, y) {
            Hit::Item(i) => {
                if !self.st.sel.contains(i) {
                    self.st.sel.select_only(i);
                    self.st.dirty.content = true;
                    self.st.dirty.status = true;
                }
                let items = self.item_menu();
                self.request_menu(items, x, y);
            }
            Hit::Blank => {
                self.st.sel.clear();
                self.st.dirty.content = true;
                self.st.dirty.status = true;
                let items = self.background_menu();
                self.request_menu(items, x, y);
            }
            _ => {}
        }
    }

    /// A button of the Windows command bar or the Glass dock.
    fn run_cmd(&mut self, k: CmdKind) {
        if !cmd_enabled(&self.st, k) {
            return;
        }
        let rect = self
            .st
            .geom()
            .cmds
            .iter()
            .find(|(_, c)| *c == k)
            .map(|(r, _)| *r)
            .unwrap_or_default();
        match k {
            CmdKind::New => self.command(CMD_NEWFOLDER),
            CmdKind::Cut => self.command(CMD_CUT),
            CmdKind::Copy => self.command(CMD_COPY),
            CmdKind::Paste => self.command(CMD_PASTE),
            CmdKind::Rename => self.command(CMD_RENAME),
            CmdKind::Trash => self.command(CMD_TRASH),
            CmdKind::View => self.toggle_view(),
            CmdKind::Sort => {
                let items = match self.sort_menu() {
                    MenuItem::Sub { items, .. } => items,
                    other => vec![other],
                };
                self.request_menu(items, rect.x, rect.y + rect.h + 4.0);
            }
            CmdKind::More => {
                let items = self.main_menu();
                self.request_menu(items, rect.x, rect.y + rect.h + 4.0);
            }
        }
    }

    fn request_menu(&mut self, items: Vec<MenuItem>, x: f32, y: f32) {
        let s = self.st.scale;
        let mut pt = windows::Win32::Foundation::POINT {
            x: (x * s) as i32,
            y: (y * s) as i32,
        };
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(self.st.hwnd, &mut pt);
        }
        self.st.menu_req = Some((items, pt.x, pt.y));
    }

    // --- Menus --------------------------------------------------------------------

    fn sort_menu(&self) -> MenuItem {
        let mut items: Vec<MenuItem> = SORTS
            .iter()
            .enumerate()
            .map(|(i, (k, label))| MenuItem::check(CMD_SORT + i as u32, *label, self.st.sort == *k))
            .collect();
        items.push(MenuItem::Separator);
        items.push(MenuItem::check(CMD_DESC, "Descending", !self.st.asc));
        MenuItem::Sub {
            label: "Sort by".into(),
            items,
        }
    }

    fn item_menu(&self) -> Vec<MenuItem> {
        let sel = self.st.selected_entries();
        let one = sel.len() == 1;
        let mut m = vec![MenuItem::item(CMD_OPEN, "Open"), MenuItem::Separator];
        m.push(MenuItem::item(CMD_CUT, "Cut"));
        m.push(MenuItem::item(CMD_COPY, "Copy"));
        m.push(MenuItem::Separator);
        if one {
            m.push(MenuItem::item(CMD_RENAME, "Rename"));
        }
        m.push(MenuItem::item(CMD_TRASH, "Move to Trash"));
        m.push(MenuItem::Separator);
        m.push(MenuItem::item(CMD_COPYPATH, "Copy path"));
        if one {
            let starred = self.st.is_starred_path(&sel[0].path);
            m.push(MenuItem::item(CMD_STAR, if starred { "Remove star" } else { "Star" }));
            m.push(MenuItem::item(CMD_PROPS, "Properties"));
        }
        m
    }

    fn background_menu(&self) -> Vec<MenuItem> {
        let virt = is_starred(self.st.loc());
        let mut m = Vec::new();
        if virt {
            m.push(MenuItem::disabled("New folder"));
        } else {
            m.push(MenuItem::item(CMD_NEWFOLDER, "New folder"));
        }
        m.push(MenuItem::item(CMD_PASTE, "Paste"));
        m.push(MenuItem::Separator);
        m.push(MenuItem::item(CMD_SELALL, "Select all"));
        m.push(self.sort_menu());
        m.push(MenuItem::check(CMD_HIDDEN, "Show hidden files", self.st.show_hidden));
        m.push(MenuItem::Separator);
        m.push(MenuItem::item(CMD_REFRESH, "Refresh"));
        m
    }

    fn main_menu(&self) -> Vec<MenuItem> {
        let virt = is_starred(self.st.loc());
        let mut m = Vec::new();
        if virt {
            m.push(MenuItem::disabled("New folder"));
        } else {
            m.push(MenuItem::item(CMD_NEWFOLDER, "New folder"));
        }
        m.push(MenuItem::Separator);
        m.push(self.sort_menu());
        m.push(MenuItem::check(CMD_HIDDEN, "Show hidden files", self.st.show_hidden));
        m.push(MenuItem::Separator);
        m.push(MenuItem::item(CMD_REFRESH, "Refresh"));
        m
    }

    pub fn command(&mut self, id: u32) {
        let hwnd = self.st.hwnd;
        let paths = |me: &Self| -> Vec<PathBuf> {
            me.st.selected_entries().iter().map(|e| e.path.clone()).collect()
        };
        match id {
            CMD_OPEN => self.open_selection(),
            CMD_CUT => {
                let p = paths(self);
                shellops::clipboard_set_files(hwnd, &p, true);
            }
            CMD_COPY => {
                let p = paths(self);
                shellops::clipboard_set_files(hwnd, &p, false);
            }
            CMD_PASTE => self.paste(),
            CMD_RENAME => {
                if let Some(i) = self.st.sel.focus().or_else(|| self.st.sel.indices().first().copied()) {
                    self.begin_rename(i);
                }
            }
            CMD_TRASH => self.trash(),
            CMD_COPYPATH => {
                let text = paths(self)
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("\r\n");
                shellops::clipboard_set_text(hwnd, &text);
            }
            CMD_STAR => {
                if let Some(e) = self.st.selected_entries().first() {
                    let p = e.path.clone();
                    if let Some(at) = self.st.starred.iter().position(|s| *s == p) {
                        self.st.starred.remove(at);
                    } else {
                        self.st.starred.push(p);
                    }
                    save_starred(&self.st.starred);
                    if is_starred(self.st.loc()) {
                        self.st.load_current(true);
                    }
                }
            }
            CMD_PROPS => {
                if let Some(e) = self.st.selected_entries().first() {
                    shellops::properties(&e.path.clone(), hwnd);
                }
            }
            CMD_NEWFOLDER => self.new_folder(),
            CMD_HIDDEN => {
                self.st.show_hidden = !self.st.show_hidden;
                self.st.save_prefs();
                self.refresh();
            }
            CMD_REFRESH => {
                self.st.purge_all = true;
                self.st.drives = shellops::drives();
                self.st.dirty.side = true;
                self.refresh();
            }
            CMD_SELALL => {
                let n = self.st.items.len();
                self.st.sel.select_all(n);
                self.st.dirty.content = true;
                self.st.dirty.status = true;
            }
            CMD_DESC => {
                self.st.asc = !self.st.asc;
                self.st.save_prefs();
                self.st.resort();
            }
            c if (CMD_SORT..CMD_SORT + 4).contains(&c) => {
                self.st.sort = SORTS[(c - CMD_SORT) as usize].0;
                self.st.save_prefs();
                self.st.resort();
            }
            _ => {}
        }
    }

    pub fn toggle_view(&mut self) {
        self.st.mode = match self.st.mode {
            ViewMode::Grid => ViewMode::List,
            ViewMode::List => ViewMode::Grid,
        };
        self.st.save_prefs();
        let focus = self.st.sel.focus();
        self.st.relayout();
        if let Some(i) = focus {
            let y = self.st.layout.scroll_to_show(i, 0.0, self.st.view_h());
            self.st.scroll.snap(y.min(self.st.max_scroll()));
        } else {
            self.st.scroll.snap(0.0);
        }
        self.st.dirty.header = true;
    }

    pub fn toggle_maximize(&mut self) {
        unsafe {
            let _ = ShowWindow(
                self.st.hwnd,
                if IsZoomed(self.st.hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE },
            );
        }
    }

    // --- File operations ----------------------------------------------------------

    fn trash(&mut self) {
        let p: Vec<PathBuf> = self.st.selected_entries().iter().map(|e| e.path.clone()).collect();
        if p.is_empty() {
            return;
        }
        shellops::recycle(self.st.hwnd, &p);
        self.st.starred.retain(|s| !p.contains(s));
        save_starred(&self.st.starred);
        self.st.load_current(true);
    }

    fn paste(&mut self) {
        let loc = self.st.loc().to_path_buf();
        if is_starred(&loc) {
            return;
        }
        if let Some((paths, cut)) = shellops::clipboard_get_files(self.st.hwnd) {
            shellops::transfer(self.st.hwnd, &paths, &loc, cut);
            if cut {
                // Moved files can't be pasted again.
                shellops::clipboard_set_text(self.st.hwnd, "");
            }
            self.st.load_current(true);
        }
    }

    pub fn new_folder(&mut self) {
        let loc = self.st.loc().to_path_buf();
        if is_starred(&loc) {
            return;
        }
        let name = unique_folder_name(|n| loc.join(n).exists(), "New folder");
        match std::fs::create_dir(loc.join(&name)) {
            Ok(()) => {
                self.close_search();
                self.st.load_current(true);
                if let Some(i) = self.st.items.iter().position(|e| e.name == name) {
                    self.st.sel.select_only(i);
                    self.begin_rename(i);
                }
            }
            Err(e) => self.notice(format!("Couldn't create the folder: {e}")),
        }
    }

    // --- Keyboard -----------------------------------------------------------------

    pub fn key_down(&mut self, wp: WPARAM) {
        let vk = VIRTUAL_KEY(wp.0 as u16);
        let (ctrl, shift, alt) = (key_down(VK_CONTROL), key_down(VK_SHIFT), key_down(VK_MENU));
        if self.st.focus != Focus::List {
            self.edit_key(vk, ctrl, shift);
            return;
        }
        let letter = |c: char| vk.0 == c as u16;
        let h = self.st.view_h();
        match vk {
            VK_LEFT if alt => self.back(),
            VK_RIGHT if alt => self.forward(),
            VK_UP if alt => self.up(),
            VK_LEFT => self.arrow(Dir::Left, shift),
            VK_RIGHT => self.arrow(Dir::Right, shift),
            VK_UP => self.arrow(Dir::Up, shift),
            VK_DOWN => self.arrow(Dir::Down, shift),
            VK_HOME | VK_END => {
                let n = self.st.items.len();
                if n > 0 {
                    let i = if vk == VK_HOME { 0 } else { n - 1 };
                    self.select_move(i, shift);
                }
            }
            VK_PRIOR | VK_NEXT => {
                let sign = if vk == VK_PRIOR { -1.0 } else { 1.0 };
                let t = (self.st.scroll.target() + sign * h * 0.9).clamp(0.0, self.st.max_scroll());
                self.st.scroll.set_target(t);
            }
            VK_RETURN => self.open_selection(),
            VK_BACK => self.up(),
            VK_F5 => self.command(CMD_REFRESH),
            VK_F2 => self.command(CMD_RENAME),
            VK_DELETE => self.trash(),
            VK_ESCAPE => {
                if self.st.search.is_some() {
                    self.close_search();
                } else if !self.st.sel.is_empty() {
                    self.st.sel.clear();
                    self.st.dirty.content = true;
                    self.st.dirty.status = true;
                }
            }
            _ if ctrl && letter('A') => self.command(CMD_SELALL),
            _ if ctrl && letter('C') => self.command(CMD_COPY),
            _ if ctrl && letter('X') => self.command(CMD_CUT),
            _ if ctrl && letter('V') => self.command(CMD_PASTE),
            _ if ctrl && letter('L') => self.start_path_edit(),
            _ if ctrl && letter('F') => self.open_search(""),
            _ if ctrl && letter('H') => self.command(CMD_HIDDEN),
            _ if ctrl && shift && letter('N') => self.new_folder(),
            _ => {}
        }
    }

    fn arrow(&mut self, d: Dir, extend: bool) {
        if self.st.items.is_empty() {
            return;
        }
        let from = self.st.sel.focus().unwrap_or(0);
        let to = if self.st.sel.is_empty() {
            0
        } else {
            self.st.layout.neighbor(from, d)
        };
        self.select_move(to, extend);
    }

    fn select_move(&mut self, to: usize, extend: bool) {
        if extend {
            self.st.sel.click(to, false, true);
        } else {
            self.st.sel.select_only(to);
        }
        let y = self.st.layout.scroll_to_show(to, self.st.scroll.target(), self.st.view_h());
        self.st.scroll.set_target(y.min(self.st.max_scroll()));
        self.st.dirty.content = true;
        self.st.dirty.status = true;
    }

    fn edit_key(&mut self, vk: VIRTUAL_KEY, ctrl: bool, shift: bool) {
        let hwnd = self.st.hwnd;
        let focus = self.st.focus;
        match vk {
            VK_ESCAPE => {
                self.cancel_edit();
                return;
            }
            VK_RETURN => {
                self.commit_edit();
                return;
            }
            VK_DOWN if focus == Focus::Search => {
                if !self.st.items.is_empty() {
                    self.st.focus = Focus::List;
                    self.st.sel.select_only(0);
                    self.st.dirty.content = true;
                    self.st.dirty.status = true;
                    self.st.dirty.header = true;
                }
                return;
            }
            _ => {}
        }
        let before = self.editor().map(|t| t.text());
        if let Some(te) = self.editor() {
            match vk {
                VK_LEFT => te.left(shift),
                VK_RIGHT => te.right(shift),
                VK_HOME => te.home(shift),
                VK_END => te.end(shift),
                VK_BACK => te.backspace(),
                VK_DELETE => te.delete(),
                _ if ctrl && vk.0 == 'A' as u16 => te.select_all(),
                _ if ctrl && vk.0 == 'C' as u16 => {
                    let t = te.selected_text();
                    if !t.is_empty() {
                        shellops::clipboard_set_text(hwnd, &t);
                    }
                }
                _ if ctrl && vk.0 == 'X' as u16 => {
                    let t = te.selected_text();
                    if !t.is_empty() {
                        shellops::clipboard_set_text(hwnd, &t);
                        te.insert("");
                    }
                }
                _ if ctrl && vk.0 == 'V' as u16 => {
                    if let Some(t) = shellops::clipboard_get_text(hwnd) {
                        let one_line: String = t.chars().filter(|c| !c.is_control()).collect();
                        te.insert(&one_line);
                    }
                }
                _ => {}
            }
        }
        self.after_edit(before);
    }

    fn after_edit(&mut self, before: Option<String>) {
        let after = self.editor().map(|t| t.text());
        self.st.caret_on = true;
        self.dirty_editor();
        if self.st.focus == Focus::Search && before != after {
            self.st.sel.clear();
            self.st.refilter();
            self.st.scroll.snap(0.0);
        }
    }

    pub fn char_typed(&mut self, wp: WPARAM) {
        let unit = wp.0 as u16;
        if unit < 0x20 || unit == 0x7f {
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
        if self.st.focus == Focus::List {
            if ch == ' ' || key_down(VK_CONTROL) || key_down(VK_MENU) {
                return;
            }
            // Typing in the list starts a search, like GNOME Files.
            let existed = self.st.search.is_some();
            let typed = ch.to_string();
            self.open_search(if existed { "" } else { &typed });
            if let Some(te) = self.st.search.as_mut() {
                if existed {
                    te.insert(&ch.to_string());
                }
                te.end(false);
            }
            self.st.sel.clear();
            self.st.refilter();
            self.st.scroll.snap(0.0);
            self.st.dirty.header = true;
            return;
        }
        let before = self.editor().map(|t| t.text());
        if let Some(te) = self.editor() {
            te.insert(&ch.to_string());
        }
        self.after_edit(before);
    }

    pub fn caret_tick(&mut self) {
        self.st.caret_on = !self.st.caret_on;
        self.dirty_editor();
    }
}

// Anchors used by window.rs.
pub fn caption_zone(st: &State, x: f32, y: f32, gpu: &sivix_compositor::Gpu) -> bool {
    let top = match st.look {
        FilesLook::Classic => HEADER_H,
        FilesLook::Windows => WIN_TABS_H,
        FilesLook::Glass => GL_MARGIN + GL_HEADER_H + 10.0,
    };
    if y >= top {
        return false;
    }
    if st.look == FilesLook::Classic && x < SIDE_W {
        return true;
    }
    matches!(st.hit_at(gpu, x, y), Hit::None)
}
