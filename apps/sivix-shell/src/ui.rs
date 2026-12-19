//! Small building blocks shared by the bar, popovers and Dash.

use sivix_compositor::{Gpu, Layer};
use sivix_theme::motion::{durations, Animated};
use sivix_theme::Color;

/// A rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    /// Physical pixel size of this rect's box at `scale`.
    pub fn px_size(&self, scale: f32) -> (u32, u32) {
        (
            (self.w * scale).ceil() as u32,
            (self.h * scale).ceil() as u32,
        )
    }
}

/// A shape whose opacity animates (hover/pressed highlight, "on" state of a toggle).
/// Its pixels are drawn once; hovering only animates opacity.
pub struct Fade {
    pub layer: Layer,
    pub anim: Animated,
}

impl Fade {
    pub fn new(gpu: &Gpu, parent: &Layer, ms: f32) -> Self {
        let mut layer = Layer::new(gpu).expect("visual");
        let _ = parent.add(&layer);
        layer.set_opacity(0.0);
        Self {
            layer,
            anim: Animated::ease(0.0, ms),
        }
    }

    pub fn hover(gpu: &Gpu, parent: &Layer) -> Self {
        Self::new(gpu, parent, durations::HOVER)
    }

    /// Draw a rounded rectangle filling `r` (placed at r.x, r.y in the parent).
    pub fn draw_rrect(&mut self, gpu: &Gpu, r: Rect, radius: f32, c: Color, scale: f32) {
        let (w, h) = r.px_size(scale);
        let _ = self.layer.draw(gpu, w, h, scale, |p| {
            p.fill_rrect(0.0, 0.0, r.w, r.h, radius, c)
        });
        self.layer.set_offset(r.x * scale, r.y * scale);
    }

    /// Returns true if this started an animation.
    pub fn set(&mut self, target: f32) -> bool {
        self.anim.set_target(target)
    }

    pub fn snap(&mut self, v: f32) {
        self.anim.snap(v);
        self.layer.set_opacity(v);
    }

    pub fn step(&mut self, dt: f32) -> bool {
        let moving = self.anim.step(dt);
        self.layer.set_opacity(self.anim.value());
        moving
    }
}

/// Adds a fresh child layer to `parent`.
pub fn child(gpu: &Gpu, parent: &Layer) -> Layer {
    let l = Layer::new(gpu).expect("visual");
    let _ = parent.add(&l);
    l
}
