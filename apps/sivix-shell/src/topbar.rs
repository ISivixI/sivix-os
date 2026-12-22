//! GNOME's top bar, one per monitor: workspace pill (left), clock (centre), system
//! status (right). Each part is its own layer, so a new minute redraws only the clock
//! and hovering only animates a highlight's opacity.

use sivix_compositor::{Align, Gpu, Layer, Weight};
use sivix_platform::monitors::MonitorInfo;
use sivix_platform::system::Network;
use sivix_theme::metrics as m;
use sivix_theme::Palette;

use crate::services::SystemState;
use crate::ui::{child, Fade, Rect};
use crate::win::{Kind, Surface};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Activities,
    Clock,
    Status,
    /// "Linux": opens the Linux desktop (only when it's installed).
    Linux,
}

const ALL: [Part; 4] = [Part::Activities, Part::Clock, Part::Status, Part::Linux];

struct Piece {
    rect: Rect,
    hl: Fade,
    content: Layer,
}

pub struct TopBar {
    pub surf: Surface,
    pub monitor: MonitorInfo,
    bg: Layer,
    pieces: [Piece; 4],
    hover: Option<Part>,
    pressed: Option<Part>,
    /// The part whose popover is open on this bar (drawn highlighted).
    active: Option<Part>,
    pub fullscreen_hidden: bool,
    /// Brings the bar back over a maximized app while the pointer is at the top edge.
    pub reveal: sivix_core::cover::EdgeReveal,
    pub revealed: bool,
    clock_text: String,
}

fn idx(p: Part) -> usize {
    match p {
        Part::Activities => 0,
        Part::Clock => 1,
        Part::Status => 2,
        Part::Linux => 3,
    }
}

pub fn height_px(scale: f32) -> i32 {
    (m::PANEL_HEIGHT * scale).round() as i32
}

/// Icon names for the status area, left to right.
pub fn status_icons(s: &SystemState) -> Vec<&'static str> {
    let mut v = Vec::new();
    v.push(match (&s.network, &s.wifi) {
        (Network::Wired(_), _) => "network-wired",
        (Network::WiFi(_), Some(l)) => match l.signal {
            80.. => "network-wireless-signal-excellent",
            55..=79 => "network-wireless-signal-good",
            30..=54 => "network-wireless-signal-ok",
            5..=29 => "network-wireless-signal-weak",
            _ => "network-wireless-signal-none",
        },
        (Network::WiFi(_), None) => "network-wireless-signal-good",
        (Network::Disconnected, _) if s.airplane => "airplane-mode",
        (Network::Disconnected, _) if s.wifi_radio == Some(true) => "network-wireless-offline",
        (Network::Disconnected, _) => "network-offline",
    });
    if s.bt_radio == Some(true) {
        v.push("bluetooth");
    }
    v.push(volume_icon(s));
    if let Some((pct, charging)) = s.battery {
        v.push(battery_icon(pct, charging));
    }
    v.push("system-shutdown");
    v
}

pub fn volume_icon(s: &SystemState) -> &'static str {
    match s.volume {
        None => "audio-volume-muted",
        Some(_) if s.muted => "audio-volume-muted",
        Some(v) if v <= 0.001 => "audio-volume-muted",
        Some(v) if v < 0.34 => "audio-volume-low",
        Some(v) if v < 0.67 => "audio-volume-medium",
        Some(_) => "audio-volume-high",
    }
}

pub fn battery_icon(pct: u8, charging: bool) -> &'static str {
    if charging {
        return if pct >= 99 {
            "battery-level-100-charged"
        } else {
            "battery-level-50-charging"
        };
    }
    match pct {
        90.. => "battery-level-100",
        65..=89 => "battery-level-80",
        35..=64 => "battery-level-50",
        15..=34 => "battery-level-20",
        _ => "battery-level-10",
    }
}

impl TopBar {
    pub fn new(gpu: &Gpu, monitor: MonitorInfo) -> windows::core::Result<Self> {
        let s = monitor.scale;
        let r = monitor.rect;
        let rect = [r[0], r[1], r[2], r[1] + height_px(s)];
        let surf = Surface::create(gpu, "Sivix OS Top Bar", Kind::NoActivate, rect, s)?;
        let root = &surf.target.root;
        let bg = child(gpu, root);
        let mk = |gpu: &Gpu| Piece {
            rect: Rect::default(),
            hl: Fade::hover(gpu, root),
            content: child(gpu, root),
        };
        let pieces = [mk(gpu), mk(gpu), mk(gpu), mk(gpu)];
        Ok(Self {
            surf,
            monitor,
            bg,
            pieces,
            hover: None,
            pressed: None,
            active: None,
            fullscreen_hidden: false,
            reveal: Default::default(),
            revealed: false,
            clock_text: String::new(),
        })
    }

    pub fn scale(&self) -> f32 {
        self.monitor.scale
    }

    /// Logical width of the bar.
    pub fn width(&self) -> f32 {
        self.monitor.width() as f32 / self.scale()
    }

    /// Full redraw (theme change, first show).
    pub fn draw_all(&mut self, gpu: &Gpu, pal: &Palette, state: &SystemState, clock: &str) {
        let s = self.scale();
        let (w, h) = (self.surf.w() as u32, self.surf.h() as u32);
        let bg = pal.panel_bg;
        let _ = self.bg.draw(gpu, w, h, s, |p| {
            p.fill_rect(0.0, 0.0, p.width, p.height, bg)
        });
        self.draw_activities(gpu, pal);
        self.draw_linux(gpu, pal);
        self.draw_clock(gpu, pal, clock);
        self.draw_status(gpu, pal, state);
    }

    fn place_piece(&mut self, gpu: &Gpu, pal: &Palette, part: Part, rect: Rect) {
        let s = self.scale();
        let inset = m::PANEL_BUTTON_INSET_Y;
        let hl_rect = Rect::new(rect.x, rect.y + inset, rect.w, rect.h - inset * 2.0);
        let piece = &mut self.pieces[idx(part)];
        piece.rect = rect;
        piece
            .hl
            .draw_rrect(gpu, hl_rect, m::PANEL_BUTTON_RADIUS, pal.panel_active, s);
        piece.content.set_offset(rect.x * s, rect.y * s);
    }

    fn draw_activities(&mut self, gpu: &Gpu, pal: &Palette) {
        let s = self.scale();
        // M1: one workspace = the active (wide) pill. M2 draws one dot per virtual desktop.
        let pill_w = m::WS_PILL_W;
        let w = pill_w + m::PANEL_BUTTON_PAD_X * 2.0;
        let rect = Rect::new(4.0, 0.0, w, m::PANEL_HEIGHT);
        self.place_piece(gpu, pal, Part::Activities, rect);
        let fg = pal.panel_fg;
        let (pw, ph) = rect.px_size(s);
        let _ = self.pieces[0].content.draw(gpu, pw, ph, s, |p| {
            let y = (m::PANEL_HEIGHT - m::WS_DOT) / 2.0;
            p.fill_rrect(
                m::PANEL_BUTTON_PAD_X,
                y,
                pill_w,
                m::WS_DOT,
                m::WS_DOT / 2.0,
                fg,
            );
        });
    }

    /// A "Linux" button right of the workspace pill, when the Linux desktop is installed.
    fn draw_linux(&mut self, gpu: &Gpu, pal: &Palette) {
        if !crate::linux::installed() {
            self.pieces[3].rect = Rect::default();
            self.pieces[3].hl.snap(0.0);
            let _ = self.pieces[3].content.draw(gpu, 1, 1, self.scale(), |_| {});
            return;
        }
        let s = self.scale();
        let label = "Linux";
        let icon = m::PANEL_ICON;
        let (tw, _) = gpu.fonts.measure(label, m::PANEL_FONT_PX, Weight::Bold);
        let w = icon + 6.0 + tw + m::PANEL_BUTTON_PAD_X * 2.0;
        let x = self.pieces[0].rect.right() + 2.0;
        let rect = Rect::new(x, 0.0, w, m::PANEL_HEIGHT);
        self.place_piece(gpu, pal, Part::Linux, rect);
        let fg = pal.panel_fg;
        let (pw, ph) = rect.px_size(s);
        let _ = self.pieces[3].content.draw(gpu, pw, ph, s, |p| {
            let y = (m::PANEL_HEIGHT - icon) / 2.0;
            p.icon("computer", m::PANEL_BUTTON_PAD_X, y, icon, fg);
            p.text(label, m::PANEL_BUTTON_PAD_X + icon + 6.0, 0.0, tw + 2.0, rect.h, m::PANEL_FONT_PX, Weight::Bold, Align::Leading, fg);
        });
    }

    pub fn draw_clock(&mut self, gpu: &Gpu, pal: &Palette, text: &str) {
        self.clock_text = text.to_string();
        let s = self.scale();
        let (tw, _) = gpu.fonts.measure(text, m::PANEL_FONT_PX, Weight::Bold);
        let w = tw + m::PANEL_BUTTON_PAD_X * 2.0;
        let rect = Rect::new(((self.width() - w) / 2.0).round(), 0.0, w, m::PANEL_HEIGHT);
        self.place_piece(gpu, pal, Part::Clock, rect);
        let fg = pal.panel_fg;
        let (pw, ph) = rect.px_size(s);
        let t = text.to_string();
        let _ = self.pieces[1].content.draw(gpu, pw, ph, s, |p| {
            p.text(
                &t,
                0.0,
                0.0,
                rect.w,
                rect.h,
                m::PANEL_FONT_PX,
                Weight::Bold,
                Align::Center,
                fg,
            );
        });
    }

    pub fn draw_status(&mut self, gpu: &Gpu, pal: &Palette, state: &SystemState) {
        let s = self.scale();
        let icons = status_icons(state);
        let n = icons.len() as f32;
        let w = n * m::PANEL_ICON + (n - 1.0) * m::PANEL_ICON_GAP + m::PANEL_BUTTON_PAD_X * 2.0;
        let rect = Rect::new(self.width() - w - 4.0, 0.0, w, m::PANEL_HEIGHT);
        self.place_piece(gpu, pal, Part::Status, rect);
        let fg = pal.panel_fg;
        let (pw, ph) = rect.px_size(s);
        let _ = self.pieces[2].content.draw(gpu, pw, ph, s, |p| {
            let mut x = m::PANEL_BUTTON_PAD_X;
            let y = (m::PANEL_HEIGHT - m::PANEL_ICON) / 2.0;
            for name in &icons {
                p.icon(name, x, y, m::PANEL_ICON, fg);
                x += m::PANEL_ICON + m::PANEL_ICON_GAP;
            }
        });
    }

    pub fn clock_text(&self) -> &str {
        &self.clock_text
    }

    /// Screen x (physical) under the middle of a part, and the bar's bottom edge.
    pub fn anchor(&self, part: Part) -> (i32, i32) {
        let r = self.pieces[idx(part)].rect;
        let s = self.scale();
        (self.surf.rect[0] + (r.cx() * s) as i32, self.surf.rect[3])
    }

    pub fn part_rect_screen(&self, part: Part) -> [i32; 4] {
        let r = self.pieces[idx(part)].rect;
        let s = self.scale();
        let (x0, y0) = (self.surf.rect[0], self.surf.rect[1]);
        [
            x0 + (r.x * s) as i32,
            y0,
            x0 + (r.right() * s) as i32,
            y0 + (r.h * s) as i32,
        ]
    }

    fn hit(&self, x: f32, y: f32) -> Option<Part> {
        ALL.into_iter()
            .filter(|p| self.pieces[idx(*p)].rect.w > 0.0)
            .find(|p| self.pieces[idx(*p)].rect.contains(x, y))
    }

    fn refresh_highlights(&mut self) -> bool {
        let mut started = false;
        for p in ALL {
            let t = if self.active == Some(p) {
                1.0
            } else if self.pressed == Some(p) {
                0.9
            } else if self.hover == Some(p) {
                0.6
            } else {
                0.0
            };
            started |= self.pieces[idx(p)].hl.set(t);
        }
        started
    }

    pub fn set_active(&mut self, part: Option<Part>) -> bool {
        self.active = part;
        self.refresh_highlights()
    }

    /// Pointer moved to client px (x, y). Returns true if an animation started.
    pub fn on_move(&mut self, x: i32, y: i32) -> bool {
        let s = self.scale();
        let h = self.hit(x as f32 / s, y as f32 / s);
        if h != self.hover {
            self.hover = h;
            if h.is_some() {
                self.surf.track_leave();
            }
            return self.refresh_highlights();
        }
        false
    }

    pub fn on_leave(&mut self) -> bool {
        self.hover = None;
        self.pressed = None;
        self.refresh_highlights()
    }

    pub fn on_down(&mut self, x: i32, y: i32) -> bool {
        let s = self.scale();
        self.pressed = self.hit(x as f32 / s, y as f32 / s);
        self.refresh_highlights()
    }

    /// Returns the clicked part, if the press and release were on the same one.
    pub fn on_up(&mut self, x: i32, y: i32) -> Option<Part> {
        let s = self.scale();
        let h = self.hit(x as f32 / s, y as f32 / s);
        let clicked = (h.is_some() && h == self.pressed).then_some(h).flatten();
        self.pressed = None;
        self.refresh_highlights();
        clicked
    }

    pub fn part_at_screen(&self, sx: i32, sy: i32) -> Option<Part> {
        let s = self.scale();
        self.hit(
            (sx - self.surf.rect[0]) as f32 / s,
            (sy - self.surf.rect[1]) as f32 / s,
        )
    }

    pub fn step(&mut self, dt: f32) -> bool {
        let mut moving = false;
        for p in &mut self.pieces {
            moving |= p.hl.step(dt);
        }
        moving
    }
}

// Silence an unused-import lint for Align in builds without text-heavy parts.
#[allow(dead_code)]
const _A: Align = Align::Center;
