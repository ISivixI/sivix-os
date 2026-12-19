//! The Files window: state, geometry and drawing. Input lives in `input.rs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sivix_core::files_look::FilesLook;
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
    Cmd(CmdKind),
    Col(SortKey),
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmdKind {
    New,
    Cut,
    Copy,
    Paste,
    Rename,
    Trash,
    Sort,
    View,
    More,
}

/// The four layers' rectangles in window coordinates (logical px).
#[derive(Clone, Copy)]
pub struct Frame {
    pub side: Rect,
    pub header: Rect,
    pub content: Rect,
    pub status: Rect,
}

pub struct Geom {
    pub back: Rect,
    pub fwd: Rect,
    pub up: Rect,
    pub refresh: Rect,
    /// Where the path segments sit.
    pub pill: Rect,
    /// The address bar's background (Windows style tucks the refresh button inside it).
    pub bar: Rect,
    pub field: Option<Rect>,
    pub search: Rect,
    pub view: Rect,
    pub menu: Rect,
    pub min: Rect,
    pub max: Rect,
    pub close: Rect,
    /// Command bar buttons (Windows style) or dock buttons (Glass).
    pub cmds: Vec<(Rect, CmdKind)>,
    /// Sortable column headings (Windows style, list view).
    pub cols: Vec<(Rect, SortKey)>,
    /// The floating dock behind the buttons (Glass).
    pub dock: Option<Rect>,
}

/// Where the list view's columns sit, relative to the content's left edge.
pub struct ListCols {
    pub name_x: f32,
    pub name_w: f32,
    pub kind: Option<(f32, f32)>,
    pub size: (f32, f32),
    pub modified: (f32, f32),
}

pub fn list_cols(w: f32) -> ListCols {
    let inset = sivix_files_core::grid::LIST_INSET;
    let right = w - inset - 14.0;
    let kind_w = if w > 760.0 { 150.0 } else { 0.0 };
    let (size_w, mod_w) = (90.0, 170.0);
    let kind_x = right - kind_w;
    let size_x = kind_x - size_w;
    let mod_x = size_x - mod_w;
    let name_x = inset + 52.0;
    ListCols {
        name_x,
        name_w: mod_x - name_x,
        kind: (kind_w > 0.0).then_some((kind_x, kind_w)),
        size: (size_x, size_w),
        modified: (mod_x, mod_w),
    }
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
    pub look: FilesLook,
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
        self.frame().content.w.max(100.0)
    }
    pub fn view_h(&self) -> f32 {
        self.frame().content.h.max(100.0)
    }
    pub fn loc(&self) -> &Path {
        self.hist.current()
    }
    pub fn max_scroll(&self) -> f32 {
        (self.layout.content_height() - self.view_h()).max(0.0)
    }

    /// Where the four layers go for the current look.
    pub fn frame(&self) -> Frame {
        let (w, h) = (self.lw(), self.lh());
        match self.look {
            FilesLook::Classic => Frame {
                side: Rect::new(0.0, 0.0, SIDE_W, h),
                header: Rect::new(SIDE_W, 0.0, w - SIDE_W, HEADER_H),
                content: Rect::new(SIDE_W, HEADER_H, w - SIDE_W, h - HEADER_H - STATUS_H),
                status: Rect::new(SIDE_W, h - STATUS_H, w - SIDE_W, STATUS_H),
            },
            FilesLook::Windows => {
                let cols = if self.mode == ViewMode::List { WIN_COLS_H } else { 0.0 };
                Frame {
                    side: Rect::new(0.0, WIN_TOP_H, WIN_SIDE_W, h - WIN_TOP_H - WIN_STATUS_H),
                    header: Rect::new(0.0, 0.0, w, WIN_TOP_H + cols),
                    content: Rect::new(
                        WIN_SIDE_W,
                        WIN_TOP_H + cols,
                        w - WIN_SIDE_W,
                        h - WIN_TOP_H - cols - WIN_STATUS_H,
                    ),
                    status: Rect::new(0.0, h - WIN_STATUS_H, w, WIN_STATUS_H),
                }
            }
            FilesLook::Glass => {
                let cw = w - GL_CONTENT_X - GL_MARGIN;
                let top = GL_MARGIN + GL_HEADER_H + 10.0;
                let bottom = GL_MARGIN + GL_STATUS_H + 6.0;
                Frame {
                    // The backdrop and the floating sidebar share one full-window layer.
                    side: Rect::new(0.0, 0.0, w, h),
                    header: Rect::new(GL_CONTENT_X, GL_MARGIN, cw, GL_HEADER_H),
                    content: Rect::new(GL_CONTENT_X, top, cw, h - top - bottom),
                    status: Rect::new(GL_CONTENT_X, h - GL_MARGIN - GL_STATUS_H, cw, GL_STATUS_H),
                }
            }
        }
    }

    pub fn geom(&self) -> Geom {
        let w = self.lw();
        let f = self.frame();
        let none = Rect::default();
        match self.look {
            FilesLook::Classic | FilesLook::Glass => {
                let glass = self.look == FilesLook::Glass;
                let hd = f.header;
                let y = hd.y + (hd.h - BTN) / 2.0;
                let r = |x: f32| Rect::new(x, y, BTN, BTN);
                let edge = if glass { hd.x + hd.w } else { w - 10.0 };
                let close = r(edge - BTN);
                let max = r(close.x - BTN);
                let min = r(max.x - BTN);
                let (menu, view, search) = if glass {
                    (none, none, r(min.x - 10.0 - BTN))
                } else {
                    let menu = r(min.x - 14.0 - BTN);
                    let view = r(menu.x - BTN - 2.0);
                    (menu, view, r(view.x - BTN - 2.0))
                };
                let x0 = hd.x + if glass { 0.0 } else { 16.0 };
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
                let pill = Rect::new(left, y, (right - left).max(80.0), BTN);
                let mut cmds = Vec::new();
                let mut dock = None;
                if glass {
                    let st = f.status;
                    let dw = 324.0f32.min(st.w);
                    let d = Rect::new(st.x + (st.w - dw) / 2.0, st.y + 6.0, dw, 40.0);
                    let mut x = d.x + 6.0;
                    for (k, bw) in [
                        (CmdKind::New, 92.0),
                        (CmdKind::Sort, 84.0),
                        (CmdKind::View, 84.0),
                        (CmdKind::More, 44.0),
                    ] {
                        cmds.push((Rect::new(x, d.y + 4.0, bw, 32.0), k));
                        x += bw + 4.0;
                    }
                    dock = Some(d);
                }
                Geom {
                    back,
                    fwd,
                    up,
                    refresh,
                    pill,
                    bar: pill,
                    field,
                    search,
                    view,
                    menu,
                    min,
                    max,
                    close,
                    cmds,
                    cols: Vec::new(),
                    dock,
                }
            }
            FilesLook::Windows => {
                let y = WIN_TABS_H + (WIN_NAV_H - BTN) / 2.0;
                let r = |x: f32| Rect::new(x, y, BTN, BTN);
                let bw = 46.0;
                let close = Rect::new(w - bw, 0.0, bw, WIN_TABS_H);
                let max = Rect::new(close.x - bw, 0.0, bw, WIN_TABS_H);
                let min = Rect::new(max.x - bw, 0.0, bw, WIN_TABS_H);
                let back = r(12.0);
                let fwd = r(12.0 + BTN + 2.0);
                let up = r(12.0 + 2.0 * (BTN + 2.0));
                let search = Rect::new(w - 12.0 - 250.0, y, 250.0, BTN);
                let field = self.search.is_some().then_some(search);
                let bx = up.x + BTN + 10.0;
                let bar = Rect::new(bx, y, (search.x - 12.0 - bx).max(160.0), BTN);
                let refresh = Rect::new(bar.x + bar.w - BTN, y, BTN, BTN);
                let pill = Rect::new(bar.x + 4.0, y, (bar.w - BTN - 8.0).max(80.0), BTN);
                // Command bar.
                let cy = WIN_TABS_H + WIN_NAV_H + (WIN_CMD_H - 34.0) / 2.0;
                let mut cmds = vec![(Rect::new(12.0, cy, 84.0, 34.0), CmdKind::New)];
                let mut x = 12.0 + 84.0 + 14.0;
                for k in [CmdKind::Cut, CmdKind::Copy, CmdKind::Paste, CmdKind::Rename, CmdKind::Trash] {
                    cmds.push((Rect::new(x, cy, 36.0, 34.0), k));
                    x += 38.0;
                }
                x += 12.0;
                cmds.push((Rect::new(x, cy, 84.0, 34.0), CmdKind::Sort));
                x += 86.0;
                cmds.push((Rect::new(x, cy, 84.0, 34.0), CmdKind::View));
                x += 86.0;
                cmds.push((Rect::new(x, cy, 36.0, 34.0), CmdKind::More));
                // Column headings.
                let mut cols = Vec::new();
                if self.mode == ViewMode::List {
                    let c = list_cols(f.content.w);
                    let (cx, top, ch) = (f.content.x, WIN_TOP_H, WIN_COLS_H);
                    cols.push((Rect::new(cx + c.name_x, top, c.name_w, ch), SortKey::Name));
                    cols.push((Rect::new(cx + c.modified.0, top, c.modified.1, ch), SortKey::Modified));
                    if let Some((kx, kw)) = c.kind {
                        cols.push((Rect::new(cx + kx, top, kw, ch), SortKey::Kind));
                    }
                    cols.push((Rect::new(cx + c.size.0, top, c.size.1, ch), SortKey::Size));
                }
                Geom {
                    back,
                    fwd,
                    up,
                    refresh,
                    pill,
                    bar,
                    field,
                    search,
                    view: none,
                    menu: none,
                    min,
                    max,
                    close,
                    cmds,
                    cols,
                    dock: None,
                }
            }
        }
    }

    /// What the title of the current folder is (the Windows style shows it on its tab).
    pub fn title(&self) -> String {
        let loc = self.loc();
        if is_starred(loc) {
            return "Starred".into();
        }
        breadcrumbs(loc, Some(&self.places.home))
            .last()
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| "Files".into())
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

    /// Left edge, first row, width and row height of the sidebar list.
    fn side_metrics(&self) -> (f32, f32, f32, f32) {
        match self.look {
            FilesLook::Classic => (10.0, 76.0, SIDE_W - 20.0, SIDE_ITEM_H),
            FilesLook::Windows => (8.0, WIN_TOP_H + 10.0, WIN_SIDE_W - 16.0, 34.0),
            FilesLook::Glass => (GL_MARGIN + 10.0, GL_MARGIN + 64.0, GL_SIDE_W - 20.0, 36.0),
        }
    }

    pub fn side_list(&self) -> Vec<SideEntry> {
        let mut v = Vec::new();
        let (sx, sy, sw, ih) = self.side_metrics();
        let mut y = sy;
        let mut add = |v: &mut Vec<SideEntry>, label: &str, icon: &'static str, tint: u32, target: Target| {
            v.push(SideEntry {
                rect: Rect::new(sx, y, sw, ih),
                label: label.to_string(),
                icon,
                tint: Color::hex(tint),
                target,
                drive: None,
                heading: false,
            });
            y += ih + 2.0;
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
                rect: Rect::new(sx, y, sw, 22.0),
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
                    rect: Rect::new(sx, y, sw, 56.0),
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
        let f = self.frame();
        let g = self.geom();
        for (r, hit) in [
            (g.back, Hit::Back),
            (g.fwd, Hit::Forward),
            (g.up, Hit::Up),
            (g.refresh, Hit::Refresh),
            (g.min, Hit::Min),
            (g.max, Hit::Max),
            (g.close, Hit::Close),
        ] {
            if r.contains(x, y) {
                return hit;
            }
        }
        for (r, k) in &g.cmds {
            if r.contains(x, y) {
                return Hit::Cmd(*k);
            }
        }
        for (r, k) in &g.cols {
            if r.contains(x, y) {
                return Hit::Col(*k);
            }
        }
        if g.field.is_some_and(|f| f.contains(x, y)) {
            return Hit::Field;
        }
        for (r, hit) in [(g.search, Hit::SearchBtn), (g.view, Hit::ViewBtn), (g.menu, Hit::MenuBtn)] {
            if r.contains(x, y) {
                return hit;
            }
        }
        if g.pill.contains(x, y) {
            for (i, (r, _, _)) in self.crumb_rects(gpu).iter().enumerate() {
                if r.contains(x, y) {
                    return Hit::Crumb(i);
                }
            }
            return Hit::Pill;
        }
        if g.bar.contains(x, y) {
            return Hit::None;
        }
        for (i, e) in self.side_list().iter().enumerate() {
            if !e.heading && e.rect.contains(x, y) {
                return Hit::Side(i);
            }
        }
        if f.content.contains(x, y) {
            let cy = y - f.content.y + self.scroll.value();
            return match self.layout.hit(x - f.content.x, cy) {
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
        // The list view's column heading changes the frame in the Windows style.
        self.dirty.header = true;
        self.dirty.side = true;
        self.dirty.layout = true;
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

fn shift(o: Rect, r: Rect) -> Rect {
    Rect::new(r.x - o.x, r.y - o.y, r.w, r.h)
}

/// The Glass look's backdrop: a deep red gradient with soft glows, since the look is drawn
/// rather than borrowed from the system's blur.
fn glass_backdrop(p: &Painter, w: f32, h: f32) {
    p.fill_rrect_vgradient(0.0, 0.0, w, h, 0.0, Color::hex(0x2c0d16), Color::hex(0x0d0407));
    p.fill_glow(w * 0.28, h * 0.02, h * 0.85, Color::hex(0xe01b24).with_alpha(0.30));
    p.fill_glow(w * 0.96, h * 1.0, h * 0.95, Color::hex(0xb0124a).with_alpha(0.32));
    p.fill_glow(w * 0.02, h * 1.0, h * 0.6, Color::hex(0xff4a3a).with_alpha(0.16));
}

pub fn draw_side(p: &mut Painter, st: &State) {
    let o = st.frame().side;
    match st.look {
        FilesLook::Classic => {
            p.fill_rect(0.0, 0.0, o.w, o.h, side_bg());
            p.fill_rect(o.w - 1.0, 0.0, 1.0, o.h, separator());
            p.fill_rrect_vgradient(18.0, 18.0, 28.0, 28.0, 8.0, Color::hex(0xf2434c), Color::hex(0xc9141d));
            icons::folder_colored(p, 23.0, 23.0, 18.0, Color::WHITE, None);
            p.text("Files", 56.0, 16.0, 120.0, 32.0, 16.0, Weight::Semibold, Align::Leading, text());
        }
        FilesLook::Windows => {
            p.fill_rect(0.0, 0.0, o.w, o.h, win_side_bg());
            p.fill_rect(o.w - 1.0, 0.0, 1.0, o.h, separator());
        }
        FilesLook::Glass => {
            glass_backdrop(p, o.w, o.h);
            let (ix, iy, iw, ih) = (GL_MARGIN, GL_MARGIN, GL_SIDE_W, o.h - 2.0 * GL_MARGIN);
            p.soft_shadow(ix, iy, iw, ih, 22.0, Color::BLACK.with_alpha(0.30), 16.0);
            p.fill_rrect_vgradient(ix, iy, iw, ih, 22.0, Color::WHITE.with_alpha(0.13), Color::WHITE.with_alpha(0.05));
            p.stroke_rrect(ix + 0.5, iy + 0.5, iw - 1.0, ih - 1.0, 22.0, glass_edge(), 1.0);
            p.fill_rrect_vgradient(ix + 16.0, iy + 16.0, 28.0, 28.0, 8.0, Color::hex(0xf2434c), Color::hex(0xc9141d));
            icons::folder_colored(p, ix + 21.0, iy + 21.0, 18.0, Color::WHITE, None);
            p.text("Files", ix + 54.0, iy + 14.0, 110.0, 32.0, 16.0, Weight::Semibold, Align::Leading, text());
        }
    }
    let radius = match st.look {
        FilesLook::Classic => 10.0,
        FilesLook::Windows => 6.0,
        FilesLook::Glass => 12.0,
    };

    let loc = st.loc().to_path_buf();
    for (i, e) in st.side_list().iter().enumerate() {
        let r = shift(o, e.rect);
        if e.heading {
            p.text(&e.label, r.x + 12.0, r.y, r.w, r.h, 11.5, Weight::Semibold, Align::Leading, faint());
            continue;
        }
        let current = matches!(&e.target, Target::Path(t) if *t == loc);
        if current {
            let c = if st.look == FilesLook::Windows { accent().with_alpha(0.16) } else { selected() };
            p.fill_rrect(r.x, r.y, r.w, r.h, radius, c);
            if st.look == FilesLook::Windows {
                p.fill_rrect(r.x + 1.0, r.y + 8.0, 3.0, r.h - 16.0, 1.5, accent());
            }
        } else if st.hover == Hit::Side(i) {
            p.fill_rrect(r.x, r.y, r.w, r.h, radius, hover());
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

/// Back, forward, up and refresh. `base` puts a faint plate behind each (Glass).
fn draw_nav(p: &Painter, st: &State, o: Rect, radius: f32, base: Option<Color>) {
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
        let r = shift(o, r);
        if enabled {
            if let Some(c) = base {
                p.fill_rrect(r.x, r.y, r.w, r.h, radius, c);
            }
            button_bg(p, r, hv(hit.clone()), down(hit), radius);
        }
        icon_in(p, icon, r, 16.0, if enabled { icon_color() } else { icon_dim() });
    }
}

/// The path: a bar with clickable segments, or the editable text.
fn draw_address(p: &Painter, st: &State, gpu: &Gpu, o: Rect, radius: f32, fill: Color, edge: Option<Color>) {
    let g = st.geom();
    let bar = shift(o, g.bar);
    let pill = shift(o, g.pill);
    p.fill_rrect(bar.x, bar.y, bar.w, bar.h, radius, fill);
    if let Some(c) = edge {
        p.stroke_rrect(bar.x + 0.5, bar.y + 0.5, bar.w - 1.0, bar.h - 1.0, radius, c, 1.0);
    }
    if st.focus == Focus::Path {
        p.stroke_rrect(bar.x, bar.y, bar.w, bar.h, radius, accent(), 1.5);
        if let Some(te) = &st.path_edit {
            draw_edit(p, te, pill.x + 14.0, pill.y, pill.w - 28.0, pill.h, 14.0, st.caret_on, text());
        }
    } else {
        let crumbs = st.crumb_rects(gpu);
        let last = crumbs.len().saturating_sub(1);
        for (i, (r, _, name)) in crumbs.iter().enumerate() {
            let r = shift(o, *r);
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
}

/// The search box. `b` is in header coordinates.
fn draw_search_box(p: &Painter, st: &State, b: Rect, radius: f32, fill: Color, edge: Option<Color>) {
    p.fill_rrect(b.x, b.y, b.w, b.h, radius, fill);
    let active = st.search.is_some();
    if active {
        p.stroke_rrect(b.x, b.y, b.w, b.h, radius, accent(), 1.5);
    } else if let Some(c) = edge {
        let c = if st.hover == Hit::SearchBtn { c.with_alpha((c.a * 2.0).min(1.0)) } else { c };
        p.stroke_rrect(b.x + 0.5, b.y + 0.5, b.w - 1.0, b.h - 1.0, radius, c, 1.0);
    }
    p.icon("system-search", b.x + 10.0, b.y + (b.h - 16.0) / 2.0, 16.0, icon_dim());
    match st.search.as_ref() {
        Some(te) => {
            if te.is_empty() {
                p.text("Search", b.x + 34.0, b.y, b.w - 44.0, b.h, 14.0, Weight::Regular, Align::Leading, faint());
            }
            draw_edit(p, te, b.x + 34.0, b.y, b.w - 44.0, b.h, 14.0, st.caret_on && st.focus == Focus::Search, text());
        }
        None => {
            p.text("Search", b.x + 34.0, b.y, b.w - 44.0, b.h, 14.0, Weight::Regular, Align::Leading, faint());
        }
    }
}

pub fn draw_header(p: &mut Painter, st: &State, gpu: &Gpu) {
    match st.look {
        FilesLook::Classic => draw_header_round(p, st, gpu, false),
        FilesLook::Glass => draw_header_round(p, st, gpu, true),
        FilesLook::Windows => draw_header_windows(p, st, gpu),
    }
}

/// The Classic and Glass headers share their layout; Glass floats on the backdrop.
fn draw_header_round(p: &mut Painter, st: &State, gpu: &Gpu, glass: bool) {
    let o = st.frame().header;
    let g = st.geom();
    let hv = |h: Hit| st.hover == h;
    let down = |h: Hit| st.mouse_down.as_ref() == Some(&h);
    let plate = glass.then(glass_fill);
    if !glass {
        p.fill_rect(0.0, 0.0, o.w, o.h, header_bg());
        p.fill_rect(0.0, o.h - 1.0, o.w, 1.0, separator());
    }
    let rad = if glass { 18.0 } else { 10.0 };
    draw_nav(p, st, o, rad, plate);
    if glass {
        draw_address(p, st, gpu, o, rad, glass_fill(), Some(glass_edge()));
    } else {
        draw_address(p, st, gpu, o, rad, Color::BLACK.with_alpha(0.22), None);
    }

    if let Some(f) = g.field {
        let f = shift(o, f);
        let fill = if glass { glass_fill() } else { Color::BLACK.with_alpha(0.22) };
        draw_search_box(p, st, f, rad, fill, None);
    }
    let sb = shift(o, g.search);
    if st.search.is_some() {
        p.fill_rrect(sb.x, sb.y, sb.w, sb.h, rad, selected());
    } else {
        if let Some(c) = plate {
            p.fill_rrect(sb.x, sb.y, sb.w, sb.h, rad, c);
        }
        button_bg(p, sb, hv(Hit::SearchBtn), down(Hit::SearchBtn), rad);
    }
    icon_in(p, "system-search", sb, 16.0, icon_color());

    if !glass {
        let vb = shift(o, g.view);
        button_bg(p, vb, hv(Hit::ViewBtn), down(Hit::ViewBtn), 10.0);
        let vicon = if st.mode == ViewMode::Grid { "view-list" } else { "view-grid" };
        icon_in(p, vicon, vb, 16.0, icon_color());
        let mb = shift(o, g.menu);
        button_bg(p, mb, hv(Hit::MenuBtn), down(Hit::MenuBtn), 10.0);
        icon_in(p, "open-menu", mb, 16.0, icon_color());
    }

    for (r, hit, icon) in [
        (g.min, Hit::Min, "window-minimize"),
        (g.max, Hit::Max, if st.maximized { "window-restore" } else { "window-maximize" }),
        (g.close, Hit::Close, "window-close"),
    ] {
        let r = shift(o, r);
        if hv(hit.clone()) || down(hit.clone()) {
            let c = if hit == Hit::Close { Color::hex(0xe01b24) } else { pressed() };
            p.fill_circle(r.x + r.w / 2.0, r.y + r.h / 2.0, 14.0, c);
        } else if glass {
            p.fill_circle(r.x + r.w / 2.0, r.y + r.h / 2.0, 14.0, glass_fill());
        }
        icon_in(p, icon, r, 14.0, icon_color());
    }
}

fn cmd_icon(k: CmdKind) -> &'static str {
    match k {
        CmdKind::New => "list-add",
        CmdKind::Cut => "edit-cut",
        CmdKind::Copy => "edit-copy",
        CmdKind::Paste => "edit-paste",
        CmdKind::Rename => "document-edit",
        CmdKind::Trash => "edit-delete",
        CmdKind::Sort => "view-sort-ascending",
        CmdKind::View => "view-list",
        CmdKind::More => "open-menu",
    }
}

/// Whether a command can be used right now (Windows style greys out the rest).
pub fn cmd_enabled(st: &State, k: CmdKind) -> bool {
    match k {
        CmdKind::Cut | CmdKind::Copy | CmdKind::Rename | CmdKind::Trash => !st.sel.is_empty(),
        CmdKind::New => !is_starred(st.loc()),
        _ => true,
    }
}

/// One command button: the accent "New", a labelled dropdown, or a bare icon.
fn draw_cmd(p: &Painter, st: &State, r: Rect, k: CmdKind, radius: f32) {
    let hovered = st.hover == Hit::Cmd(k);
    let pressed_now = st.mouse_down.as_ref() == Some(&Hit::Cmd(k));
    let enabled = cmd_enabled(st, k);
    let ink = if enabled { icon_color() } else { icon_dim() };
    match k {
        CmdKind::New => {
            let c = if hovered { Color::hex(0xf2434c) } else { accent() };
            p.fill_rrect(r.x, r.y, r.w, r.h, radius, if pressed_now { Color::hex(0xc9141d) } else { c });
            p.icon("list-add", r.x + 14.0, r.y + (r.h - 16.0) / 2.0, 16.0, Color::WHITE);
            p.text("New", r.x + 38.0, r.y, r.w - 44.0, r.h, 14.0, Weight::Semibold, Align::Leading, Color::WHITE);
        }
        CmdKind::Sort | CmdKind::View => {
            button_bg(p, r, hovered, pressed_now, radius);
            let (icon, label) = if k == CmdKind::Sort {
                (if st.asc { "view-sort-ascending" } else { "view-sort-descending" }, "Sort")
            } else {
                (if st.mode == ViewMode::Grid { "view-list" } else { "view-grid" }, "View")
            };
            p.icon(icon, r.x + 10.0, r.y + (r.h - 16.0) / 2.0, 16.0, ink);
            p.text(label, r.x + 32.0, r.y, r.w - 52.0, r.h, 13.5, Weight::Medium, Align::Leading, text());
            p.icon("pan-down", r.x + r.w - 22.0, r.y + (r.h - 12.0) / 2.0, 12.0, icon_dim());
        }
        _ => {
            if enabled {
                button_bg(p, r, hovered, pressed_now, radius);
            }
            icon_in(p, cmd_icon(k), r, 17.0, ink);
        }
    }
}

fn draw_header_windows(p: &mut Painter, st: &State, gpu: &Gpu) {
    let o = st.frame().header;
    let g = st.geom();
    let w = o.w;
    let hv = |h: Hit| st.hover == h;
    let down = |h: Hit| st.mouse_down.as_ref() == Some(&h);

    // Tab strip, nav row and command bar.
    p.fill_rect(0.0, 0.0, w, WIN_TABS_H, win_tabs_bg());
    p.fill_rect(0.0, WIN_TABS_H, w, WIN_NAV_H + WIN_CMD_H, win_bar_bg());
    p.fill_rect(0.0, WIN_TOP_H - 1.0, w, 1.0, separator());
    // The one tab, joined to the bar below it.
    p.fill_rrect(10.0, 8.0, 224.0, WIN_TABS_H - 8.0 + 8.0, 9.0, win_bar_bg());
    icons::folder(p, 22.0, 13.0, 20.0, &st.title());
    let title = fit(p, &st.title(), 13.5, Weight::Medium, 170.0);
    p.text(&title, 50.0, 8.0, 176.0, WIN_TABS_H - 8.0, 13.5, Weight::Medium, Align::Leading, text());

    for (r, hit, icon) in [
        (g.min, Hit::Min, "window-minimize"),
        (g.max, Hit::Max, if st.maximized { "window-restore" } else { "window-maximize" }),
        (g.close, Hit::Close, "window-close"),
    ] {
        if hv(hit.clone()) || down(hit.clone()) {
            let c = if hit == Hit::Close { Color::hex(0xe01b24) } else { pressed() };
            p.fill_rect(r.x, r.y, r.w, r.h, c);
        }
        icon_in(p, icon, r, 13.0, icon_color());
    }

    draw_nav(p, st, o, 6.0, None);
    draw_address(p, st, gpu, o, 6.0, win_field_bg(), Some(Color::WHITE.with_alpha(0.09)));
    draw_search_box(p, st, g.search, 6.0, win_field_bg(), Some(Color::WHITE.with_alpha(0.09)));

    for (r, k) in &g.cmds {
        draw_cmd(p, st, *r, *k, 6.0);
    }
    // Dividers: after "New" and before "Sort".
    for (r, k) in &g.cmds {
        match k {
            CmdKind::New => p.fill_rect(r.x + r.w + 6.0, r.y + 6.0, 1.0, r.h - 12.0, separator()),
            CmdKind::Sort => p.fill_rect(r.x - 7.0, r.y + 6.0, 1.0, r.h - 12.0, separator()),
            _ => {}
        }
    }

    // Column headings for the details list.
    if !g.cols.is_empty() {
        let (x0, y0) = (WIN_SIDE_W, WIN_TOP_H);
        p.fill_rect(x0, y0, w - x0, WIN_COLS_H, win_content_bg());
        p.fill_rect(x0, y0 + WIN_COLS_H - 1.0, w - x0, 1.0, separator());
        for (r, key) in &g.cols {
            if st.hover == Hit::Col(*key) {
                p.fill_rect(r.x - 6.0, r.y + 3.0, r.w + 6.0, r.h - 6.0, hover());
            }
            let label = match key {
                SortKey::Name => "Name",
                SortKey::Modified => "Date modified",
                SortKey::Kind => "Type",
                SortKey::Size => "Size",
            };
            let trailing = *key == SortKey::Size;
            let active = st.sort == *key;
            let col = if active { text() } else { dim() };
            let lw = p.measure(label, 12.5, Weight::Medium).0;
            if trailing {
                p.text(label, r.x, r.y, r.w - 12.0, r.h, 12.5, Weight::Medium, Align::Trailing, col);
            } else {
                p.text(label, r.x, r.y, r.w, r.h, 12.5, Weight::Medium, Align::Leading, col);
            }
            if active {
                let icon = if st.asc { "view-sort-ascending" } else { "view-sort-descending" };
                let ax = if trailing { r.x + r.w - 12.0 - lw - 18.0 } else { r.x + lw + 6.0 };
                p.icon(icon, ax, r.y + (r.h - 12.0) / 2.0, 12.0, icon_dim());
            }
        }
    }
}

fn icon_color() -> Color {
    icon()
}

pub fn draw_status(p: &mut Painter, st: &State) {
    let o = st.frame().status;
    let (w, h) = (o.w, o.h);
    match st.look {
        FilesLook::Classic => {
            p.fill_rect(0.0, 0.0, w, h, header_bg());
            p.fill_rect(0.0, 0.0, w, 1.0, separator());
            p.text(&st.status_left(), 20.0, 0.0, w / 2.0 - 20.0, h, 12.5, Weight::Regular, Align::Leading, dim());
            p.text(&st.status_right(), w / 2.0, 0.0, w / 2.0 - 20.0, h, 12.5, Weight::Regular, Align::Trailing, dim());
        }
        FilesLook::Windows => {
            p.fill_rect(0.0, 0.0, w, h, win_tabs_bg());
            p.fill_rect(0.0, 0.0, w, 1.0, separator());
            let count = st.status_right();
            p.text(&count, 16.0, 0.0, w / 2.0, h, 12.5, Weight::Regular, Align::Leading, dim());
            let sel = st.status_left();
            if !sel.is_empty() {
                let x = 16.0 + p.measure(&count, 12.5, Weight::Regular).0 + 22.0;
                p.fill_rect(x - 11.0, 10.0, 1.0, h - 20.0, separator());
                p.text(&sel, x, 0.0, w / 2.0, h, 12.5, Weight::Regular, Align::Leading, dim());
            }
        }
        FilesLook::Glass => {
            let g = st.geom();
            let Some(dock) = g.dock else { return };
            let d = shift(o, dock);
            p.soft_shadow(d.x, d.y, d.w, d.h, 20.0, Color::BLACK.with_alpha(0.32), 14.0);
            p.fill_rrect(d.x, d.y, d.w, d.h, 20.0, Color::hex(0x2a1218).with_alpha(0.72));
            p.fill_rrect(d.x, d.y, d.w, d.h, 20.0, glass_fill_strong());
            p.stroke_rrect(d.x + 0.5, d.y + 0.5, d.w - 1.0, d.h - 1.0, 20.0, glass_edge(), 1.0);
            for (r, k) in &g.cmds {
                draw_cmd(p, st, shift(o, *r), *k, 16.0);
            }
            let side = ((w - d.w) / 2.0 - 14.0).max(0.0);
            let left = fit(p, &st.status_left(), 12.5, Weight::Regular, side);
            p.text(&left, 4.0, 0.0, side, h, 12.5, Weight::Regular, Align::Leading, dim());
            let right = fit(p, &st.status_right(), 12.5, Weight::Regular, side);
            p.text(&right, w - side - 4.0, 0.0, side, h, 12.5, Weight::Regular, Align::Trailing, dim());
        }
    }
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
    match st.look {
        FilesLook::Classic => p.fill_rect(0.0, 0.0, w, h, content_bg()),
        FilesLook::Windows => p.fill_rect(0.0, 0.0, w, h, win_content_bg()),
        FilesLook::Glass => {}
    }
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
        let radius = match (st.look, list) {
            (FilesLook::Classic, true) => 9.0,
            (FilesLook::Classic, false) => 14.0,
            (FilesLook::Windows, true) => 5.0,
            (FilesLook::Windows, false) => 8.0,
            (FilesLook::Glass, true) => 14.0,
            (FilesLook::Glass, false) => 20.0,
        };
        match st.look {
            FilesLook::Classic => {
                if is_sel {
                    p.fill_rrect(r.x, r.y, r.w, r.h, radius, selected());
                    p.stroke_rrect(r.x + 0.75, r.y + 0.75, r.w - 1.5, r.h - 1.5, radius, accent(), 1.5);
                } else if hovered {
                    p.fill_rrect(r.x, r.y, r.w, r.h, radius, hover());
                }
            }
            FilesLook::Windows => {
                if is_sel {
                    p.fill_rrect(r.x, r.y, r.w, r.h, radius, accent().with_alpha(0.16));
                    p.stroke_rrect(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, radius, accent().with_alpha(0.5), 1.0);
                } else if hovered {
                    p.fill_rrect(r.x, r.y, r.w, r.h, radius, hover());
                }
            }
            FilesLook::Glass => {
                let base = if hovered && !is_sel { glass_fill_strong() } else { glass_fill() };
                p.fill_rrect(r.x, r.y, r.w, r.h, radius, base);
                if is_sel {
                    p.fill_rrect(r.x, r.y, r.w, r.h, radius, accent().with_alpha(0.22));
                    p.stroke_rrect(r.x + 0.75, r.y + 0.75, r.w - 1.5, r.h - 1.5, radius, accent(), 1.5);
                } else {
                    p.stroke_rrect(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, radius, glass_edge(), 1.0);
                }
            }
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
            let c = list_cols(w);
            let name_w = c.name_w;
            if let Some(rn) = renaming {
                draw_rename(p, rn, c.name_x - 4.0, r.y + 6.0, name_w.max(80.0), r.h - 12.0, 14.0, st.caret_on);
            } else {
                let name = fit(p, &e.name, 14.0, Weight::Medium, name_w);
                p.text(&name, c.name_x, r.y, name_w, r.h, 14.0, Weight::Medium, Align::Leading, text());
            }
            if let Some((kx, kw)) = c.kind {
                p.text(e.kind.label(), kx, r.y, kw, r.h, 13.0, Weight::Regular, Align::Leading, dim());
            }
            p.text(&if e.is_dir { String::new() } else { meta.clone() }, c.size.0, r.y, c.size.1 - 12.0, r.h, 13.0, Weight::Regular, Align::Trailing, dim());
            let modified = e
                .modified
                .and_then(shellops::stamp)
                .map(|t| when(t, st.now))
                .unwrap_or_default();
            p.text(&modified, c.modified.0, r.y, c.modified.1 - 8.0, r.h, 13.0, Weight::Regular, Align::Leading, dim());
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
        let px = |v: f32| (v * s).ceil() as u32;
        let f = st.frame();

        if d.layout {
            gfx.side.set_offset(f.side.x * s, f.side.y * s);
            gfx.header.set_offset(f.header.x * s, f.header.y * s);
            gfx.status.set_offset(f.status.x * s, f.status.y * s);
            gfx.content.set_offset(f.content.x * s, f.content.y * s);
        }
        if d.side {
            let _ = gfx.side.draw(&gfx.gpu, px(f.side.w), px(f.side.h), s, |p| draw_side(p, st));
        }
        // The Windows command bar greys buttons out with the selection.
        if d.header || (st.look == FilesLook::Windows && d.status) {
            let _ = gfx.header.draw(&gfx.gpu, px(f.header.w), px(f.header.h), s, |p| draw_header(p, st, &gfx.gpu));
        }
        if d.status {
            let _ = gfx.status.draw(&gfx.gpu, px(f.status.w), px(f.status.h), s, |p| draw_status(p, st));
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
            let _ = gfx.content.draw(&gfx.gpu, px(f.content.w), px(f.content.h), s, |p| {
                draw_content(p, st, cache, &mut wanted)
            });
            for j in wanted.jobs {
                st.worker.submit(j);
            }
        }
        // Content eases in after a navigation.
        let e = st.entering.value();
        gfx.content.set_opacity(e);
        gfx.content.set_offset_f(f.content.x * s, (f.content.y + (1.0 - e) * 10.0) * s);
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
