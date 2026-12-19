//! The clock's popover: notifications on the left, calendar on the right (GNOME's
//! "date menu"). The month grid is one layer, redrawn only when the month changes.
//!
//! Notifications: Windows only lets packaged apps with the userNotificationListener
//! capability read other apps' toasts, so M1 shows GNOME's empty state with a button
//! that opens Windows' notification centre (Win+N). See docs/ARCHITECTURE.md.

use sivix_compositor::{Align, Gpu, Layer, Weight};
use sivix_core::calendar;
use sivix_platform::locale;
use sivix_platform::monitors::MonitorInfo;
use sivix_theme::metrics as m;
use sivix_theme::Palette;

use crate::popover::Popover;
use crate::ui::{child, Fade, Rect};

const PAD: f32 = 16.0;
const NOTIF_W: f32 = 340.0;
const CAL_W: f32 = 320.0;
const H: f32 = 410.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    PrevMonth,
    NextMonth,
    Today,
    OpenNotifications,
}

pub struct CalendarPop {
    pub pop: Popover,
    content: Layer,
    buttons: Vec<(Action, Rect, Fade)>,
    view: (i32, u32),
    today: (i32, u32, u32),
    hover: Option<usize>,
    pressed: Option<usize>,
}

impl CalendarPop {
    pub fn new(gpu: &Gpu) -> windows::core::Result<Self> {
        let pop = Popover::new(gpu, "Sivix OS Calendar")?;
        let content = child(gpu, &pop.root);
        let n = locale::now();
        Ok(Self {
            pop,
            content,
            buttons: Vec::new(),
            view: (n.year, n.month),
            today: (n.year, n.month, n.day),
            hover: None,
            pressed: None,
        })
    }

    pub fn layout(
        &mut self,
        gpu: &Gpu,
        pal: &Palette,
        mon: &MonitorInfo,
        bar_bottom: i32,
        anchor_x: i32,
    ) {
        let n = locale::now();
        self.today = (n.year, n.month, n.day);
        self.view = (n.year, n.month);
        let w = NOTIF_W + CAL_W + PAD;
        self.pop.layout(gpu, pal, mon, bar_bottom, anchor_x, w, H);
        for (_, _, f) in self.buttons.drain(..) {
            let _ = self.pop.root.remove(&f.layer);
        }
        let cx = NOTIF_W + PAD;
        let defs = [
            (Action::Today, Rect::new(cx, PAD, CAL_W - PAD, 52.0)),
            (Action::PrevMonth, Rect::new(cx, PAD + 60.0, 36.0, 36.0)),
            (
                Action::NextMonth,
                Rect::new(cx + CAL_W - PAD - 36.0, PAD + 60.0, 36.0, 36.0),
            ),
            (
                Action::OpenNotifications,
                Rect::new(PAD + 40.0, H - PAD - 40.0, NOTIF_W - 80.0, 40.0),
            ),
        ];
        let sc = self.pop.scale;
        let card = self.pop.card;
        let hover_c = pal.fg.with_alpha(0.08);
        for (a, r) in defs {
            let mut f = Fade::hover(gpu, &self.pop.root);
            let radius = if a == Action::Today { 12.0 } else { r.h / 2.0 };
            f.draw_rrect(
                gpu,
                Rect::new(card.x + r.x, card.y + r.y, r.w, r.h),
                radius,
                hover_c,
                sc,
            );
            self.buttons.push((a, r, f));
        }
        self.draw(gpu, pal);
    }

    pub fn draw(&mut self, gpu: &Gpu, pal: &Palette) {
        let sc = self.pop.scale;
        let card = self.pop.card;
        let (pw, ph) = card.px_size(sc);
        let (vy, vm) = self.view;
        let today = self.today;
        let first = locale::first_weekday();
        let cells = calendar::month_grid(vy, vm, first);
        let weekday = locale::long_weekday(today.0, today.1, today.2);
        let date = locale::long_date(today.0, today.1, today.2);
        let title = locale::month_title(vy, vm);
        let letters: Vec<String> = (0..7)
            .map(|i| locale::weekday_letter((first + i) % 7))
            .collect();
        let (fg, dim, acc, on_acc, cardc) =
            (pal.fg, pal.dim_fg, pal.accent, pal.on_accent, pal.card);
        let notif_btn = self
            .buttons
            .iter()
            .find(|b| b.0 == Action::OpenNotifications)
            .map(|b| b.1);
        let _ = self.content.draw(gpu, pw, ph, sc, |p| {
            // Left: notifications (empty state).
            p.fill_rrect(PAD, PAD, NOTIF_W - PAD, H - PAD * 2.0, 14.0, cardc);
            p.text(
                "No Notifications",
                PAD,
                0.0,
                NOTIF_W - PAD,
                H - 40.0,
                16.0,
                Weight::Semibold,
                Align::Center,
                dim,
            );
            if let Some(r) = notif_btn {
                p.fill_rrect(r.x, r.y, r.w, r.h, r.h / 2.0, pal.toggle_off);
                p.text(
                    "Open Notification Center",
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    13.0,
                    Weight::Semibold,
                    Align::Center,
                    fg,
                );
            }
            // Right: today, month header, grid.
            let x0 = NOTIF_W + PAD;
            let cw = CAL_W - PAD;
            p.text(
                &weekday,
                x0 + 10.0,
                PAD + 4.0,
                cw,
                20.0,
                13.0,
                Weight::Semibold,
                Align::Leading,
                dim,
            );
            p.text(
                &date,
                x0 + 10.0,
                PAD + 24.0,
                cw,
                26.0,
                18.0,
                Weight::Bold,
                Align::Leading,
                fg,
            );
            let hy = PAD + 60.0;
            p.icon("pan-start", x0 + 10.0, hy + 10.0, 16.0, fg);
            p.icon("pan-end", x0 + cw - 26.0, hy + 10.0, 16.0, fg);
            p.text(
                &title,
                x0,
                hy,
                cw,
                36.0,
                14.0,
                Weight::Bold,
                Align::Center,
                fg,
            );
            let cell = cw / 7.0;
            let gy = hy + 44.0;
            for (i, l) in letters.iter().enumerate() {
                p.text(
                    l,
                    x0 + i as f32 * cell,
                    gy,
                    cell,
                    22.0,
                    12.0,
                    Weight::Semibold,
                    Align::Center,
                    dim,
                );
            }
            let gy = gy + 28.0;
            let row_h = (H - PAD - gy) / 6.0;
            for (i, c) in cells.iter().enumerate() {
                let (col, row) = ((i % 7) as f32, (i / 7) as f32);
                let (x, y) = (x0 + col * cell, gy + row * row_h);
                let is_today = (c.year, c.month, c.day) == today;
                let color = if is_today {
                    p.fill_circle(
                        x + cell / 2.0,
                        y + row_h / 2.0,
                        row_h.min(cell) / 2.0 - 2.0,
                        acc,
                    );
                    on_acc
                } else if c.in_month {
                    fg
                } else {
                    dim.with_alpha(dim.a * 0.6)
                };
                let wt = if is_today {
                    Weight::Bold
                } else {
                    Weight::Regular
                };
                p.text(
                    &c.day.to_string(),
                    x,
                    y,
                    cell,
                    row_h,
                    13.0,
                    wt,
                    Align::Center,
                    color,
                );
            }
        });
        self.content.set_offset(card.x * sc, card.y * sc);
    }

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        let (cx, cy) = self.pop.to_card(x, y);
        self.buttons.iter().position(|b| b.1.contains(cx, cy))
    }

    fn set_hover(&mut self, h: Option<usize>) -> bool {
        self.hover = h;
        let mut s = false;
        for (i, b) in self.buttons.iter_mut().enumerate() {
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
    pub fn on_up(&mut self, gpu: &Gpu, pal: &Palette, x: i32, y: i32) -> Option<Action> {
        let h = self.hit(x, y);
        if h.is_none() || h != self.pressed.take() {
            return None;
        }
        let a = self.buttons[h.unwrap()].0;
        match a {
            Action::PrevMonth => self.view = calendar::add_months(self.view.0, self.view.1, -1),
            Action::NextMonth => self.view = calendar::add_months(self.view.0, self.view.1, 1),
            Action::Today => self.view = (self.today.0, self.today.1),
            Action::OpenNotifications => return Some(a),
        }
        self.draw(gpu, pal);
        Some(a)
    }

    pub fn outside(&self, x: i32, y: i32) -> bool {
        let (cx, cy) = self.pop.to_card(x, y);
        !Rect::new(0.0, 0.0, self.pop.card.w, self.pop.card.h).contains(cx, cy)
    }

    pub fn step(&mut self, dt: f32) -> bool {
        let mut moving = self.pop.step(dt);
        for b in &mut self.buttons {
            moving |= b.2.step(dt);
        }
        moving
    }

    pub fn _width() -> f32 {
        NOTIF_W + CAL_W + PAD + m::SHADOW_MARGIN * 2.0
    }
}
