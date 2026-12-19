//! Setup's "Want desktop widgets?" animation: a coverflow of four sample desktops, one
//! per widget look. The front one is large; its neighbours peek out at the sides and
//! the one behind it waits its turn. Every 3 s the row moves one place. The look's name
//! and four dots change underneath.
//!
//! The cards are drawn once; each frame only moves, scales and fades them (property
//! writes on the compositor), so it costs next to nothing.

use sivix_compositor::{Align, Gpu, Layer, Weight};
use sivix_core::widgets::WidgetStyle;
use sivix_theme::Color;

use crate::ui::child;
use crate::widgets_paint::paint_desktop;

pub const CARD_W: f32 = 480.0;
pub const CARD_H: f32 = 300.0;
/// Seconds each look stays in front.
const HOLD: f32 = 3.0;
/// Share of each step spent moving.
const MOVE: f32 = 0.22;
/// Half the front card, a 16 px gap, then half a neighbour at half size: the sides sit
/// beside the front card, never under it.
const SIDE: f32 = 376.0;
const SIDE_SCALE: f32 = 0.5;
const SIDE_OPACITY: f32 = 0.75;

pub struct Carousel {
    stage: Layer,
    cards: [Layer; 4],
    name: Layer,
    dots: Layer,
    t: f32,
    front: usize,
    order: [usize; 4],
    s: f32,
    /// Window-relative logical px of the page's origin (the setup frame's corner).
    origin: (f32, f32),
    /// Logical top of the cards, and of the name and dots, inside the frame.
    top: f32,
    frame_w: f32,
    red: Color,
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Carousel {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gpu: &Gpu,
        parent: &Layer,
        s: f32,
        origin: (f32, f32),
        frame_w: f32,
        top: f32,
        red: Color,
    ) -> Self {
        let stage = child(gpu, parent);
        let (pw, ph) = ((CARD_W * s).ceil() as u32, (CARD_H * s).ceil() as u32);
        let k = CARD_W / 1280.0;
        let cards = std::array::from_fn(|i| {
            let mut l = child(gpu, &stage);
            let st = WidgetStyle::ALL[i];
            let _ = l.draw(gpu, pw, ph, s * k, |p| paint_desktop(p, st));
            l.set_clip(gpu, [0.0, 0.0, pw as f32, ph as f32], 18.0 * s);
            l
        });
        let name = child(gpu, parent);
        let dots = child(gpu, parent);
        let mut c = Self {
            stage,
            cards,
            name,
            dots,
            t: 0.0,
            front: usize::MAX,
            order: [9; 4],
            s,
            origin,
            top,
            frame_w,
            red,
        };
        c.step(gpu, 0.0);
        c
    }

    fn draw_labels(&mut self, gpu: &Gpu, front: usize) {
        let s = self.s;
        let st = WidgetStyle::ALL[front];
        let (nw, nh) = (520.0, 62.0);
        let _ = self
            .name
            .draw(gpu, (nw * s).ceil() as u32, (nh * s).ceil() as u32, s, |p| {
                p.text(st.name(), 0.0, 0.0, nw, 32.0, 22.0, Weight::Bold, Align::Center, Color::WHITE);
                p.text(
                    st.blurb(),
                    0.0,
                    32.0,
                    nw,
                    24.0,
                    14.0,
                    Weight::Regular,
                    Align::Center,
                    Color::WHITE.with_alpha(0.62),
                );
            });
        self.name.set_offset_f(
            (self.origin.0 + (self.frame_w - nw) / 2.0) * s,
            (self.origin.1 + self.top + CARD_H + 16.0) * s,
        );
        let (dw, dh) = (80.0, 10.0);
        let red = self.red;
        let _ = self
            .dots
            .draw(gpu, (dw * s).ceil() as u32, (dh * s).ceil() as u32, s, |p| {
                for i in 0..4 {
                    let x = 4.0 + i as f32 * 20.0;
                    if i == front {
                        p.fill_rrect(x - 4.0, 1.0, 16.0, 8.0, 4.0, red);
                    } else {
                        p.fill_circle(x + 4.0, 5.0, 3.5, Color::WHITE.with_alpha(0.28));
                    }
                }
            });
        self.dots.set_offset_f(
            (self.origin.0 + (self.frame_w - dw) / 2.0) * s,
            (self.origin.1 + self.top + CARD_H + 16.0 + 70.0) * s,
        );
    }

    /// Advance by `dt` seconds and place the cards.
    pub fn step(&mut self, gpu: &Gpu, dt: f32) {
        self.t += dt;
        let u = self.t / HOLD;
        let whole = u.floor();
        // Hold, then glide to the next place.
        let eased = whole + smooth((u - whole - (1.0 - MOVE)) / MOVE);
        let s = self.s;
        let mut dist = [0.0f32; 4];
        for (i, card) in self.cards.iter_mut().enumerate() {
            let rel = (i as f32 - eased).rem_euclid(4.0);
            let r = if rel > 2.0 { rel - 4.0 } else { rel };
            let a = r.abs();
            dist[i] = a;
            let (x, sc, op) = if a <= 1.0 {
                (
                    r * SIDE,
                    1.0 - (1.0 - SIDE_SCALE) * a,
                    1.0 - (1.0 - SIDE_OPACITY) * a,
                )
            } else {
                // Heading round the back: shrink toward the middle and fade out.
                let k = (2.0 - a).max(0.0);
                (r.signum() * SIDE * k, 0.35 + (SIDE_SCALE - 0.35) * k, SIDE_OPACITY * k)
            };
            let (pw, ph) = (CARD_W * s, CARD_H * s);
            card.set_offset_f(
                (self.origin.0 + (self.frame_w - CARD_W) / 2.0 + x) * s,
                (self.origin.1 + self.top) * s,
            );
            card.set_scale(sc, sc, pw / 2.0, ph / 2.0);
            card.set_opacity(op);
        }
        // The nearest card must be on top: put them back in order when it changes.
        let mut order = [0usize, 1, 2, 3];
        order.sort_by(|a, b| dist[*a].partial_cmp(&dist[*b]).unwrap_or(std::cmp::Ordering::Equal));
        if order != self.order {
            self.order = order;
            for c in &self.cards {
                let _ = self.stage.remove(c);
            }
            // DirectComposition puts each added visual on top of the others, so the
            // farthest goes in first and the front card last.
            for i in order.into_iter().rev() {
                let _ = self.stage.add(&self.cards[i]);
            }
        }
        let front = (eased.round() as i64).rem_euclid(4) as usize;
        if front != self.front {
            self.front = front;
            self.draw_labels(gpu, front);
        }
    }
}
