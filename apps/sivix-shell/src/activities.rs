//! GNOME's Activities overview with its App Grid.
//!
//! Windows view: every open window as a card with a snapshot of its contents (taken a
//! moment after the overview opens; the app icon stands in until it arrives, and
//! minimised windows keep the icon). Click a card to switch to it, the × to close it.
//! App Grid: every installed app. Typing anywhere searches the apps; Enter starts the
//! first match. Esc clears the search, then closes the overview.
//!
//! Everything is drawn into one layer that is repainted when something changes; the
//! open/close animation only moves that layer's opacity and scale.

use std::collections::{HashMap, HashSet};

use sivix_compositor::{Align, Gpu, Layer, Painter, Weight};
use sivix_core::overview;
use sivix_platform::monitors::MonitorInfo;
use sivix_platform::sys;
use sivix_theme::motion::{durations, Animated};
use sivix_theme::{Color, Palette};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

use crate::apps::IconPixels;
use crate::grab::Thumb;
use crate::ui::{child, Rect};
use crate::win::{Kind, Surface};

const SEARCH_W: f32 = 560.0;
const SEARCH_H: f32 = 46.0;
/// Room around the search pill in its own layer, for the focus ring and ripple.
const SEARCH_PAD: f32 = 34.0;
/// Blink period of the caret, seconds per half cycle.
const BLINK: f32 = 0.53;
const SIDE: f32 = 64.0;
const TOP: f32 = 104.0;
/// Room under the content for the apps button, on a screen without a dock.
const BOTTOM: f32 = 150.0;
/// From the content down to the apps button, and from the button down to the dock.
const BTN_ABOVE: f32 = 40.0;
const BTN_BELOW: f32 = 16.0;
const CAPTION_H: f32 = 34.0;
const TILE_W: f32 = 148.0;
const TILE_H: f32 = 132.0;
const ICON: f32 = 64.0;
const BTN: f32 = 56.0;
/// Most window snapshots taken per opening (each is a full-window capture).
pub const MAX_THUMBS: usize = 24;

#[derive(Clone)]
pub struct WinCard {
    pub hwnd: isize,
    pub title: String,
    pub app: String,
    /// App id, for the icon (see `apps::Catalog::identify`).
    pub id: String,
    pub minimized: bool,
}

#[derive(Clone)]
pub struct AppTile {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Windows,
    Apps,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Window(usize),
    Close(usize),
    App(usize),
    Toggle,
}

/// What the shell should do after an input event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    None,
    Close,
    Activate(isize),
    CloseWindow(isize),
    Launch(String),
    /// An app was right-clicked: its id and name.
    AppMenu(String, String),
}

struct Pix {
    w: u32,
    h: u32,
    bgra: Vec<u8>,
}

struct Bmp {
    bmp: ID2D1Bitmap1,
    w: u32,
    h: u32,
}

pub struct Activities {
    pub surf: Surface,
    root: Layer,
    scrim: Layer,
    content: Layer,
    /// The search pill lives in its own layer so its intro animation and blinking caret
    /// don't repaint every window thumbnail.
    search: Layer,
    s: State,
}

struct State {
    scale: f32,
    /// Logical size of the surface.
    lw: f32,
    lh: f32,
    /// Room kept free under the content: the apps button and the dock.
    bottom: f32,
    open: bool,
    t: Animated,
    scroll: Animated,
    scroll_target: f32,
    mode: Mode,
    query: String,
    /// 0 -> 1 when the overview opens: the search pill slides in, widens and lights up.
    intro: Animated,
    blink: f32,
    blink_on: bool,
    search_dirty: bool,
    down_in_search: bool,
    high_surrogate: Option<u16>,
    windows: Vec<WinCard>,
    apps: Vec<AppTile>,
    apps_loaded: bool,
    /// Indices into `windows` / `apps` that are shown, with their rectangles.
    hot: Vec<(Rect, Hit)>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    dirty: bool,
    asked_icons: HashSet<String>,
    pend_icons: HashMap<String, Pix>,
    pend_thumbs: HashMap<isize, Pix>,
    icons: HashMap<String, Bmp>,
    thumbs: HashMap<isize, Bmp>,
    pub prev_foreground: isize,
    pub restore_focus: bool,
    accent: Color,
    dark: bool,
}

impl Activities {
    pub fn new(gpu: &Gpu, pal: &Palette) -> windows::core::Result<Self> {
        let surf = Surface::create(gpu, "Sivix Activities", Kind::Activating, [0, 0, 1, 1], 1.0)?;
        let root = child(gpu, &surf.target.root);
        root.set_group_opacity(true);
        let scrim = child(gpu, &root);
        let content = child(gpu, &root);
        let search = child(gpu, &root);
        Ok(Self {
            surf,
            root,
            scrim,
            content,
            search,
            s: State {
                scale: 1.0,
                lw: 1.0,
                lh: 1.0,
                bottom: BOTTOM,
                open: false,
                t: Animated::ease(0.0, durations::OVERVIEW),
                scroll: Animated::ease(0.0, 140.0),
                scroll_target: 0.0,
                mode: Mode::Windows,
                query: String::new(),
                intro: Animated::ease(0.0, 620.0),
                blink: 0.0,
                blink_on: true,
                search_dirty: true,
                down_in_search: false,
                high_surrogate: None,
                windows: Vec::new(),
                apps: Vec::new(),
                apps_loaded: false,
                hot: Vec::new(),
                hover: None,
                pressed: None,
                dirty: false,
                asked_icons: HashSet::new(),
                pend_icons: HashMap::new(),
                pend_thumbs: HashMap::new(),
                icons: HashMap::new(),
                thumbs: HashMap::new(),
                prev_foreground: 0,
                restore_focus: true,
                accent: pal.accent,
                dark: pal.dark,
            },
        })
    }

    pub fn is_open(&self) -> bool {
        self.s.open
    }

    pub fn icon_px(&self) -> u32 {
        (ICON * self.s.scale).ceil() as u32
    }

    /// Shows the overview on `mon`, below the top bar. Returns false if it can't.
    pub fn open(
        &mut self,
        gpu: &Gpu,
        pal: &Palette,
        mon: &MonitorInfo,
        bar_bottom: i32,
        dock_height: f32,
        windows: Vec<WinCard>,
        apps: Vec<AppTile>,
        apps_loaded: bool,
        prev_foreground: isize,
    ) {
        let s = &mut self.s;
        s.scale = mon.scale;
        let r = [mon.rect[0], bar_bottom, mon.rect[2], mon.rect[3]];
        self.surf.scale = mon.scale;
        self.surf.place(r);
        let (pw, ph) = (r[2] - r[0], r[3] - r[1]);
        s.lw = pw as f32 / mon.scale;
        s.lh = ph as f32 / mon.scale;
        s.bottom = (dock_height + BTN_BELOW + BTN + BTN_ABOVE).max(BOTTOM);
        s.accent = pal.accent;
        s.dark = pal.dark;
        s.query.clear();
        s.intro.snap(0.0);
        s.intro.set_target(1.0);
        s.blink = 0.0;
        s.blink_on = true;
        s.search_dirty = true;
        s.down_in_search = false;
        s.high_surrogate = None;
        s.mode = Mode::Windows;
        s.windows = windows;
        s.apps = apps;
        s.apps_loaded = apps_loaded;
        s.scroll.snap(0.0);
        s.scroll_target = 0.0;
        s.hover = None;
        s.pressed = None;
        s.thumbs.clear();
        s.pend_thumbs.clear();
        s.prev_foreground = prev_foreground;
        s.restore_focus = true;
        s.layout();
        let scrim = if pal.dark {
            Color::rgba8(8, 8, 12, 214)
        } else {
            Color::rgba8(20, 20, 26, 205)
        };
        let _ = self.scrim.draw(gpu, pw as u32, ph as u32, mon.scale, |p| {
            p.fill_rect(0.0, 0.0, pw as f32 / mon.scale, ph as f32 / mon.scale, scrim)
        });
        self.s.dirty = true;
        self.repaint(gpu);
        self.repaint_search(gpu);
        if !self.s.open {
            self.s.t.snap(0.0);
            self.apply(0.0);
        }
        self.s.open = true;
        self.s.t.set_target(1.0);
        self.surf.show(true);
        sys::activate(sys::raw(self.surf.hwnd));
    }

    /// Starts closing. `restore_focus` false when something else is about to be focused.
    pub fn close(&mut self, restore_focus: bool) -> bool {
        if !self.s.open {
            return false;
        }
        self.s.open = false;
        self.s.restore_focus = restore_focus;
        self.s.t.set_target(0.0)
    }

    /// Windows to snapshot: (hwnd, max width px, max height px).
    pub fn thumb_wants(&self) -> Vec<(isize, u32, u32)> {
        let sc = self.s.scale;
        let mut out = Vec::new();
        for (r, h) in &self.s.hot {
            if let Hit::Window(i) = h {
                let w = &self.s.windows[*i];
                if !w.minimized && out.len() < MAX_THUMBS {
                    out.push((w.hwnd, (r.w * sc).ceil() as u32, (r.h * sc).ceil() as u32));
                }
            }
        }
        out
    }

    /// App ids whose icons haven't been asked for yet (marks them asked).
    pub fn icons_to_request(&mut self) -> Vec<String> {
        let mut want: Vec<String> = Vec::new();
        for w in &self.s.windows {
            want.push(w.id.clone());
        }
        for a in &self.s.apps {
            want.push(a.id.clone());
        }
        want.retain(|id| self.s.asked_icons.insert(id.clone()));
        want
    }

    pub fn set_icon(&mut self, px: &IconPixels) {
        if self.s.asked_icons.contains(&px.id) {
            self.s.pend_icons.insert(
                px.id.clone(),
                Pix { w: px.w, h: px.h, bgra: px.bgra.clone() },
            );
            self.s.dirty = true;
        }
    }

    pub fn set_thumb(&mut self, t: Thumb) {
        if self.s.windows.iter().any(|w| w.hwnd == t.hwnd) {
            self.s.pend_thumbs.insert(t.hwnd, Pix { w: t.w, h: t.h, bgra: t.bgra });
            self.s.dirty = true;
        }
    }

    /// The app list arrived (or changed) while the overview is open.
    pub fn set_apps(&mut self, gpu: &Gpu, apps: Vec<AppTile>) {
        self.s.apps = apps;
        self.s.apps_loaded = true;
        self.s.layout();
        self.s.dirty = true;
        self.repaint(gpu);
    }

    /// Takes a window card away (its window was asked to close).
    pub fn remove_window(&mut self, hwnd: isize) {
        self.s.windows.retain(|w| w.hwnd != hwnd);
        self.s.thumbs.remove(&hwnd);
        self.s.layout();
        self.s.dirty = true;
    }

    fn apply(&mut self, t: f32) {
        let sc = self.s.scale;
        self.root.set_opacity(t);
        let k = 0.97 + 0.03 * t;
        self.root
            .set_scale(k, k, self.s.lw * sc / 2.0, self.s.lh * sc / 2.0);
    }

    fn repaint_search(&mut self, gpu: &Gpu) {
        if !self.s.search_dirty {
            return;
        }
        self.s.search_dirty = false;
        let sc = self.s.scale;
        let sr = self.s.search_rect();
        let (pw, ph) = (
            ((sr.w + SEARCH_PAD * 2.0) * sc).ceil() as u32,
            ((sr.h + SEARCH_PAD * 2.0) * sc).ceil() as u32,
        );
        self.search
            .set_offset((sr.x - SEARCH_PAD) * sc, (sr.y - SEARCH_PAD) * sc);
        let st = &self.s;
        let _ = self.search.draw(gpu, pw, ph, sc, |p| paint_search(p, st));
    }

    fn repaint(&mut self, gpu: &Gpu) {
        if !self.s.dirty {
            return;
        }
        self.s.dirty = false;
        let (pw, ph) = ((self.s.lw * self.s.scale).ceil() as u32, (self.s.lh * self.s.scale).ceil() as u32);
        let sc = self.s.scale;
        let st = &mut self.s;
        let _ = self.content.draw(gpu, pw, ph, sc, |p| paint(p, st));
    }

    /// Repaints if needed (called after icons or snapshots arrive).
    pub fn flush(&mut self, gpu: &Gpu) {
        self.repaint(gpu);
    }

    /// Returns true while something is moving. Hides the window once closed.
    pub fn step(&mut self, gpu: &Gpu, dt: f32) -> bool {
        let mut moving = self.s.t.step(dt);
        let v = self.s.t.value().clamp(0.0, 1.0);
        self.apply(v);
        if self.s.scroll.step(dt) {
            moving = true;
            self.s.layout();
            self.s.dirty = true;
        }
        if self.s.intro.step(dt) {
            moving = true;
            self.s.search_dirty = true;
        }
        if self.s.open {
            // The caret blinks for as long as the overview is up.
            self.s.blink += dt.min(0.1);
            let on = ((self.s.blink / BLINK) as u32).is_multiple_of(2);
            if on != self.s.blink_on {
                self.s.blink_on = on;
                self.s.search_dirty = true;
            }
            moving = true;
        }
        self.repaint(gpu);
        self.repaint_search(gpu);
        if !moving && !self.s.open && self.surf.visible() {
            let ours = sys::foreground() == sys::raw(self.surf.hwnd);
            self.surf.hide();
            let prev = self.s.prev_foreground;
            if ours && self.s.restore_focus && prev != 0 && sys::is_window(prev) {
                sys::activate(prev);
            }
            self.s.prev_foreground = 0;
            // Free the snapshots; they are retaken next time.
            self.s.thumbs.clear();
            self.s.pend_thumbs.clear();
            self.s.windows.clear();
        }
        moving
    }

    // --- Input ---------------------------------------------------------------------

    pub fn on_move(&mut self, gpu: &Gpu, x: i32, y: i32) -> bool {
        let h = self.s.hit_at(x as f32 / self.s.scale, y as f32 / self.s.scale);
        if h != self.s.hover {
            self.s.hover = h;
            self.s.dirty = true;
            self.repaint(gpu);
        }
        false
    }

    pub fn on_leave(&mut self, gpu: &Gpu) {
        if self.s.hover.take().is_some() {
            self.s.dirty = true;
            self.repaint(gpu);
        }
    }

    pub fn on_down(&mut self, x: i32, y: i32) {
        let (lx, ly) = (x as f32 / self.s.scale, y as f32 / self.s.scale);
        self.s.pressed = self.s.hit_at(lx, ly);
        self.s.down_in_search = self.s.in_search(lx, ly);
    }

    pub fn on_up(&mut self, gpu: &Gpu, x: i32, y: i32) -> Act {
        let sc = self.s.scale;
        let hit = self.s.hit_at(x as f32 / sc, y as f32 / sc);
        let down = self.s.pressed.take();
        // A click on the search box is just "I'm typing here": keep the overview open.
        let in_search_down = std::mem::take(&mut self.s.down_in_search);
        if in_search_down && self.s.in_search(x as f32 / sc, y as f32 / sc) {
            self.s.blink = 0.0;
            self.s.blink_on = true;
            self.s.search_dirty = true;
            return Act::None;
        }
        let act = match (down, hit) {
            (Some(a), Some(b)) if a == b => self.s.activate(a),
            // Clicking the empty backdrop leaves the overview.
            (None, None) => Act::Close,
            _ => Act::None,
        };
        if self.s.dirty {
            self.repaint(gpu);
        }
        act
    }

    /// Only apps have a menu.
    pub fn on_right_up(&self, x: i32, y: i32) -> Act {
        let sc = self.s.scale;
        match self.s.hit_at(x as f32 / sc, y as f32 / sc) {
            Some(Hit::App(i)) => Act::AppMenu(self.s.apps[i].id.clone(), self.s.apps[i].name.clone()),
            _ => Act::None,
        }
    }

    pub fn on_wheel(&mut self, notches: f32) {
        let max = self.s.max_scroll();
        self.s.scroll_target = (self.s.scroll_target - notches * 90.0).clamp(0.0, max);
        self.s.scroll.set_target(self.s.scroll_target);
    }

    pub fn on_char(&mut self, gpu: &Gpu, unit: u16) {
        if unit < 0x20 || unit == 0x7f {
            return;
        }
        let ch = if (0xD800..0xDC00).contains(&unit) {
            self.s.high_surrogate = Some(unit);
            return;
        } else if (0xDC00..0xE000).contains(&unit) {
            match self.s.high_surrogate.take() {
                Some(hi) => char::decode_utf16([hi, unit]).next().and_then(|r| r.ok()),
                None => None,
            }
        } else {
            char::from_u32(unit as u32)
        };
        if let Some(c) = ch {
            self.s.query.push(c);
            self.s.query_changed();
            self.s.dirty = true;
            self.repaint(gpu);
        }
    }

    pub fn on_key(&mut self, gpu: &Gpu, vk: u16) -> Act {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            VK_BACK, VK_DOWN, VK_ESCAPE, VK_NEXT, VK_PRIOR, VK_RETURN, VK_TAB, VK_UP,
        };
        match vk {
            v if v == VK_ESCAPE.0 => {
                if self.s.query.is_empty() {
                    return Act::Close;
                }
                self.s.query.clear();
                self.s.query_changed();
            }
            v if v == VK_BACK.0 => {
                if self.s.query.pop().is_some() {
                    self.s.query_changed();
                }
            }
            v if v == VK_RETURN.0 => {
                if !self.s.query.trim().is_empty() {
                    if let Some(&i) = self.s.matching_apps().first() {
                        return Act::Launch(self.s.apps[i].id.clone());
                    }
                }
                if self.s.query.is_empty() && self.s.windows.len() == 1 {
                    return Act::Activate(self.s.windows[0].hwnd);
                }
            }
            v if v == VK_TAB.0 => {
                self.s.mode = if self.s.mode == Mode::Windows { Mode::Apps } else { Mode::Windows };
                self.s.scroll_target = 0.0;
                self.s.scroll.snap(0.0);
                self.s.layout();
            }
            v if v == VK_DOWN.0 => self.on_wheel(-1.0),
            v if v == VK_UP.0 => self.on_wheel(1.0),
            v if v == VK_NEXT.0 => self.on_wheel(-6.0),
            v if v == VK_PRIOR.0 => self.on_wheel(6.0),
            _ => return Act::None,
        }
        self.s.dirty = true;
        self.repaint(gpu);
        Act::None
    }
}

impl State {
    fn shown_mode(&self) -> Mode {
        if self.query.trim().is_empty() {
            self.mode
        } else {
            Mode::Apps
        }
    }

    fn query_changed(&mut self) {
        self.blink = 0.0;
        self.blink_on = true;
        self.search_dirty = true;
        self.scroll_target = 0.0;
        self.scroll.snap(0.0);
        self.layout();
    }

    fn area(&self) -> Rect {
        Rect::new(SIDE, TOP, (self.lw - SIDE * 2.0).max(100.0), (self.lh - TOP - self.bottom).max(100.0))
    }

    fn toggle_rect(&self) -> Rect {
        Rect::new((self.lw - BTN) / 2.0, self.lh - self.bottom + BTN_ABOVE, BTN, BTN)
    }

    /// The search pill, with a little slack so a click on its edge counts.
    fn in_search(&self, x: f32, y: f32) -> bool {
        let r = self.search_rect();
        Rect::new(r.x - 6.0, r.y - 6.0, r.w + 12.0, r.h + 12.0).contains(x, y)
    }

    fn search_rect(&self) -> Rect {
        let w = SEARCH_W.min(self.lw - 80.0);
        Rect::new((self.lw - w) / 2.0, 28.0, w, SEARCH_H)
    }

    /// Indices of the apps that match the search, best first.
    fn matching_apps(&self) -> Vec<usize> {
        let names: Vec<&str> = self.apps.iter().map(|a| a.name.as_str()).collect();
        overview::filter_apps(&names, &self.query)
    }

    fn grid_cols(&self) -> usize {
        overview::app_columns(self.area().w, TILE_W, 8)
    }

    fn max_scroll(&self) -> f32 {
        if self.shown_mode() != Mode::Apps {
            return 0.0;
        }
        let rows = self.matching_apps().len().div_ceil(self.grid_cols());
        (rows as f32 * TILE_H - self.area().h).max(0.0)
    }

    /// Rebuilds the clickable rectangles.
    fn layout(&mut self) {
        self.hot.clear();
        let area = self.area();
        match self.shown_mode() {
            Mode::Windows => {
                let cells = overview::window_cells(
                    self.windows.len(),
                    [area.x, area.y, area.w, area.h],
                    1.45,
                    28.0,
                    [520.0, 400.0],
                );
                for (i, c) in cells.iter().enumerate() {
                    let thumb = Rect::new(c.x, c.y, c.w, (c.h - CAPTION_H).max(40.0));
                    self.hot.push((thumb, Hit::Window(i)));
                    // The × sits on the card's corner; later entries win in `hit_at`.
                    let (card, _) = self.card_size(i, thumb);
                    let right = thumb.x + (thumb.w + card.0) / 2.0;
                    let top = thumb.y + (thumb.h - card.1) / 2.0;
                    self.hot.push((Rect::new(right - 30.0, top + 4.0, 24.0, 24.0), Hit::Close(i)));
                }
            }
            Mode::Apps => {
                let idx = self.matching_apps();
                let cols = self.grid_cols();
                let left = area.x + (area.w - cols as f32 * TILE_W) / 2.0;
                let dy = -self.scroll.value();
                for (n, &i) in idx.iter().enumerate() {
                    let (r, c) = (n / cols, n % cols);
                    let tile = Rect::new(left + c as f32 * TILE_W, area.y + r as f32 * TILE_H + dy, TILE_W, TILE_H);
                    if tile.y + tile.h < area.y || tile.y > area.y + area.h {
                        continue;
                    }
                    self.hot.push((tile, Hit::App(i)));
                }
            }
        }
        let t = self.toggle_rect();
        self.hot.push((t, Hit::Toggle));
    }

    /// The thumbnail's real size inside its box: ((w, h), (box w, box h)).
    fn card_size(&self, i: usize, bx: Rect) -> ((f32, f32), (f32, f32)) {
        let aspect = self
            .thumbs
            .get(&self.windows[i].hwnd)
            .map(|b| b.w as f32 / b.h.max(1) as f32)
            .unwrap_or(1.6);
        let (mut w, mut h) = (bx.w, bx.w / aspect);
        if h > bx.h {
            h = bx.h;
            w = h * aspect;
        }
        ((w, h), (bx.w, bx.h))
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        // Only things inside the content area count (tiles are clipped to it).
        let area = self.area();
        self.hot
            .iter()
            .rev()
            .find(|(r, h)| {
                r.contains(x, y)
                    && match h {
                        Hit::App(_) => area.contains(x, y),
                        // The × exists only while its card is hovered.
                        Hit::Close(i) => {
                            matches!(self.hover, Some(Hit::Window(j) | Hit::Close(j)) if j == *i)
                        }
                        _ => true,
                    }
            })
            .map(|(_, h)| *h)
    }

    fn activate(&mut self, h: Hit) -> Act {
        match h {
            Hit::Window(i) => Act::Activate(self.windows[i].hwnd),
            Hit::Close(i) => Act::CloseWindow(self.windows[i].hwnd),
            Hit::App(i) => Act::Launch(self.apps[i].id.clone()),
            Hit::Toggle => {
                self.mode = if self.mode == Mode::Windows { Mode::Apps } else { Mode::Windows };
                self.query.clear();
                self.search_dirty = true;
                self.scroll_target = 0.0;
                self.scroll.snap(0.0);
                self.layout();
                self.dirty = true;
                Act::None
            }
        }
    }
}

// ----------------------------------------------------------------------------------
// Painting
// ----------------------------------------------------------------------------------

fn upload_pending(p: &Painter, st: &mut State) -> bool {
    let new_thumbs = !st.pend_thumbs.is_empty();
    for (id, px) in std::mem::take(&mut st.pend_icons) {
        if let Some(bmp) = p.create_bitmap(px.w, px.h, &px.bgra) {
            st.icons.insert(id, Bmp { bmp, w: px.w, h: px.h });
        }
    }
    for (hwnd, px) in std::mem::take(&mut st.pend_thumbs) {
        if let Some(bmp) = p.create_bitmap(px.w, px.h, &px.bgra) {
            st.thumbs.insert(hwnd, Bmp { bmp, w: px.w, h: px.h });
        }
    }
    new_thumbs
}

/// `s` cut with an ellipsis so it fits in `max_w`.
fn ellipsize(p: &Painter, s: &str, size: f32, weight: Weight, max_w: f32) -> String {
    if p.measure(s, size, weight).0 <= max_w {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let t: String = chars[..mid].iter().collect::<String>() + "…";
        if p.measure(&t, size, weight).0 <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

fn draw_icon(p: &Painter, st: &State, id: &str, x: f32, y: f32, size: f32) {
    if let Some(b) = st.icons.get(id) {
        p.image(&b.bmp, x, y, size, size, 1.0);
    } else {
        // Not loaded yet: a soft placeholder rather than a gap.
        p.fill_rrect(x + size * 0.12, y + size * 0.12, size * 0.76, size * 0.76, size * 0.18, Color::WHITE.with_alpha(0.12));
    }
}

/// The search pill, drawn in its own layer. `e` (the intro, 0..1) takes it from a small
/// dim pill above its place to the full-width, lit, ready-to-type box, with one ripple.
fn paint_search(p: &mut Painter, st: &State) {
    let e = st.intro.value().clamp(0.0, 1.0);
    let sr = st.search_rect();
    let white = Color::WHITE;
    let h = sr.h;
    let w = sr.w * (0.5 + 0.5 * e);
    let x = SEARCH_PAD + (sr.w - w) / 2.0;
    let y = SEARCH_PAD - (1.0 - e) * 14.0;
    let r = h / 2.0;
    let fill = if st.query.is_empty() { 0.10 + 0.05 * e } else { 0.18 };
    p.fill_rrect(x, y, w, h, r, white.with_alpha(fill));
    // The ring says "this is where typing goes".
    p.stroke_rrect(x, y, w, h, r, st.accent.with_alpha(0.9 * e), 2.0);
    let rp = ((e - 0.3) / 0.7).clamp(0.0, 1.0);
    if rp > 0.0 && rp < 1.0 {
        let d = 4.0 + 26.0 * rp;
        p.stroke_rrect(x - d, y - d, w + d * 2.0, h + d * 2.0, r + d, st.accent.with_alpha(0.5 * (1.0 - rp)), 2.0);
    }
    let dim = white.with_alpha(0.62 * e);
    p.icon("system-search", x + 18.0, y + (h - 18.0) / 2.0, 18.0, dim);
    let tx = x + 48.0;
    let tw = (w - 70.0).max(10.0);
    if st.query.is_empty() {
        let slide = (1.0 - e) * 12.0;
        if st.blink_on {
            p.fill_rect(tx, y + 12.0, 2.0, h - 24.0, white.with_alpha(0.9 * e));
        }
        let hint = ((e - 0.3) / 0.7).clamp(0.0, 1.0);
        p.text("Type to search apps", tx + 8.0 + slide, y, tw, h, 15.0, Weight::Regular, Align::Leading, white.with_alpha(0.62 * hint));
    } else {
        let q = ellipsize(p, &st.query, 15.0, Weight::Regular, tw - 6.0);
        p.text(&q, tx, y, tw, h, 15.0, Weight::Regular, Align::Leading, white);
        let (qw, _) = p.measure(&q, 15.0, Weight::Regular);
        if st.blink_on {
            p.fill_rect(tx + qw + 2.0, y + 12.0, 2.0, h - 24.0, st.accent);
        }
    }
}

fn paint(p: &mut Painter, st: &mut State) {
    // A snapshot changes its card's shape, and with it where the × is.
    if upload_pending(p, st) {
        st.layout();
    }
    let white = Color::WHITE;

    let area = st.area();
    match st.shown_mode() {
        Mode::Windows => paint_windows(p, st, area),
        Mode::Apps => paint_apps(p, st, area),
    }

    // Show-apps button.
    let t = st.toggle_rect();
    let hovered = st.hover == Some(Hit::Toggle);
    let apps_on = st.shown_mode() == Mode::Apps;
    let bg = if apps_on {
        st.accent
    } else {
        white.with_alpha(if hovered { 0.24 } else { 0.14 })
    };
    p.fill_circle(t.x + t.w / 2.0, t.y + t.h / 2.0, t.w / 2.0, bg);
    p.icon("view-app-grid", t.x + (t.w - 28.0) / 2.0, t.y + (t.h - 28.0) / 2.0, 28.0, white);
}

fn paint_windows(p: &mut Painter, st: &State, area: Rect) {
    let white = Color::WHITE;
    if st.windows.is_empty() {
        p.text(
            "No open windows",
            area.x,
            area.y,
            area.w,
            area.h,
            20.0,
            Weight::Medium,
            Align::Center,
            white.with_alpha(0.6),
        );
        return;
    }
    for (r, h) in &st.hot {
        let Hit::Window(i) = *h else { continue };
        let w = &st.windows[i];
        let ((cw, ch), _) = st.card_size(i, *r);
        let (x, y) = (r.x + (r.w - cw) / 2.0, r.y + (r.h - ch) / 2.0);
        let hovered = matches!(st.hover, Some(Hit::Window(j) | Hit::Close(j)) if j == i);
        p.soft_shadow(x, y, cw, ch, 10.0, Color::BLACK.with_alpha(0.45), 18.0);
        match st.thumbs.get(&w.hwnd) {
            Some(b) => {
                p.image_rounded(&b.bmp, b.w, b.h, x, y, cw, ch, 10.0);
                p.stroke_rrect(x, y, cw, ch, 10.0, white.with_alpha(0.14), 1.0);
            }
            None => {
                p.fill_rrect(x, y, cw, ch, 10.0, Color::hex(0x2a2a30));
                p.stroke_rrect(x, y, cw, ch, 10.0, white.with_alpha(0.12), 1.0);
                let isz = (cw.min(ch) * 0.4).min(72.0);
                draw_icon(p, st, &w.id, x + (cw - isz) / 2.0, y + (ch - isz) / 2.0 - 6.0, isz);
                if w.minimized {
                    p.text("Minimised", x, y + ch - 30.0, cw, 20.0, 12.0, Weight::Regular, Align::Center, white.with_alpha(0.55));
                }
            }
        }
        if hovered {
            p.stroke_rrect(x - 3.0, y - 3.0, cw + 6.0, ch + 6.0, 13.0, st.accent, 3.0);
            let on_close = st.hover == Some(Hit::Close(i));
            let (bx, by) = (x + cw - 18.0, y + 4.0 + 12.0);
            p.fill_circle(bx, by, 12.0, if on_close { Color::hex(0xe01b24) } else { Color::BLACK.with_alpha(0.65) });
            p.icon("window-close", bx - 6.0, by - 6.0, 12.0, white);
        }
        // Caption: icon and title, centred under the card.
        let cap_y = r.y + r.h + 6.0;
        let max_w = (r.w - 12.0).max(40.0);
        let title = if w.title.is_empty() { &w.app } else { &w.title };
        let t = ellipsize(p, title, 13.0, Weight::Medium, max_w - 28.0);
        let (tw, _) = p.measure(&t, 13.0, Weight::Medium);
        let total = 20.0 + 8.0 + tw;
        let left = r.x + (r.w - total) / 2.0;
        draw_icon(p, st, &w.id, left, cap_y + 2.0, 20.0);
        p.text(&t, left + 28.0, cap_y, tw + 4.0, 24.0, 13.0, Weight::Medium, Align::Leading, white);
    }
}

fn paint_apps(p: &mut Painter, st: &State, area: Rect) {
    let white = Color::WHITE;
    if !st.apps_loaded {
        p.text("Loading apps…", area.x, area.y, area.w, area.h, 18.0, Weight::Medium, Align::Center, white.with_alpha(0.6));
        return;
    }
    let first = st.hot.iter().find_map(|(_, h)| match h {
        Hit::App(i) => Some(*i),
        _ => None,
    });
    if first.is_none() {
        let msg = if st.query.trim().is_empty() {
            "No apps found".to_string()
        } else {
            format!("No apps match “{}”", st.query.trim())
        };
        p.text(&msg, area.x, area.y, area.w, area.h, 18.0, Weight::Medium, Align::Center, white.with_alpha(0.6));
        return;
    }
    p.push_clip(area.x - 8.0, area.y, area.w + 16.0, area.h);
    for (r, h) in &st.hot {
        let Hit::App(i) = *h else { continue };
        let hovered = st.hover == Some(Hit::App(i));
        // While searching, the first result is the one Enter starts.
        let selected = !st.query.trim().is_empty() && first == Some(i);
        if hovered || selected {
            let a = if hovered { 0.16 } else { 0.10 };
            p.fill_rrect(r.x + 6.0, r.y + 4.0, r.w - 12.0, r.h - 8.0, 16.0, white.with_alpha(a));
            if selected {
                p.stroke_rrect(r.x + 6.0, r.y + 4.0, r.w - 12.0, r.h - 8.0, 16.0, st.accent, 2.0);
            }
        }
        let a = &st.apps[i];
        draw_icon(p, st, &a.id, r.x + (r.w - ICON) / 2.0, r.y + 14.0, ICON);
        let name = ellipsize(p, &a.name, 13.0, Weight::Medium, r.w - 24.0);
        p.text(&name, r.x + 12.0, r.y + 14.0 + ICON + 8.0, r.w - 24.0, 24.0, 13.0, Weight::Medium, Align::Center, white);
    }
    p.pop_clip();
}
