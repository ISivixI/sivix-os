//! A GNOME-style popover: rounded card with a soft shadow that fades in while sliding
//! down a few pixels and scaling from 97 %. Open/close are interruptible — reopening
//! mid-close reverses from wherever it is.

use sivix_compositor::{Gpu, Layer};
use sivix_platform::monitors::MonitorInfo;
use sivix_theme::metrics as m;
use sivix_theme::motion::{durations, Animated};
use sivix_theme::Palette;

use crate::ui::{child, Rect};
use crate::win::{Kind, Surface};

pub struct Popover {
    pub surf: Surface,
    /// Animated container: everything inside fades/slides together.
    pub root: Layer,
    bg: Layer,
    /// The card, in logical px relative to the window (window = card + shadow margin).
    pub card: Rect,
    pub scale: f32,
    open: bool,
    t: Animated,
    pub prev_foreground: isize,
    /// Index of the monitor/bar this is anchored to.
    pub bar: usize,
}

impl Popover {
    pub fn new(gpu: &Gpu, title: &str) -> windows::core::Result<Self> {
        let surf = Surface::create(gpu, title, Kind::Activating, [0, 0, 1, 1], 1.0)?;
        let root = child(gpu, &surf.target.root);
        root.set_group_opacity(true);
        let bg = child(gpu, &root);
        Ok(Self {
            surf,
            root,
            bg,
            card: Rect::default(),
            scale: 1.0,
            open: false,
            t: Animated::spring(0.0, durations::POPOVER),
            prev_foreground: 0,
            bar: 0,
        })
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Size and place the window under the top bar of `mon`, centred on `anchor_x`
    /// (physical screen px) but kept on screen; draw the card background.
    pub fn layout(
        &mut self,
        gpu: &Gpu,
        pal: &Palette,
        mon: &MonitorInfo,
        bar_bottom: i32,
        anchor_x: i32,
        w: f32,
        h: f32,
    ) {
        let s = mon.scale;
        self.scale = s;
        let margin = m::SHADOW_MARGIN;
        let win_w = w + margin * 2.0;
        let win_h = h + margin * 2.0;
        let (pw, ph) = ((win_w * s).ceil() as i32, (win_h * s).ceil() as i32);
        let gap = (m::POPOVER_GAP_BELOW_PANEL * s) as i32;
        let edge = (8.0 * s) as i32;
        let card_left = (anchor_x - (w * s / 2.0) as i32)
            .clamp(mon.rect[0] + edge, mon.rect[2] - edge - (w * s) as i32);
        let x = card_left - (margin * s) as i32;
        let y = bar_bottom + gap - (margin * s) as i32;
        self.surf.scale = s;
        self.surf.place([x, y, x + pw, y + ph]);
        self.card = Rect::new(margin, margin, w, h);
        let (card, border, shadow, bgc) =
            (self.card, pal.popover_border, pal.shadow, pal.popover_bg);
        let _ = self.bg.draw(gpu, pw as u32, ph as u32, s, |p| {
            p.soft_shadow(
                card.x,
                card.y,
                card.w,
                card.h,
                m::POPOVER_RADIUS,
                shadow,
                margin * 0.8,
            );
            p.fill_rrect(card.x, card.y, card.w, card.h, m::POPOVER_RADIUS, bgc);
            p.stroke_rrect(
                card.x,
                card.y,
                card.w,
                card.h,
                m::POPOVER_RADIUS,
                border,
                1.0,
            );
        });
        // (A click in the shadow margin counts as "outside" and closes the popover,
        // like GNOME's modal menus.)
        self.apply(0.0);
    }

    pub fn open(&mut self, prev_foreground: isize) -> bool {
        if !self.open {
            self.prev_foreground = prev_foreground;
        }
        self.open = true;
        if !self.surf.visible() {
            self.t.snap(0.0);
            self.apply(0.0);
        }
        self.surf.show(true);
        self.t.set_target(1.0)
    }

    pub fn close(&mut self) -> bool {
        if !self.open {
            return false;
        }
        self.open = false;
        self.t.set_target(0.0)
    }

    fn apply(&mut self, t: f32) {
        let s = self.scale;
        let slide = (1.0 - t) * -8.0 * s;
        let sc = 0.97 + 0.03 * t;
        self.root.set_opacity(t);
        self.root.set_offset_f(0.0, slide);
        let cx = self.card.cx() * s;
        self.root.set_scale(sc, sc, cx, self.card.y * s);
    }

    /// Returns true while animating. Hides the window when a close finishes.
    pub fn step(&mut self, dt: f32) -> bool {
        let moving = self.t.step(dt);
        let v = self.t.value().clamp(0.0, 1.0);
        self.apply(v);
        if !moving && !self.open && self.surf.visible() {
            // Give focus back only if we still have it (closed with Esc or an action);
            // if the user clicked another window, that window keeps focus.
            let ours =
                sivix_platform::sys::foreground() == sivix_platform::sys::raw(self.surf.hwnd);
            self.surf.hide();
            if ours
                && self.prev_foreground != 0
                && sivix_platform::sys::is_window(self.prev_foreground)
            {
                sivix_platform::sys::activate(self.prev_foreground);
            }
            self.prev_foreground = 0;
        }
        moving
    }

    /// Convert client px to logical coordinates relative to the card's top-left.
    pub fn to_card(&self, x: i32, y: i32) -> (f32, f32) {
        (
            x as f32 / self.scale - self.card.x,
            y as f32 / self.scale - self.card.y,
        )
    }
}
