//! Quick Settings (GNOME 46 layout): header with battery and Screenshot / Settings /
//! Lock / Power buttons, volume and brightness sliders, and a two-column grid of
//! rounded toggle pills.
//!
//! Animation model: a toggle is two pre-drawn layers ("off" and "on") whose cross-fade
//! is an opacity animation; a slider is trough + accent fill + knob, and moving it only
//! changes the knob's offset and the fill's clip edge. Dragging never redraws pixels.

use sivix_compositor::{Align, Gpu, Layer, Weight};
use sivix_platform::monitors::MonitorInfo;
use sivix_platform::quick::PowerMode;
use sivix_platform::system::Network;
use sivix_theme::metrics as m;
use sivix_theme::motion::{durations, Animated};
use sivix_theme::{Color, Palette};

use crate::popover::Popover;
use crate::services::SystemState;
use crate::topbar::{battery_icon, volume_icon};
use crate::ui::{child, Fade, Rect};

const PAD: f32 = 16.0;
const KNOB: f32 = 20.0;
const TROUGH: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleKind {
    Wifi,
    Bluetooth,
    PowerMode,
    NightLight,
    DarkStyle,
    Airplane,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderKind {
    Volume,
    Brightness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderBtn {
    Screenshot,
    Settings,
    Lock,
    Power,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Header(HeaderBtn),
    Toggle(ToggleKind),
    SliderIcon(SliderKind),
    Slider(SliderKind, f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Header(usize),
    SliderIcon(usize),
    SliderTrack(usize),
    Toggle(usize),
}

struct HeaderButton {
    kind: HeaderBtn,
    rect: Rect,
    hl: Fade,
}

struct Toggle {
    kind: ToggleKind,
    rect: Rect,
    off: Layer,
    on: Fade,
    hl: Fade,
    drawn: Option<(String, String, &'static str)>,
    is_on: bool,
}

struct Slider {
    kind: SliderKind,
    icon_rect: Rect,
    track: Rect,
    icon: Layer,
    icon_hl: Fade,
    trough: Layer,
    fill: Layer,
    knob: Layer,
    value: Animated,
    icon_name: &'static str,
}

pub struct QuickSettings {
    pub pop: Popover,
    header: Vec<HeaderButton>,
    header_icons: Layer,
    battery: Layer,
    toggles: Vec<Toggle>,
    sliders: Vec<Slider>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    dragging: Option<usize>,
    /// Which optional pieces exist, so a change (e.g. Bluetooth adapter appears)
    /// triggers a relayout.
    shape: (bool, bool, bool, bool),
}

fn toggle_text(kind: ToggleKind, s: &SystemState) -> (String, String, &'static str, bool) {
    match kind {
        ToggleKind::Wifi => {
            let on = s.wifi_radio == Some(true);
            let sub = match (&s.network, &s.wifi) {
                (Network::WiFi(_), Some(l)) if !l.ssid.is_empty() => l.ssid.clone(),
                (Network::WiFi(name), _) => name.clone(),
                (Network::Wired(_), _) if on => "Wired".into(),
                _ if on => "Not connected".into(),
                _ => "Off".into(),
            };
            ("Wi-Fi".into(), sub, "network-wireless-signal-excellent", on)
        }
        ToggleKind::Bluetooth => {
            let on = s.bt_radio == Some(true);
            (
                "Bluetooth".into(),
                if on { "On".into() } else { "Off".into() },
                if on {
                    "bluetooth"
                } else {
                    "bluetooth-disabled"
                },
                on,
            )
        }
        ToggleKind::PowerMode => {
            let mode = s.power_mode.unwrap_or(PowerMode::Balanced);
            let icon = match mode {
                PowerMode::PowerSaver => "power-profile-power-saver",
                PowerMode::Balanced => "power-profile-balanced",
                PowerMode::Performance => "power-profile-performance",
            };
            (
                "Power Mode".into(),
                mode.label().into(),
                icon,
                mode != PowerMode::Balanced,
            )
        }
        ToggleKind::NightLight => (
            "Night Light".into(),
            "Open settings".into(),
            "night-light",
            false,
        ),
        ToggleKind::DarkStyle => (
            "Dark Style".into(),
            String::new(),
            "weather-clear-night",
            s.dark,
        ),
        ToggleKind::Airplane => (
            "Airplane Mode".into(),
            String::new(),
            "airplane-mode",
            s.airplane,
        ),
    }
}

impl QuickSettings {
    pub fn new(gpu: &Gpu) -> windows::core::Result<Self> {
        let pop = Popover::new(gpu, "Sivix OS Quick Settings")?;
        let header_icons = child(gpu, &pop.root);
        let battery = child(gpu, &pop.root);
        Ok(Self {
            pop,
            header: Vec::new(),
            header_icons,
            battery,
            toggles: Vec::new(),
            sliders: Vec::new(),
            hover: None,
            pressed: None,
            dragging: None,
            shape: (false, false, false, false),
        })
    }

    fn shape_of(s: &SystemState) -> (bool, bool, bool, bool) {
        (
            s.wifi_radio.is_some(),
            s.bt_radio.is_some(),
            s.brightness.is_some(),
            s.battery.is_some(),
        )
    }

    pub fn needs_relayout(&self, s: &SystemState) -> bool {
        Self::shape_of(s) != self.shape
    }

    /// Build every layer for the current state and place the popover under `bar`.
    pub fn layout(
        &mut self,
        gpu: &Gpu,
        pal: &Palette,
        s: &SystemState,
        mon: &MonitorInfo,
        bar_bottom: i32,
        anchor_x: i32,
    ) {
        self.shape = Self::shape_of(s);
        // Fresh layers each layout (rare: on open after a shape/theme/monitor change).
        let root = &self.pop.root;
        for t in self.toggles.drain(..) {
            let _ = root.remove(&t.off);
            let _ = root.remove(&t.on.layer);
            let _ = root.remove(&t.hl.layer);
        }
        for sl in self.sliders.drain(..) {
            for l in [&sl.icon, &sl.icon_hl.layer, &sl.trough, &sl.fill, &sl.knob] {
                let _ = root.remove(l);
            }
        }
        for h in self.header.drain(..) {
            let _ = root.remove(&h.hl.layer);
        }

        let w = m::QS_WIDTH;
        let mut y = PAD;
        // Header.
        let hb = m::QS_HEADER_BUTTON;
        let kinds = [
            HeaderBtn::Power,
            HeaderBtn::Lock,
            HeaderBtn::Settings,
            HeaderBtn::Screenshot,
        ];
        let mut x = w - PAD - hb;
        for k in kinds {
            self.header.push(HeaderButton {
                kind: k,
                rect: Rect::new(x, y, hb, hb),
                hl: Fade::hover(gpu, &self.pop.root),
            });
            x -= hb + 8.0;
        }
        let header_y = y;
        y += hb + 14.0;
        // Sliders.
        let mut kinds = vec![SliderKind::Volume];
        if s.brightness.is_some() {
            kinds.push(SliderKind::Brightness);
        }
        for k in kinds {
            let icon_rect = Rect::new(PAD, y, m::QS_SLIDER_H, m::QS_SLIDER_H);
            let track = Rect::new(
                PAD + m::QS_SLIDER_H + 8.0,
                y,
                w - PAD * 2.0 - m::QS_SLIDER_H - 8.0,
                m::QS_SLIDER_H,
            );
            let icon_hl = Fade::hover(gpu, &self.pop.root);
            let v = match k {
                SliderKind::Volume => s.volume.unwrap_or(0.0),
                SliderKind::Brightness => s.brightness.unwrap_or(0.0),
            };
            self.sliders.push(Slider {
                kind: k,
                icon_rect,
                track,
                icon: child(gpu, &self.pop.root),
                icon_hl,
                trough: child(gpu, &self.pop.root),
                fill: child(gpu, &self.pop.root),
                knob: child(gpu, &self.pop.root),
                value: Animated::spring(v, 180.0),
                icon_name: "",
            });
            y += m::QS_SLIDER_H + 6.0;
        }
        y += 8.0;
        // Toggles.
        let mut kinds = Vec::new();
        if s.wifi_radio.is_some() {
            kinds.push(ToggleKind::Wifi);
        }
        if s.bt_radio.is_some() {
            kinds.push(ToggleKind::Bluetooth);
        }
        kinds.extend([
            ToggleKind::PowerMode,
            ToggleKind::NightLight,
            ToggleKind::DarkStyle,
        ]);
        if s.wifi_radio.is_some() || s.bt_radio.is_some() {
            kinds.push(ToggleKind::Airplane);
        }
        let col_w = (w - PAD * 2.0 - m::QS_SPACING) / 2.0;
        for (i, k) in kinds.into_iter().enumerate() {
            let (col, row) = (i % 2, i / 2);
            let rect = Rect::new(
                PAD + col as f32 * (col_w + m::QS_SPACING),
                y + row as f32 * (m::QS_TOGGLE_H + m::QS_SPACING),
                col_w,
                m::QS_TOGGLE_H,
            );
            let off = child(gpu, &self.pop.root);
            let on = Fade::new(gpu, &self.pop.root, durations::TOGGLE);
            let hl = Fade::hover(gpu, &self.pop.root);
            self.toggles.push(Toggle {
                kind: k,
                rect,
                off,
                on,
                hl,
                drawn: None,
                is_on: false,
            });
        }
        let rows = self.toggles.len().div_ceil(2) as f32;
        y += rows * m::QS_TOGGLE_H + (rows - 1.0).max(0.0) * m::QS_SPACING + PAD;

        self.pop.layout(gpu, pal, mon, bar_bottom, anchor_x, w, y);
        let sc = self.pop.scale;
        let card = self.pop.card;

        // Header icons: drawn as one layer; hover highlights are separate circles.
        let fg = pal.fg;
        let hover_c = pal.fg.with_alpha(0.10);
        let header: Vec<(Rect, HeaderBtn)> = self.header.iter().map(|h| (h.rect, h.kind)).collect();
        let (pw, ph) = ((w * sc).ceil() as u32, ((hb + 1.0) * sc).ceil() as u32);
        let _ = self.header_icons.draw(gpu, pw, ph, sc, |p| {
            for (r, k) in &header {
                let name = match k {
                    HeaderBtn::Screenshot => "camera-photo",
                    HeaderBtn::Settings => "emblem-system",
                    HeaderBtn::Lock => "system-lock-screen",
                    HeaderBtn::Power => "system-shutdown",
                };
                p.fill_circle(r.cx(), r.h / 2.0, r.w / 2.0, pal.toggle_off);
                p.icon(name, r.cx() - 8.0, r.h / 2.0 - 8.0, 16.0, fg);
            }
        });
        self.header_icons
            .set_offset(card.x * sc, (card.y + header_y) * sc);
        for h in &mut self.header {
            let r = Rect::new(card.x + h.rect.x, card.y + h.rect.y, h.rect.w, h.rect.h);
            h.hl.draw_rrect(gpu, r, h.rect.w / 2.0, hover_c, sc);
        }
        self.draw_battery(gpu, pal, s);

        // Sliders.
        let acc = pal.accent;
        for sl in &mut self.sliders {
            let tr = sl.track;
            let (tw, th) = tr.px_size(sc);
            let trough_c = pal.slider_trough;
            let _ = sl.trough.draw(gpu, tw, th, sc, |p| {
                p.fill_rrect(
                    KNOB / 2.0 - TROUGH / 2.0,
                    (tr.h - TROUGH) / 2.0,
                    tr.w - KNOB + TROUGH,
                    TROUGH,
                    TROUGH / 2.0,
                    trough_c,
                );
            });
            let _ = sl.fill.draw(gpu, tw, th, sc, |p| {
                p.fill_rrect(
                    KNOB / 2.0 - TROUGH / 2.0,
                    (tr.h - TROUGH) / 2.0,
                    tr.w - KNOB + TROUGH,
                    TROUGH,
                    TROUGH / 2.0,
                    acc,
                );
            });
            let knob_c = Color::WHITE;
            let ring = pal.shadow;
            let k = KNOB + 4.0;
            let _ = sl.knob.draw(
                gpu,
                (k * sc).ceil() as u32,
                (k * sc).ceil() as u32,
                sc,
                |p| {
                    p.fill_circle(k / 2.0, k / 2.0 + 0.5, KNOB / 2.0 + 0.8, ring);
                    p.fill_circle(k / 2.0, k / 2.0, KNOB / 2.0, knob_c);
                },
            );
            for l in [&mut sl.trough, &mut sl.fill] {
                l.set_offset((card.x + tr.x) * sc, (card.y + tr.y) * sc);
            }
            let ir = Rect::new(
                card.x + sl.icon_rect.x,
                card.y + sl.icon_rect.y,
                sl.icon_rect.w,
                sl.icon_rect.h,
            );
            sl.icon_hl.draw_rrect(gpu, ir, ir.w / 2.0, hover_c, sc);
            sl.icon_name = "";
        }
        let card_origin = (card.x, card.y);
        for i in 0..self.sliders.len() {
            self.apply_slider(gpu, i, card_origin);
        }
        self.update(gpu, pal, s, true);
    }

    fn draw_battery(&mut self, gpu: &Gpu, pal: &Palette, s: &SystemState) {
        let sc = self.pop.scale;
        let card = self.pop.card;
        let Some((pct, charging)) = s.battery else {
            self.battery.release_content();
            return;
        };
        let text = format!("{pct} %");
        let fg = pal.fg;
        let bgc = pal.toggle_off;
        let (tw, _) = gpu.fonts.measure(&text, 14.0, Weight::Semibold);
        let w = 16.0 + 8.0 + tw + 32.0;
        let h = m::QS_HEADER_BUTTON;
        let icon = battery_icon(pct, charging);
        let _ = self.battery.draw(
            gpu,
            (w * sc).ceil() as u32,
            (h * sc).ceil() as u32,
            sc,
            |p| {
                p.fill_rrect(0.0, 0.0, w, h, h / 2.0, bgc);
                p.icon(icon, 16.0, h / 2.0 - 8.0, 16.0, fg);
                p.text(
                    &text,
                    40.0,
                    0.0,
                    tw + 8.0,
                    h,
                    14.0,
                    Weight::Semibold,
                    Align::Leading,
                    fg,
                );
            },
        );
        self.battery
            .set_offset((card.x + PAD) * sc, (card.y + PAD) * sc);
    }

    fn apply_slider(&mut self, gpu: &Gpu, i: usize, card: (f32, f32)) {
        let sc = self.pop.scale;
        let sl = &mut self.sliders[i];
        let v = sl.value.value().clamp(0.0, 1.0);
        let tr = sl.track;
        let cx = KNOB / 2.0 + v * (tr.w - KNOB);
        let k = KNOB + 4.0;
        sl.knob.set_offset_f(
            (card.0 + tr.x + cx - k / 2.0) * sc,
            (card.1 + tr.y + tr.h / 2.0 - k / 2.0) * sc,
        );
        sl.fill
            .set_clip(gpu, [0.0, 0.0, (cx * sc).max(0.0), tr.h * sc], 0.0);
    }

    /// Bring the content in line with `s` (redraws only what changed).
    pub fn update(&mut self, gpu: &Gpu, pal: &Palette, s: &SystemState, force: bool) -> bool {
        let sc = self.pop.scale;
        let card = self.pop.card;
        let mut started = false;
        for t in &mut self.toggles {
            let (title, sub, icon, on) = toggle_text(t.kind, s);
            let key = (title.clone(), sub.clone(), icon);
            if force || t.drawn.as_ref() != Some(&key) {
                let r = t.rect;
                let (pw, ph) = r.px_size(sc);
                let draw = |p: &mut sivix_compositor::Painter, bg: Color, fg: Color, dim: Color| {
                    p.fill_rrect(0.0, 0.0, r.w, r.h, r.h / 2.0, bg);
                    p.icon(icon, 18.0, r.h / 2.0 - 8.0, 16.0, fg);
                    let tx = 18.0 + 16.0 + 12.0;
                    let tw = r.w - tx - 14.0;
                    if sub.is_empty() {
                        p.text(
                            &title,
                            tx,
                            0.0,
                            tw,
                            r.h,
                            14.0,
                            Weight::Semibold,
                            Align::Leading,
                            fg,
                        );
                    } else {
                        p.text(
                            &title,
                            tx,
                            8.0,
                            tw,
                            19.0,
                            14.0,
                            Weight::Semibold,
                            Align::Leading,
                            fg,
                        );
                        p.text(
                            &sub,
                            tx,
                            26.0,
                            tw,
                            17.0,
                            12.0,
                            Weight::Regular,
                            Align::Leading,
                            dim,
                        );
                    }
                };
                let (off_bg, fg, dim) = (pal.toggle_off, pal.fg, pal.dim_fg);
                let _ = t.off.draw(gpu, pw, ph, sc, |p| draw(p, off_bg, fg, dim));
                let (acc, on_fg) = (pal.accent, pal.on_accent);
                let _ = t.on.layer.draw(gpu, pw, ph, sc, |p| {
                    draw(p, acc, on_fg, on_fg.with_alpha(0.8))
                });
                let hover_c = pal.fg.with_alpha(0.07);
                t.hl.draw_rrect(
                    gpu,
                    Rect::new(card.x + r.x, card.y + r.y, r.w, r.h),
                    r.h / 2.0,
                    hover_c,
                    sc,
                );
                t.off.set_offset((card.x + r.x) * sc, (card.y + r.y) * sc);
                t.on.layer
                    .set_offset((card.x + r.x) * sc, (card.y + r.y) * sc);
                t.drawn = Some(key);
            }
            if force {
                t.on.snap(if on { 1.0 } else { 0.0 });
            } else if on != t.is_on {
                started |= t.on.set(if on { 1.0 } else { 0.0 });
            }
            t.is_on = on;
        }
        // Sliders follow external changes (volume keys…) unless being dragged.
        for (i, sl) in self.sliders.iter_mut().enumerate() {
            let (v, icon) = match sl.kind {
                SliderKind::Volume => (
                    s.volume.unwrap_or(0.0) * if s.muted { 0.0 } else { 1.0 },
                    volume_icon(s),
                ),
                SliderKind::Brightness => (s.brightness.unwrap_or(0.0), "display-brightness"),
            };
            if self.dragging != Some(i) {
                if force {
                    sl.value.snap(v);
                } else {
                    started |= sl.value.set_target(v);
                }
            }
            if force || sl.icon_name != icon {
                sl.icon_name = icon;
                let fg = pal.fg;
                let r = sl.icon_rect;
                let (pw, ph) = r.px_size(sc);
                let _ = sl.icon.draw(gpu, pw, ph, sc, |p| {
                    p.icon(icon, r.w / 2.0 - 8.0, r.h / 2.0 - 8.0, 16.0, fg)
                });
                sl.icon.set_offset((card.x + r.x) * sc, (card.y + r.y) * sc);
            }
        }
        if force {
            self.draw_battery(gpu, pal, s);
        }
        let origin = (card.x, card.y);
        for i in 0..self.sliders.len() {
            self.apply_slider(gpu, i, origin);
        }
        started
    }

    pub fn redraw_battery(&mut self, gpu: &Gpu, pal: &Palette, s: &SystemState) {
        self.draw_battery(gpu, pal, s);
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if let Some(i) = self.header.iter().position(|h| h.rect.contains(x, y)) {
            return Some(Hit::Header(i));
        }
        for (i, s) in self.sliders.iter().enumerate() {
            if s.icon_rect.contains(x, y) {
                return Some(Hit::SliderIcon(i));
            }
            if s.track.contains(x, y) {
                return Some(Hit::SliderTrack(i));
            }
        }
        self.toggles
            .iter()
            .position(|t| t.rect.contains(x, y))
            .map(Hit::Toggle)
    }

    fn set_hover(&mut self, h: Option<Hit>) -> bool {
        self.hover = h;
        let mut started = false;
        for (i, b) in self.header.iter_mut().enumerate() {
            started |= b.hl.set(if h == Some(Hit::Header(i)) { 1.0 } else { 0.0 });
        }
        for (i, s) in self.sliders.iter_mut().enumerate() {
            started |= s.icon_hl.set(if h == Some(Hit::SliderIcon(i)) {
                1.0
            } else {
                0.0
            });
        }
        for (i, t) in self.toggles.iter_mut().enumerate() {
            started |= t.hl.set(if h == Some(Hit::Toggle(i)) { 1.0 } else { 0.0 });
        }
        started
    }

    fn slider_value_at(&self, i: usize, x: f32) -> f32 {
        let tr = self.sliders[i].track;
        ((x - tr.x - KNOB / 2.0) / (tr.w - KNOB)).clamp(0.0, 1.0)
    }

    /// Returns (animation started, action to perform).
    pub fn on_move(&mut self, gpu: &Gpu, x: i32, y: i32) -> (bool, Option<Action>) {
        let (cx, cy) = self.pop.to_card(x, y);
        if let Some(i) = self.dragging {
            let v = self.slider_value_at(i, cx);
            self.sliders[i].value.snap(v);
            let card = (self.pop.card.x, self.pop.card.y);
            self.apply_slider(gpu, i, card);
            return (true, Some(Action::Slider(self.sliders[i].kind, v)));
        }
        let h = self.hit(cx, cy);
        if h != self.hover {
            self.pop.surf.track_leave();
            return (self.set_hover(h), None);
        }
        (false, None)
    }

    pub fn on_leave(&mut self) -> bool {
        if self.dragging.is_some() {
            return false;
        }
        self.set_hover(None)
    }

    pub fn on_down(&mut self, gpu: &Gpu, x: i32, y: i32) -> (bool, Option<Action>) {
        let (cx, cy) = self.pop.to_card(x, y);
        let h = self.hit(cx, cy);
        self.pressed = h;
        if let Some(Hit::SliderTrack(i)) = h {
            self.dragging = Some(i);
            unsafe {
                windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.pop.surf.hwnd);
            }
            let v = self.slider_value_at(i, cx);
            self.sliders[i].value.snap(v);
            let card = (self.pop.card.x, self.pop.card.y);
            self.apply_slider(gpu, i, card);
            return (true, Some(Action::Slider(self.sliders[i].kind, v)));
        }
        (false, None)
    }

    pub fn on_up(&mut self, x: i32, y: i32) -> Option<Action> {
        if self.dragging.take().is_some() {
            unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            }
            self.pressed = None;
            return None;
        }
        let (cx, cy) = self.pop.to_card(x, y);
        let h = self.hit(cx, cy);
        let pressed = self.pressed.take();
        if h != pressed {
            return None;
        }
        match h? {
            Hit::Header(i) => Some(Action::Header(self.header[i].kind)),
            Hit::SliderIcon(i) => Some(Action::SliderIcon(self.sliders[i].kind)),
            Hit::Toggle(i) => Some(Action::Toggle(self.toggles[i].kind)),
            Hit::SliderTrack(_) => None,
        }
    }

    /// True if (client px) is outside the card (a click there closes, like GNOME).
    pub fn outside(&self, x: i32, y: i32) -> bool {
        let (cx, cy) = self.pop.to_card(x, y);
        !Rect::new(0.0, 0.0, self.pop.card.w, self.pop.card.h).contains(cx, cy)
    }

    pub fn step(&mut self, gpu: &Gpu, dt: f32) -> bool {
        let mut moving = self.pop.step(dt);
        for h in &mut self.header {
            moving |= h.hl.step(dt);
        }
        for t in &mut self.toggles {
            moving |= t.on.step(dt);
            moving |= t.hl.step(dt);
        }
        let card = (self.pop.card.x, self.pop.card.y);
        for i in 0..self.sliders.len() {
            let sl = &mut self.sliders[i];
            let mv = sl.value.step(dt) | sl.icon_hl.step(dt);
            moving |= mv;
            self.apply_slider(gpu, i, card);
        }
        moving
    }
}
