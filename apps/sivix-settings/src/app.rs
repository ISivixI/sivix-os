//! The Settings window: state, layout and drawing. Input lives in `input.rs`.
//!
//! Layout is computed once into a flat list of `Item`s (rectangles in content
//! coordinates); drawing and hit-testing both walk that list, so they can't disagree.

use sivix_compositor::{now_seconds, Align, Color, FrameClock, Gpu, Layer, Painter, Weight, WindowTarget};
use sivix_files_core::{Rect, TextEdit};
use sivix_settings_core::{category, search, Action, Native, CATEGORIES, ENTRIES};
use sivix_theme::motion::Animated;
use windows::Win32::Foundation::HWND;

use crate::native::{self, Val, Values};
use crate::updater::UpdateState;
use crate::theme::*;

pub const ROW_H: f32 = 56.0;
pub const SLIDER_W: f32 = 200.0;
const BTN: f32 = 36.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Home,
    Category(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    None,
    Back,
    Min,
    Max,
    Close,
    Search,
    Update,
    Card(usize),
    Row(usize),
    Slider(usize),
    Blank,
}

#[derive(Default, Clone, Copy)]
pub struct Dirty {
    pub header: bool,
    pub content: bool,
    pub layout: bool,
    pub anim: bool,
}

impl Dirty {
    pub fn all() -> Self {
        Self { header: true, content: true, layout: true, anim: true }
    }
}

pub enum Kind {
    Profile,
    SearchBox,
    /// The update banner at the top of the home screen.
    Update,
    Title(String),
    Card(usize),
    /// Rounded surface behind a group of rows.
    GroupBg,
    Row { entry: usize, first: bool, last: bool, crumb: bool },
    Empty(String),
}

pub struct Item {
    pub r: Rect,
    pub kind: Kind,
}

#[derive(Default)]
pub struct Built {
    pub items: Vec<Item>,
    pub height: f32,
    /// Entry indices shown as rows, in order (for keyboard selection).
    pub rows: Vec<usize>,
}

pub struct Gfx {
    pub gpu: Gpu,
    pub target: WindowTarget,
    pub clock: FrameClock,
    pub header: Layer,
    pub content: Layer,
}

pub struct State {
    pub hwnd: HWND,
    pub scale: f32,
    pub pw: u32,
    pub ph: u32,
    pub maximized: bool,
    pub view: View,
    pub query: TextEdit,
    pub focus_search: bool,
    pub caret_on: bool,
    pub hover: Hit,
    pub mouse_down: Option<Hit>,
    pub scroll: Animated,
    pub entering: Animated,
    pub open_anim: Animated,
    pub last_frame: Option<f64>,
    pub dirty: Dirty,
    pub tracking: bool,
    pub vals: Values,
    pub built: Built,
    /// Keyboard-selected row while searching.
    pub sel: usize,
    pub pending_high: Option<u16>,
    pub user: String,
    pub notices: Vec<String>,
    pub update: UpdateState,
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
    pub fn view_h(&self) -> f32 {
        (self.lh() - HEADER_H).max(100.0)
    }
    pub fn searching(&self) -> bool {
        !self.query.is_empty()
    }
    pub fn max_scroll(&self) -> f32 {
        (self.built.height - self.view_h()).max(0.0)
    }

    /// Text shown on a native control's page: None when this PC lacks the thing.
    pub fn val(&self, n: Native) -> Option<Val> {
        self.vals.get(&n).copied().flatten()
    }

    // --- Header geometry (window coordinates) -------------------------------------

    pub fn back_rect(&self) -> Rect {
        Rect::new(14.0, (HEADER_H - BTN) / 2.0, BTN, BTN)
    }
    pub fn win_rects(&self) -> (Rect, Rect, Rect) {
        let y = (HEADER_H - BTN) / 2.0;
        let close = Rect::new(self.lw() - 10.0 - BTN, y, BTN, BTN);
        let max = Rect::new(close.x - BTN, y, BTN, BTN);
        let min = Rect::new(max.x - BTN, y, BTN, BTN);
        (min, max, close)
    }
    /// The search field lives in the header everywhere except the home screen.
    pub fn header_has_search(&self) -> bool {
        self.view != View::Home || self.searching()
    }
    pub fn header_search_rect(&self) -> Rect {
        let (min, _, _) = self.win_rects();
        let w = 300.0_f32.min((self.lw() - 380.0).max(160.0));
        Rect::new(min.x - 14.0 - w, (HEADER_H - BTN) / 2.0, w, BTN)
    }
    pub fn show_back(&self) -> bool {
        self.view != View::Home || self.searching()
    }
    pub fn title(&self) -> String {
        if self.searching() {
            "Search".into()
        } else {
            match self.view {
                View::Home => "Settings".into(),
                View::Category(c) => CATEGORIES[c].title.into(),
            }
        }
    }

    // --- Layout -------------------------------------------------------------------

    pub fn relayout(&mut self) {
        self.built = self.build();
        let max = self.max_scroll();
        if self.scroll.value() > max {
            self.scroll.snap(max);
        }
        self.sel = self.sel.min(self.built.rows.len().saturating_sub(1));
    }

    fn column(&self, max_w: f32) -> (f32, f32) {
        let w = (self.lw() - 56.0).clamp(240.0, max_w);
        ((self.lw() - w) / 2.0, w)
    }

    fn build(&self) -> Built {
        let mut b = Built::default();
        if self.searching() {
            self.build_results(&mut b);
        } else {
            match self.view {
                View::Home => self.build_home(&mut b),
                View::Category(c) => self.build_category(&mut b, CATEGORIES[c].id),
            }
        }
        b
    }

    fn build_home(&self, b: &mut Built) {
        let (x0, w) = self.column(1400.0);
        let mut y = 26.0;
        let wide = w >= 900.0;
        b.items.push(Item { r: Rect::new(x0, y, w, 64.0), kind: Kind::Profile });
        if wide {
            b.items.push(Item { r: Rect::new(x0 + w - 480.0, y + 8.0, 480.0, 48.0), kind: Kind::SearchBox });
            y += 64.0 + 22.0;
        } else {
            y += 64.0 + 12.0;
            b.items.push(Item { r: Rect::new(x0, y, w, 48.0), kind: Kind::SearchBox });
            y += 48.0 + 22.0;
        }
        b.items.push(Item { r: Rect::new(x0, y, w, 76.0), kind: Kind::Update });
        y += 76.0 + 26.0;
        b.items.push(Item { r: Rect::new(x0 + 4.0, y, w, 22.0), kind: Kind::Title("Sivix OS and its parts".into()) });
        y += 32.0;
        let ccols = (((w + 14.0) / (250.0 + 14.0)).floor() as usize).clamp(1, 4);
        let cw = (w - 14.0 * (ccols as f32 - 1.0)) / ccols as f32;
        for i in 0..CATEGORIES.len() {
            let (cx, cy) = ((i % ccols) as f32, (i / ccols) as f32);
            b.items.push(Item {
                r: Rect::new(x0 + cx * (cw + 14.0), y + cy * (140.0 + 14.0), cw, 140.0),
                kind: Kind::Card(i),
            });
        }
        y += CATEGORIES.len().div_ceil(ccols) as f32 * (140.0 + 14.0);
        b.height = y + 14.0;
    }

    fn build_category(&self, b: &mut Built, cat: &str) {
        let (x0, w) = self.column(860.0);
        let mut y = 24.0;
        let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
        for (i, e) in ENTRIES.iter().enumerate().filter(|(_, e)| e.cat == cat) {
            match groups.iter_mut().find(|g| g.0 == e.group) {
                Some(g) => g.1.push(i),
                None => groups.push((e.group, vec![i])),
            }
        }
        for (name, rows) in groups {
            b.items.push(Item { r: Rect::new(x0 + 4.0, y, w, 20.0), kind: Kind::Title(name.into()) });
            y += 28.0;
            self.push_rows(b, x0, w, &mut y, &rows, false);
            y += 22.0;
        }
        b.height = y;
    }

    fn build_results(&self, b: &mut Built) {
        let (x0, w) = self.column(860.0);
        let found = search(&self.query.text());
        let mut y = 24.0;
        if found.is_empty() {
            b.items.push(Item {
                r: Rect::new(x0, y + 40.0, w, 60.0),
                kind: Kind::Empty(format!("No settings match “{}”", self.query.text().trim())),
            });
            b.height = y + 140.0;
            return;
        }
        let n = found.len();
        let head = format!("{n} result{}", if n == 1 { "" } else { "s" });
        b.items.push(Item { r: Rect::new(x0 + 4.0, y, w, 20.0), kind: Kind::Title(head) });
        y += 28.0;
        self.push_rows(b, x0, w, &mut y, &found, true);
        b.height = y + 24.0;
    }

    fn push_rows(&self, b: &mut Built, x0: f32, w: f32, y: &mut f32, rows: &[usize], crumb: bool) {
        let h = rows.len() as f32 * ROW_H;
        b.items.push(Item { r: Rect::new(x0, *y, w, h), kind: Kind::GroupBg });
        for (k, &entry) in rows.iter().enumerate() {
            b.items.push(Item {
                r: Rect::new(x0, *y + k as f32 * ROW_H, w, ROW_H),
                kind: Kind::Row { entry, first: k == 0, last: k + 1 == rows.len(), crumb },
            });
            b.rows.push(entry);
        }
        *y += h;
    }

    // --- Hit testing --------------------------------------------------------------

    pub fn hit_at(&self, x: f32, y: f32) -> Hit {
        if y < HEADER_H {
            let (min, max, close) = self.win_rects();
            if close.contains(x, y) {
                return Hit::Close;
            }
            if max.contains(x, y) {
                return Hit::Max;
            }
            if min.contains(x, y) {
                return Hit::Min;
            }
            if self.show_back() && self.back_rect().contains(x, y) {
                return Hit::Back;
            }
            if self.header_has_search() && self.header_search_rect().contains(x, y) {
                return Hit::Search;
            }
            return Hit::None;
        }
        let cy = y - HEADER_H + self.scroll.value();
        for it in self.built.items.iter().rev() {
            if !it.r.contains(x, cy) {
                continue;
            }
            match &it.kind {
                Kind::SearchBox => return Hit::Search,
                Kind::Update => return Hit::Update,
                Kind::Card(i) => return Hit::Card(*i),
                Kind::Row { entry, .. } => {
                    if let Action::Slider(_) = ENTRIES[*entry].action {
                        if self.slider_rect(&it.r).contains(x, cy) {
                            return Hit::Slider(*entry);
                        }
                    }
                    return Hit::Row(*entry);
                }
                _ => {}
            }
        }
        Hit::Blank
    }

    /// The draggable track of a slider row (content coordinates), padded for easy grabbing.
    pub fn slider_rect(&self, row: &Rect) -> Rect {
        let x = row.x + row.w - 16.0 - 48.0 - SLIDER_W;
        Rect::new(x - 8.0, row.y + 8.0, SLIDER_W + 16.0, ROW_H - 16.0)
    }

    /// Level 0..1 for a pointer at window x on the slider of `entry`.
    pub fn slider_level(&self, entry: usize, x: f32) -> Option<f32> {
        let it = self.built.items.iter().find(|i| matches!(i.kind, Kind::Row { entry: e, .. } if e == entry))?;
        let left = it.r.x + it.r.w - 16.0 - 48.0 - SLIDER_W;
        Some(((x - left) / SLIDER_W).clamp(0.0, 1.0))
    }

    pub fn page_count(&self) -> usize {
        ENTRIES.len()
    }
}

// --- Drawing ----------------------------------------------------------------------

fn fit(p: &Painter, text: &str, size: f32, weight: Weight, max_w: f32) -> String {
    if p.measure(text, size, weight).0 <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let s: String = chars[..mid].iter().collect::<String>() + "…";
        if p.measure(&s, size, weight).0 <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

fn icon_in(p: &Painter, name: &str, r: Rect, size: f32, c: Color) {
    p.icon(name, r.x + (r.w - size) / 2.0, r.y + (r.h - size) / 2.0, size, c);
}

/// A coloured rounded tile with a white icon, the app's visual signature.
fn chip(p: &Painter, name: &str, x: f32, y: f32, s: f32, fill: Color) {
    p.fill_rrect(x, y, s, s, s * 0.3, fill);
    p.icon(name, x + s * 0.22, y + s * 0.22, s * 0.56, Color::WHITE);
}

fn toggle(p: &Painter, x: f32, y: f32, on: bool, enabled: bool) {
    let bg = if on { accent() } else { track() };
    let bg = if enabled { bg } else { bg.with_alpha(0.4) };
    p.fill_rrect(x, y, 44.0, 26.0, 13.0, bg);
    let kx = if on { x + 21.0 } else { x + 3.0 };
    p.fill_circle(kx + 10.0, y + 13.0, 10.0, Color::WHITE);
}

fn slider(p: &Painter, x: f32, cy: f32, level: f32, enabled: bool) {
    p.fill_rrect(x, cy - 3.0, SLIDER_W, 6.0, 3.0, track());
    let fill = if enabled { accent() } else { faint() };
    p.fill_rrect(x, cy - 3.0, (SLIDER_W * level).max(6.0), 6.0, 3.0, fill);
    p.fill_circle(x + SLIDER_W * level, cy, 8.0, Color::WHITE);
}

#[allow(clippy::too_many_arguments)]
fn edit_text(p: &Painter, te: &TextEdit, x: f32, y: f32, w: f32, h: f32, size: f32, caret_on: bool) {
    let full = te.text();
    let width = |s: &str| p.measure(s, size, Weight::Regular).0;
    let caret_x = width(&te.before_caret());
    let shift = (caret_x - (w - 6.0)).max(0.0);
    p.push_clip(x, y, w, h);
    if let Some((a, b)) = te.selection() {
        let pre = |n: usize| -> f32 { width(&full.chars().take(n).collect::<String>()) };
        let (x0, x1) = (pre(a), pre(b));
        p.fill_rrect(x - shift + x0, y + 5.0, x1 - x0, h - 10.0, 4.0, accent().with_alpha(0.55));
    }
    p.text(&full, x - shift, y, w + shift, h, size, Weight::Regular, Align::Leading, text());
    if caret_on {
        p.fill_rect(x - shift + caret_x, y + 7.0, 1.5, h - 14.0, text());
    }
    p.pop_clip();
}

/// The search field, drawn the same way in the header and on the home screen.
fn draw_search_field(p: &Painter, st: &State, r: Rect, size: f32, radius: f32, big: bool) {
    p.fill_rrect(r.x, r.y, r.w, r.h, radius, field());
    if st.focus_search {
        p.stroke_rrect(r.x + 0.75, r.y + 0.75, r.w - 1.5, r.h - 1.5, radius, accent(), 1.5);
    }
    let pad = if big { 20.0 } else { 12.0 };
    p.icon("sx-search", r.x + pad, r.y + (r.h - 16.0) / 2.0, 16.0, Color::hex(0x8e8e98));
    let tx = r.x + pad + 26.0;
    if st.query.is_empty() {
        let hint = if big { "Search settings: night light, default apps, VPN…" } else { "Search settings" };
        let hint = fit(p, hint, size, Weight::Regular, r.w - pad - 26.0 - if big { 70.0 } else { 12.0 });
        p.text(&hint, tx, r.y, r.w, r.h, size, Weight::Regular, Align::Leading, dim());
        if big && !st.focus_search {
            let (bx, by) = (r.x + r.w - 62.0, r.y + (r.h - 22.0) / 2.0);
            p.stroke_rrect(bx, by, 48.0, 22.0, 6.0, track(), 1.0);
            p.text("Ctrl K", bx, by, 48.0, 22.0, 11.0, Weight::Regular, Align::Center, dim());
        }
        if st.focus_search && st.caret_on {
            p.fill_rect(tx, r.y + 9.0, 1.5, r.h - 18.0, text());
        }
    } else {
        edit_text(p, &st.query, tx, r.y, r.w - pad - 26.0 - 12.0, r.h, size, st.focus_search && st.caret_on);
    }
}

fn win_button(p: &Painter, r: Rect, icon: &str, hovered: bool, down: bool, close: bool) {
    if hovered || down {
        let c = if close { Color::hex(0xc01c28).with_alpha(if down { 0.9 } else { 0.75 }) } else if down { pressed() } else { hover() };
        p.fill_rrect(r.x, r.y, r.w, r.h, 10.0, c);
    }
    icon_in(p, icon, r, 16.0, super::theme::icon());
}

pub fn draw_header(p: &mut Painter, st: &State) {
    let w = st.lw();
    p.fill_rect(0.0, 0.0, w, HEADER_H, header_bg());
    p.fill_rect(0.0, HEADER_H - 1.0, w, 1.0, separator());
    let hv = |h: Hit| st.hover == h;
    let down = |h: Hit| st.mouse_down == Some(h);
    let tx = if st.show_back() {
        let r = st.back_rect();
        if down(Hit::Back) {
            p.fill_rrect(r.x, r.y, r.w, r.h, 10.0, pressed());
        } else if hv(Hit::Back) {
            p.fill_rrect(r.x, r.y, r.w, r.h, 10.0, hover());
        }
        icon_in(p, "go-previous", r, 18.0, super::theme::icon());
        r.x + r.w + 12.0
    } else {
        p.fill_rrect_vgradient(20.0, 14.0, 28.0, 28.0, 8.0, Color::hex(0x6a6a76), Color::hex(0x3c3c46));
        p.icon("emblem-system", 26.0, 20.0, 16.0, Color::WHITE);
        58.0
    };
    p.text(&st.title(), tx, 0.0, 300.0, HEADER_H, 16.0, Weight::Semibold, Align::Leading, text());
    if st.header_has_search() {
        draw_search_field(p, st, st.header_search_rect(), 13.5, 10.0, false);
    }
    let (min, max, close) = st.win_rects();
    win_button(p, min, "window-minimize", hv(Hit::Min), down(Hit::Min), false);
    let max_icon = if st.maximized { "window-restore" } else { "window-maximize" };
    win_button(p, max, max_icon, hv(Hit::Max), down(Hit::Max), false);
    win_button(p, close, "window-close", hv(Hit::Close), down(Hit::Close), true);
}

fn on_state(st: &State, n: Native) -> (Option<bool>, String) {
    match st.val(n) {
        Some(Val::On(on)) => (Some(on), if on { "On".into() } else { "Off".into() }),
        Some(Val::Level(l)) => (None, format!("{}%", (l * 100.0).round() as i32)),
        None => (None, if st.vals.contains_key(&n) { "Not available".into() } else { "…".into() }),
    }
}

pub fn draw_content(p: &mut Painter, st: &State) {
    let vh = st.view_h();
    p.fill_rect(0.0, 0.0, st.lw(), vh, content_bg());
    let dy = -st.scroll.value();
    for it in &st.built.items {
        let r = Rect::new(it.r.x, it.r.y + dy, it.r.w, it.r.h);
        if r.y > vh || r.y + r.h < 0.0 {
            continue;
        }
        match &it.kind {
            Kind::GroupBg => {
                p.fill_rrect(r.x, r.y, r.w, r.h, 14.0, surface());
            }
            Kind::Title(t) => p.text(t, r.x, r.y, r.w, r.h, 13.0, Weight::Semibold, Align::Leading, dim()),
            Kind::Empty(t) => {
                p.text(t, r.x, r.y, r.w, 30.0, 17.0, Weight::Semibold, Align::Center, text());
                p.text("Try another word, or pick a category from the home screen.", r.x, r.y + 28.0, r.w, 24.0, 13.5, Weight::Regular, Align::Center, dim());
            }
            Kind::Profile => draw_profile(p, st, r),
            Kind::SearchBox => draw_search_field(p, st, r, 14.0, r.h / 2.0, true),
            Kind::Update => draw_update(p, st, r),
            Kind::Card(c) => draw_card(p, st, *c, r),
            Kind::Row { entry, first, last, crumb } => {
                draw_row(p, st, *entry, r, *first, *last, *crumb);
            }
        }
    }
    // A scroll bar, only when there's something to scroll.
    let total = st.built.height;
    if total > vh + 1.0 {
        let th = (vh * vh / total).max(36.0);
        let ty = (st.scroll.value() / (total - vh)).clamp(0.0, 1.0) * (vh - th);
        p.fill_rrect(st.lw() - 9.0, ty + 2.0, 4.0, th - 4.0, 2.0, Color::WHITE.with_alpha(0.22));
    }
}

fn draw_profile(p: &Painter, st: &State, r: Rect) {
    p.fill_circle(r.x + 28.0, r.y + 32.0, 28.0, accent());
    let initial = st.user.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or("S".into());
    p.text(&initial, r.x, r.y + 4.0, 56.0, 56.0, 22.0, Weight::Semibold, Align::Center, Color::WHITE);
    p.text(&st.user, r.x + 72.0, r.y + 6.0, 360.0, 28.0, 18.0, Weight::Semibold, Align::Leading, text());
    let sub = format!("Sivix OS {} · {} categories, {} pages", sivix_core::update::CURRENT, CATEGORIES.len(), st.page_count());
    p.text(&sub, r.x + 72.0, r.y + 32.0, 460.0, 24.0, 13.0, Weight::Regular, Align::Leading, dim());
}

fn draw_update(p: &Painter, st: &State, r: Rect) {
    let available = matches!(st.update, UpdateState::Available(_));
    p.fill_rrect(r.x, r.y, r.w, r.h, 14.0, if available { accent_soft() } else { surface() });
    if st.hover == Hit::Update && !st.update.busy() {
        p.fill_rrect(r.x, r.y, r.w, r.h, 14.0, hover());
    }
    let tile = if available { accent() } else { track() };
    chip(p, "sx-refresh", r.x + 18.0, r.y + 18.0, 40.0, tile);
    let title = match &st.update {
        UpdateState::Available(rel) => format!("Sivix OS {} is available", rel.version),
        UpdateState::Downloading(_) | UpdateState::Installing(_) => "Updating Sivix OS".to_string(),
        _ => format!("Sivix OS {}", sivix_core::update::CURRENT),
    };
    let label = match &st.update {
        UpdateState::Available(_) => "Update",
        UpdateState::Checking => "Checking…",
        UpdateState::Downloading(_) => "Downloading…",
        UpdateState::Installing(_) => "Installing…",
        _ => "Check for updates",
    };
    let bw = (label.chars().count() as f32 * 8.0 + 36.0).max(96.0);
    let bx = r.x + r.w - 18.0 - bw;
    let by = r.y + (r.h - 36.0) / 2.0;
    let tw = (bx - (r.x + 74.0) - 16.0).max(60.0);
    let title = fit(p, &title, 15.5, Weight::Semibold, tw);
    p.text(&title, r.x + 74.0, r.y + 14.0, tw, 24.0, 15.5, Weight::Semibold, Align::Leading, text());
    let line = fit(p, &st.update.line(), 13.0, Weight::Regular, tw);
    p.text(&line, r.x + 74.0, r.y + 40.0, tw, 20.0, 13.0, Weight::Regular, Align::Leading, dim());
    if available {
        p.fill_rrect(bx, by, bw, 36.0, 18.0, accent());
        p.text(label, bx, by, bw, 36.0, 13.5, Weight::Semibold, Align::Center, Color::WHITE);
    } else {
        p.fill_rrect(bx, by, bw, 36.0, 18.0, track());
        let c = if st.update.busy() { dim() } else { text() };
        p.text(label, bx, by, bw, 36.0, 13.5, Weight::Medium, Align::Center, c);
    }
}

/// Rows on the Updates page show live text instead of their fixed description.
fn live_desc(st: &State, cmd: &str) -> Option<String> {
    match cmd {
        "update:check" => Some(st.update.line()),
        "update:install" => Some(match &st.update {
            UpdateState::Available(r) => format!("Install version {} now. Sivix OS restarts by itself.", r.version),
            UpdateState::UpToDate => "You're already on the latest version.".to_string(),
            UpdateState::Downloading(_) | UpdateState::Installing(_) => st.update.line(),
            _ => "Looks for a newer release first, then installs it.".to_string(),
        }),
        _ => None,
    }
}

fn draw_card(p: &Painter, st: &State, c: usize, r: Rect) {
    let cat = &CATEGORIES[c];
    p.fill_rrect(r.x, r.y, r.w, r.h, 14.0, surface());
    if st.hover == Hit::Card(c) {
        p.fill_rrect(r.x, r.y, r.w, r.h, 14.0, hover());
    }
    chip(p, cat.icon, r.x + 16.0, r.y + 16.0, 34.0, Color::hex(cat.color));
    let count = sivix_settings_core::count_of(cat.id);
    let n = format!("{count} pages");
    p.text(&n, r.x, r.y + 16.0, r.w - 16.0, 34.0, 12.0, Weight::Regular, Align::Trailing, dim());
    let title = fit(p, cat.title, 15.0, Weight::Semibold, r.w - 16.0 - 44.0 - 12.0 - 64.0);
    p.text(&title, r.x + 60.0, r.y + 16.0, r.w - 70.0, 34.0, 15.0, Weight::Semibold, Align::Leading, text());
    for (k, line) in cat.blurb.iter().enumerate() {
        let line = fit(p, line, 13.0, Weight::Regular, r.w - 32.0);
        p.text(&line, r.x + 16.0, r.y + 62.0 + k as f32 * 22.0, r.w - 24.0, 22.0, 13.0, Weight::Regular, Align::Leading, dim());
    }
}

fn draw_row(p: &Painter, st: &State, entry: usize, r: Rect, first: bool, last: bool, crumb: bool) {
    let e = &ENTRIES[entry];
    let selected = crumb && st.built.rows.get(st.sel) == Some(&entry);
    let hovered = matches!(st.hover, Hit::Row(i) | Hit::Slider(i) if i == entry);
    let tint = if selected { Some(accent_soft()) } else if hovered { Some(hover()) } else { None };
    if let Some(c) = tint {
        match (first, last) {
            (true, true) => p.fill_rrect(r.x, r.y, r.w, r.h, 14.0, c),
            (true, false) => {
                p.push_clip(r.x, r.y, r.w, r.h);
                p.fill_rrect(r.x, r.y, r.w, r.h + 14.0, 14.0, c);
                p.pop_clip();
            }
            (false, true) => {
                p.push_clip(r.x, r.y, r.w, r.h);
                p.fill_rrect(r.x, r.y - 14.0, r.w, r.h + 14.0, 14.0, c);
                p.pop_clip();
            }
            _ => p.fill_rect(r.x, r.y, r.w, r.h, c),
        }
    }
    if !first {
        p.fill_rect(r.x, r.y, r.w, 1.0, separator());
    }
    // Native controls on the right decide how much room the text has.
    let mut right = r.x + r.w - 16.0;
    let mut available = true;
    // Still reading the value (first moments after opening) is not "missing".
    let mut loading = false;
    match e.action {
        Action::Switch(n) => {
            let (on, _) = on_state(st, n);
            available = on.is_some();
            loading = !st.vals.contains_key(&n);
            right -= 44.0;
            toggle(p, right, r.y + (r.h - 26.0) / 2.0, on == Some(true), available);
        }
        Action::Slider(n) => {
            let level = match st.val(n) {
                Some(Val::Level(l)) => Some(l),
                _ => None,
            };
            available = level.is_some();
            loading = !st.vals.contains_key(&n);
            let l = level.unwrap_or(0.0);
            p.text(&format!("{}", (l * 100.0).round() as i32), right - 40.0, r.y, 40.0, r.h, 13.0, Weight::Regular, Align::Trailing, dim());
            right -= 48.0 + SLIDER_W;
            slider(p, right, r.y + r.h / 2.0, l, available);
        }
        // Pages we don't change ourselves open in Windows Settings: marked so it's clear
        // when a click leaves this app.
        Action::Uri(_) => {
            p.icon("send-to", right - 16.0, r.y + (r.h - 16.0) / 2.0, 16.0, Color::hex(0x8e8e98));
            right -= 24.0;
        }
        Action::Run(_) => {
            p.icon("go-next", right - 16.0, r.y + (r.h - 16.0) / 2.0, 16.0, Color::hex(0x8e8e98));
            right -= 24.0;
        }
    }
    let mut x = r.x + 16.0;
    if crumb {
        let ci = category(e.cat).unwrap_or(0);
        chip(p, CATEGORIES[ci].icon, x, r.y + (r.h - 32.0) / 2.0, 32.0, Color::hex(CATEGORIES[ci].color));
        x += 46.0;
    }
    let tw = (right - x - 16.0).max(40.0);
    let title = fit(p, e.title, 14.5, Weight::Regular, tw);
    let tc = if available || loading { text() } else { dim() };
    p.text(&title, x, r.y + 8.0, tw, 22.0, 14.5, Weight::Regular, Align::Leading, tc);
    let desc = if available || loading {
        if crumb {
            let ci = category(e.cat).unwrap_or(0);
            format!("{} › {}", CATEGORIES[ci].title, e.desc)
        } else if let Action::Run(c) = e.action {
            live_desc(st, c).unwrap_or_else(|| e.desc.to_string())
        } else {
            e.desc.to_string()
        }
    } else {
        "Not available on this PC.".to_string()
    };
    let desc = fit(p, &desc, 12.5, Weight::Regular, tw);
    p.text(&desc, x, r.y + 30.0, tw, 18.0, 12.5, Weight::Regular, Align::Leading, dim());
}

impl App {
    /// Redraws whatever changed and publishes it in one commit.
    pub fn flush(&mut self) {
        let d = std::mem::take(&mut self.st.dirty);
        if !(d.header || d.content || d.layout || d.anim) {
            return;
        }
        let (st, gfx) = (&mut self.st, &mut self.gfx);
        let s = st.scale;
        let (lw, lh) = (st.lw(), st.lh());
        let px = |v: f32| (v * s).ceil() as u32;
        if d.layout {
            st.relayout();
            gfx.header.set_offset(0.0, 0.0);
            gfx.content.set_offset(0.0, HEADER_H * s);
        }
        if d.header || d.layout {
            let _ = gfx.header.draw(&gfx.gpu, px(lw), px(HEADER_H), s, |p| draw_header(p, st));
        }
        if d.content || d.layout {
            let _ = gfx.content.draw(&gfx.gpu, px(lw), px(lh - HEADER_H), s, |p| draw_content(p, st));
        }
        // Content eases in after a navigation.
        let e = st.entering.value();
        gfx.content.set_opacity(e);
        gfx.content.set_offset_f(0.0, (HEADER_H + (1.0 - e) * 10.0) * s);
        gfx.target.root.set_opacity(st.open_anim.value());
        let _ = gfx.gpu.commit();
    }

    /// Starts the frame clock if anything is still moving.
    pub fn animate(&mut self) {
        let st = &self.st;
        if st.scroll.is_moving() || st.entering.is_moving() || st.open_anim.is_moving() {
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

    /// Fresh values from the worker thread.
    pub fn on_native(&mut self) {
        let got = native::drain();
        if got.is_empty() {
            return;
        }
        for (n, v) in got {
            // A slider being dragged keeps showing the pointer, not the stale read.
            if self.st.mouse_down.is_some() && matches!(n, Native::Volume | Native::Brightness) {
                continue;
            }
            self.st.vals.insert(n, v);
        }
        self.st.dirty.header = true;
        self.st.dirty.content = true;
        self.flush();
    }

    /// Results of the update check or download arrived from a worker thread.
    pub fn on_update(&mut self) {
        use crate::updater::{self, Event};
        use sivix_core::update::{self, CheckError};
        for ev in updater::drain() {
            match ev {
                Event::Checked(r) => {
                    // A check that finishes while a download is running must not undo it.
                    if matches!(self.st.update, UpdateState::Downloading(_) | UpdateState::Installing(_)) {
                        continue;
                    }
                    self.st.update = match r {
                        Ok(rel) if update::is_newer(&rel.version, update::CURRENT) => {
                            sivix_core::log::line(&format!("update: {} is available (this is {})", rel.tag, update::CURRENT));
                            UpdateState::Available(rel)
                        }
                        Ok(_) => UpdateState::UpToDate,
                        Err(CheckError::NoRelease) => UpdateState::NoRelease,
                        Err(e) => {
                            sivix_core::log::line(&format!("update: check failed: {}", e.text()));
                            UpdateState::Failed(e.text())
                        }
                    };
                }
                Event::Staged(r) => {
                    let UpdateState::Downloading(rel) = self.st.update.clone() else {
                        continue;
                    };
                    match r {
                        Ok(new_exe) => {
                            let installed = std::fs::read_to_string(sivix_core::shell_exe_file())
                                .ok()
                                .map(|s| std::path::PathBuf::from(s.trim()))
                                .filter(|p| p.exists());
                            match installed {
                                Some(installed) if updater::launch_apply(&new_exe, &installed) => {
                                    self.st.update = UpdateState::Installing(rel);
                                    unsafe {
                                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                                            Some(self.st.hwnd),
                                            windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                                            windows::Win32::Foundation::WPARAM(0),
                                            windows::Win32::Foundation::LPARAM(0),
                                        );
                                    }
                                }
                                Some(_) => self.st.update = UpdateState::Failed("the new version couldn't be started".into()),
                                None => {
                                    self.st.update = UpdateState::Failed(
                                        "Sivix OS isn't running from its usual place. Start SivixOS.exe once and try again".into(),
                                    )
                                }
                            }
                        }
                        Err(e) => self.st.update = UpdateState::Failed(e),
                    }
                }
            }
        }
        self.st.dirty.header = true;
        self.st.dirty.content = true;
        self.flush();
    }
}
