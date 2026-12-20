//! The top bar's Linux menu: "Switch to Linux" (with a status dot) and, underneath,
//! "Pause Linux" / "Start Linux" for the Linux that runs inside Windows, or "Restart into
//! Linux" when Linux has its own partition. Built like the calendar popover; the busy states
//! show a spinner.

use sivix_compositor::{Align, Gpu, Layer, Painter, Weight};
use sivix_platform::monitors::MonitorInfo;
use sivix_theme::{Color, Palette};

use crate::popover::Popover;
use crate::ui::{child, Fade, Rect};

const PAD: f32 = 8.0;
const W: f32 = 250.0;
const ROW_H: f32 = 40.0;
const NOTE_H: f32 = 34.0;
const GREEN: Color = Color::hex(0x3a944a);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    Paused,
    /// Booting Linux (Start Linux, or Switch to Linux while paused).
    Starting,
    Stopping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Switch,
    Toggle,
}

pub struct LinuxPop {
    pub pop: Popover,
    content: Layer,
    rows: Vec<(Action, Rect, Fade)>,
    pub status: Status,
    /// Linux is installed on its own partition rather than running inside Windows, so the
    /// second row restarts into it instead of pausing a virtual machine.
    pub native: bool,
    /// A short problem message shown under the rows ("WSL isn't installed.").
    pub note: String,
    spin: f32,
    hover: Option<usize>,
    pressed: Option<usize>,
    at: Option<(MonitorInfo, i32, i32)>,
}

impl LinuxPop {
    pub fn new(gpu: &Gpu) -> windows::core::Result<Self> {
        let pop = Popover::new(gpu, "Sivix OS Linux")?;
        let content = child(gpu, &pop.root);
        Ok(Self {
            pop,
            content,
            rows: Vec::new(),
            status: Status::Running,
            native: false,
            note: String::new(),
            spin: 0.0,
            hover: None,
            pressed: None,
            at: None,
        })
    }

    fn busy(&self) -> bool {
        matches!(self.status, Status::Starting | Status::Stopping)
    }

    fn height(&self) -> f32 {
        PAD * 2.0 + ROW_H * 2.0 + if self.note.is_empty() { 0.0 } else { NOTE_H }
    }

    pub fn layout(&mut self, gpu: &Gpu, pal: &Palette, mon: &MonitorInfo, bar_bottom: i32, anchor_x: i32) {
        self.at = Some((mon.clone(), bar_bottom, anchor_x));
        self.pop.layout(gpu, pal, mon, bar_bottom, anchor_x, W, self.height());
        for (_, _, f) in self.rows.drain(..) {
            let _ = self.pop.root.remove(&f.layer);
        }
        let (sc, card) = (self.pop.scale, self.pop.card);
        let hover_c = pal.fg.with_alpha(0.08);
        for (i, a) in [Action::Switch, Action::Toggle].into_iter().enumerate() {
            let r = Rect::new(PAD, PAD + i as f32 * ROW_H, W - PAD * 2.0, ROW_H);
            let mut f = Fade::hover(gpu, &self.pop.root);
            f.draw_rrect(gpu, Rect::new(card.x + r.x, card.y + r.y, r.w, r.h), 10.0, hover_c, sc);
            self.rows.push((a, r, f));
        }
        self.draw(gpu, pal);
    }

    /// Change what the menu shows; re-lays the card out if the note appeared or went.
    pub fn set(&mut self, gpu: &Gpu, pal: &Palette, status: Status, note: &str) {
        let resize = self.note.is_empty() != note.is_empty();
        self.status = status;
        self.note = note.to_string();
        match (&self.at, resize && self.pop.is_open()) {
            (Some((mon, bottom, ax)), true) => {
                let (mon, bottom, ax) = (mon.clone(), *bottom, *ax);
                self.layout(gpu, pal, &mon, bottom, ax);
            }
            _ => self.draw(gpu, pal),
        }
    }

    pub fn draw(&mut self, gpu: &Gpu, pal: &Palette) {
        let (sc, card) = (self.pop.scale, self.pop.card);
        let (pw, ph) = card.px_size(sc);
        let (fg, dim) = (pal.fg, pal.dim_fg);
        let (status, spin) = (self.status, self.spin);
        let busy = self.busy();
        let note = self.note.clone();
        let switch_label = match status {
            Status::Starting => "Starting Linux…",
            _ => "Switch to Linux",
        };
        let native = self.native;
        let toggle_label = match (native, status) {
            (true, _) => "Restart into Linux",
            (false, Status::Running) => "Pause Linux",
            (false, Status::Paused | Status::Starting) => "Start Linux",
            (false, Status::Stopping) => "Pausing Linux…",
        };
        let _ = self.content.draw(gpu, pw, ph, sc, |p| {
            let spinner = |p: &Painter, cx: f32, cy: f32| {
                for k in 0..8 {
                    let a = k as f32 / 8.0 * std::f32::consts::TAU;
                    let lead = ((spin * 1.2 - k as f32 / 8.0).rem_euclid(1.0)).min(1.0);
                    p.fill_circle(cx + a.cos() * 7.0, cy + a.sin() * 7.0, 1.8, fg.with_alpha(0.25 + 0.75 * (1.0 - lead)));
                }
            };
            // Row 1: status dot (or spinner) + "Switch to Linux".
            let y = PAD;
            if status == Status::Starting {
                spinner(p, PAD + 20.0, y + ROW_H / 2.0);
            } else {
                let c = if status == Status::Running { GREEN } else { dim };
                p.fill_circle(PAD + 20.0, y + ROW_H / 2.0, 4.5, c);
            }
            let dimmed = if status == Status::Stopping { dim } else { fg };
            p.text(switch_label, PAD + 40.0, y, W - PAD * 2.0 - 40.0, ROW_H, 14.0, Weight::Semibold, Align::Leading, dimmed);
            // Row 2: pause / start.
            let y = PAD + ROW_H;
            if status == Status::Stopping {
                spinner(p, PAD + 20.0, y + ROW_H / 2.0);
            } else {
                let icon = match (native, status) {
                    (true, _) => "view-refresh",
                    (false, Status::Running) => "system-shutdown",
                    (false, _) => "media-playback-start",
                };
                p.icon(icon, PAD + 12.0, y + (ROW_H - 16.0) / 2.0, 16.0, fg);
            }
            let c = if busy { dim } else { fg };
            p.text(toggle_label, PAD + 40.0, y, W - PAD * 2.0 - 40.0, ROW_H, 14.0, Weight::Semibold, Align::Leading, c);
            if !note.is_empty() {
                p.text(&note, PAD + 12.0, PAD + ROW_H * 2.0, W - PAD * 2.0 - 12.0, NOTE_H, 12.0, Weight::Regular, Align::Leading, dim);
            }
        });
        self.content.set_offset(card.x * sc, card.y * sc);
    }

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        let (cx, cy) = self.pop.to_card(x, y);
        self.rows.iter().position(|b| b.1.contains(cx, cy))
    }

    fn set_hover(&mut self, h: Option<usize>) -> bool {
        self.hover = h;
        let mut s = false;
        for (i, b) in self.rows.iter_mut().enumerate() {
            s |= b.2.set(if Some(i) == h { 1.0 } else { 0.0 });
        }
        s
    }

    pub fn on_move(&mut self, x: i32, y: i32) -> bool {
        let h = self.hit(x, y);
        if h != self.hover {
            self.pop.surf.track_leave();
            return self.set_hover(h);
        }
        false
    }
    pub fn on_leave(&mut self) -> bool {
        self.set_hover(None)
    }
    pub fn on_down(&mut self, x: i32, y: i32) {
        self.pressed = self.hit(x, y);
    }
    /// The row that was clicked. While Linux is starting or stopping, rows do nothing.
    pub fn on_up(&mut self, x: i32, y: i32) -> Option<Action> {
        let h = self.hit(x, y)?;
        if Some(h) != self.pressed.take() || self.busy() {
            return None;
        }
        Some(self.rows[h].0)
    }

    pub fn outside(&self, x: i32, y: i32) -> bool {
        let (cx, cy) = self.pop.to_card(x, y);
        !Rect::new(0.0, 0.0, self.pop.card.w, self.pop.card.h).contains(cx, cy)
    }

    /// Returns true while something moves (the popover itself, hover fades, a spinner).
    pub fn step(&mut self, gpu: &Gpu, pal: &Palette, dt: f32) -> bool {
        let mut moving = self.pop.step(dt);
        for b in &mut self.rows {
            moving |= b.2.step(dt);
        }
        if self.busy() && self.pop.is_open() {
            self.spin = (self.spin + dt).rem_euclid(1.0 / 1.2 * 8.0);
            self.draw(gpu, pal);
            moving = true;
        }
        moving
    }
}
