//! The animation around an app window while it is dragged (chosen in setup).
//!
//! Windows draws other apps' pixels, so nothing here can bend or scale a foreign window.
//! Instead a small click-through overlay, just bigger than the window, draws *around* it:
//! a glow, afterimages, a springy outline or a ring. The overlay is moved along with the
//! window's real frame (`DWMWA_EXTENDED_FRAME_BOUNDS`) on a 16 ms timer while the drag
//! lasts, and fades out when the user lets go. It is never screen-sized, so it can't
//! cover the dock or the desktop clock or look like a fullscreen app to Windows.

use std::time::Instant;

use sivix_compositor::{Gpu, Layer};
use sivix_core::drag_fx::DragFx;
use sivix_platform::monitors::MonitorInfo;
use sivix_platform::sys;
use sivix_theme::motion::{Animated, Spring};
use sivix_theme::Color;

use crate::ui::child;
use crate::win::{Kind, Surface};

/// Logical px of room around the window for glows and shadows.
const PAD: f32 = 40.0;
/// Logical px the overlay extends past the window on every side (room for the trail).
const MARGIN: f32 = 150.0;
/// Windows 11's window corner radius, logical px.
const RADIUS: f32 = 8.0;
const GHOSTS: usize = 3;
const GHOST_DELAY: [f32; GHOSTS] = [0.10, 0.20, 0.30];
const GHOST_ALPHA: [f32; GHOSTS] = [1.0, 0.62, 0.34];
/// How long the pulse ring takes to expand and fade.
const PULSE_SECS: f32 = 0.45;
/// How far the pulse ring travels outward, logical px.
const PULSE_TRAVEL: f32 = 22.0;
/// A drag that has not moved for this many ticks while the button is up has ended.
const STILL_TICKS: u32 = 45;

struct Run {
    hwnd: isize,
    fx: DragFx,
    color: Color,
    scale: f32,
    /// Window frame, physical screen px.
    rect: [i32; 4],
    /// Size the layers were last drawn for.
    drawn: (i32, i32),
    fade: Animated,
    ending: bool,
    /// Seconds since the drag began.
    t: f32,
    /// (seconds, x, y) recent window positions, for the ghost trail.
    hist: Vec<(f32, i32, i32)>,
    still: u32,
    /// Jelly: displacement (px) and velocity of the outline relative to the window.
    jx: (f32, f32),
    jy: (f32, f32),
    last: Instant,
}

pub struct DragFxCtl {
    surf: Option<Surface>,
    layers: Vec<Layer>,
    /// Screen position of the overlay's top-left corner.
    origin: (i32, i32),
    run: Option<Run>,
    logged: bool,
}

impl DragFxCtl {
    pub fn new() -> Self {
        Self {
            surf: None,
            layers: Vec::new(),
            origin: (0, 0),
            run: None,
            logged: false,
        }
    }

    fn ensure_surface(&mut self, gpu: &Gpu) -> bool {
        if self.surf.is_some() {
            return true;
        }
        let first = [0, 0, 300, 200];
        match Surface::create(gpu, "Sivix OS Drag Effect", Kind::ClickThrough, first, 1.0) {
            Ok(s) => {
                // Ghosts 0..3, then the main layer, then the pulse floor.
                for _ in 0..GHOSTS + 2 {
                    let mut l = child(gpu, &s.target.root);
                    l.set_opacity(0.0);
                    self.layers.push(l);
                }
                self.surf = Some(s);
                true
            }
            Err(e) => {
                sivix_core::log::line(&format!("drag effect overlay failed: {e}"));
                false
            }
        }
    }

    /// A window drag started. Returns true when the effect is running (the caller then
    /// drives `tick` on a timer).
    pub fn begin(
        &mut self,
        gpu: &Gpu,
        hwnd: isize,
        fx: DragFx,
        color: Color,
        monitors: &[MonitorInfo],
    ) -> bool {
        if fx == DragFx::Off || hwnd == 0 {
            return false;
        }
        let Some(rect) = sys::window_frame_rect(hwnd) else {
            return false;
        };
        let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
        if w < 120 || h < 60 {
            return false;
        }
        if !self.ensure_surface(gpu) {
            return false;
        }
        let (cx, cy) = ((rect[0] + rect[2]) / 2, (rect[1] + rect[3]) / 2);
        let scale = monitors
            .iter()
            .find(|m| cx >= m.rect[0] && cx < m.rect[2] && cy >= m.rect[1] && cy < m.rect[3])
            .or(monitors.first())
            .map_or(1.0, |m| m.scale);
        let mut run = Run {
            hwnd,
            fx,
            color,
            scale,
            rect,
            drawn: (0, 0),
            fade: Animated::ease(0.0, 160.0),
            ending: false,
            t: 0.0,
            hist: vec![(0.0, rect[0], rect[1])],
            still: 0,
            jx: (0.0, 0.0),
            jy: (0.0, 0.0),
            last: Instant::now(),
        };
        run.fade.set_target(1.0);
        self.run = Some(run);
        if !self.logged {
            self.logged = true;
            sivix_core::log::line(&format!(
                "drag effect {:?}: first drag, window {}",
                fx,
                sys::describe_window(hwnd)
            ));
        }
        self.redraw(gpu);
        self.place(gpu);
        if let Some(s) = &self.surf {
            s.show(false);
        }
        true
    }

    /// The user let go: fade out (the timer keeps calling `tick` until it is done).
    pub fn end(&mut self) {
        if let Some(r) = &mut self.run {
            r.ending = true;
            r.fade.set_target(0.0);
        }
    }

    /// Advance one step. Returns false once the effect is over and the overlay is hidden.
    pub fn tick(&mut self, gpu: &Gpu) -> bool {
        let Some(run) = &mut self.run else {
            return false;
        };
        let now = Instant::now();
        let dt = now.duration_since(run.last).as_secs_f32().clamp(0.001, 0.1);
        run.last = now;
        run.t += dt;
        if !run.ending {
            match sys::window_frame_rect(run.hwnd) {
                Some(r) => {
                    let moved = (r[0] - run.rect[0], r[1] - run.rect[1]);
                    if moved == (0, 0) && r == run.rect {
                        run.still += 1;
                    } else {
                        run.still = 0;
                    }
                    // The outline stays where it was while the window moves away, then
                    // springs back.
                    run.jx.0 -= moved.0 as f32;
                    run.jy.0 -= moved.1 as f32;
                    run.rect = r;
                }
                None => {
                    run.ending = true;
                    run.fade.set_target(0.0);
                }
            }
            // A missed MOVESIZEEND must not leave the glow on for ever.
            if run.still > STILL_TICKS && !sys::left_button_down() {
                run.ending = true;
                run.fade.set_target(0.0);
            }
        }
        run.fade.step(dt);
        let (x, y) = (run.rect[0], run.rect[1]);
        run.hist.push((run.t, x, y));
        let keep_from = run.t - 0.6;
        run.hist.retain(|&(t, _, _)| t >= keep_from);
        if run.fx == DragFx::Jelly {
            let sp = Spring {
                omega: 19.0,
                zeta: 0.30,
            };
            let max = 110.0;
            run.jx.0 = run.jx.0.clamp(-max, max);
            run.jy.0 = run.jy.0.clamp(-max, max);
            run.jx = sp.step(run.jx.0, run.jx.1, dt);
            run.jy = sp.step(run.jy.0, run.jy.1, dt);
        }
        let done = run.ending && run.fade.value() < 0.01 && !run.fade.is_moving();
        let size = (run.rect[2] - run.rect[0], run.rect[3] - run.rect[1]);
        let resized = size != run.drawn;
        if done {
            self.finish();
            return false;
        }
        if resized {
            self.redraw(gpu);
        }
        self.place(gpu);
        true
    }

    fn finish(&mut self) {
        self.run = None;
        for l in &mut self.layers {
            l.set_opacity(0.0);
        }
        if let Some(s) = &self.surf {
            s.hide();
        }
    }

    /// Draws the layers' pixels for the current window size.
    fn redraw(&mut self, gpu: &Gpu) {
        let Some(run) = &mut self.run else { return };
        let s = run.scale;
        let (w, h) = (run.rect[2] - run.rect[0], run.rect[3] - run.rect[1]);
        run.drawn = (w, h);
        let (wl, hl) = (w as f32 / s, h as f32 / s);
        let c = run.color;
        let pad_px = (PAD * s).round() as i32;
        let (lw, lh) = ((w + 2 * pad_px) as u32, (h + 2 * pad_px) as u32);
        match run.fx {
            DragFx::Lift => {
                let _ = self.layers[GHOSTS].draw(gpu, lw, lh, s, |p| {
                    // Shadow first (deeper underneath), then a soft accent glow, then a
                    // hairline edge. All of it sits outside the window's own pixels.
                    halo(p, wl, hl, Color::BLACK, 28.0, 28, 0.20, 2.0, 0.3);
                    halo(p, wl, hl, c, 18.0, 18, 0.34, 2.4, 0.0);
                    line(p, wl, hl, c.with_alpha(0.55), 1.5);
                });
            }
            DragFx::Jelly => {
                let _ = self.layers[GHOSTS].draw(gpu, lw, lh, s, |p| {
                    halo(p, wl, hl, c, 12.0, 12, 0.30, 2.2, 0.0);
                    line(p, wl, hl, c.with_alpha(0.75), 1.8);
                });
            }
            DragFx::Pulse => {
                let _ = self.layers[GHOSTS].draw(gpu, lw, lh, s, |p| {
                    halo(p, wl, hl, c, 8.0, 8, 0.30, 2.0, 0.0);
                    line(p, wl, hl, c.with_alpha(0.9), 2.0);
                });
                // The floor glow: a stack of capsules, brightest in the middle.
                let fw = wl * 0.86;
                let (fwp, fhp) = ((fw * s).ceil() as u32, (40.0 * s).ceil() as u32);
                let _ = self.layers[GHOSTS + 1].draw(gpu, fwp, fhp, s, |p| {
                    for i in 0..10 {
                        let t = i as f32 / 10.0;
                        let hh = 34.0 - t * 30.0;
                        let inset = t * fw * 0.30;
                        p.fill_rrect(inset, 0.0, fw - 2.0 * inset, hh, hh / 2.0, c.with_alpha(0.085));
                    }
                });
            }
            DragFx::Ghost => {
                for k in 0..GHOSTS {
                    let _ = self.layers[k].draw(gpu, w as u32, h as u32, s, |p| {
                        p.fill_rrect(0.0, 0.0, wl, hl, RADIUS, c.with_alpha(0.10));
                        p.stroke_rrect(0.0, 0.0, wl, hl, RADIUS, c.with_alpha(0.8), 1.5);
                    });
                }
            }
            DragFx::Off => {}
        }
    }

    /// Moves the overlay with the window, then positions, scales and fades the layers.
    fn place(&mut self, _gpu: &Gpu) {
        let Some(run) = &self.run else { return };
        let s = run.scale;
        let (w, h) = (
            (run.rect[2] - run.rect[0]) as f32,
            (run.rect[3] - run.rect[1]) as f32,
        );
        let m = (MARGIN * s).round() as i32;
        let ov = [
            run.rect[0] - m,
            run.rect[1] - m,
            run.rect[2] + m,
            run.rect[3] + m,
        ];
        self.origin = (ov[0], ov[1]);
        if let Some(surf) = &mut self.surf {
            if surf.rect != ov {
                surf.place(ov);
            }
        }
        // The window sits at (m, m) inside the overlay.
        let (x, y) = (m as f32, m as f32);
        let (ox, oy) = (self.origin.0 as f32, self.origin.1 as f32);
        let pad_px = (PAD * s).round();
        let fade = run.fade.value().clamp(0.0, 1.0);
        let (lw, lh) = (w + 2.0 * pad_px, h + 2.0 * pad_px);
        match run.fx {
            DragFx::Lift => {
                let l = &mut self.layers[GHOSTS];
                l.set_offset_f(x - pad_px, y - pad_px);
                l.set_opacity(fade);
            }
            DragFx::Jelly => {
                let stretch_x = 1.0 + (run.jx.0.abs() / w * 0.8).min(0.06);
                let stretch_y = 1.0 + (run.jy.0.abs() / h * 0.8).min(0.06);
                let l = &mut self.layers[GHOSTS];
                l.set_scale(stretch_x, stretch_y, lw / 2.0, lh / 2.0);
                l.set_offset_f(x - pad_px + run.jx.0, y - pad_px + run.jy.0);
                l.set_opacity(fade);
            }
            DragFx::Pulse => {
                let p = (run.t / PULSE_SECS).clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - p).powi(3);
                let grow = PULSE_TRAVEL * s * ease;
                let ring = &mut self.layers[GHOSTS];
                ring.set_scale(
                    (w + 2.0 * grow) / w,
                    (h + 2.0 * grow) / h,
                    lw / 2.0,
                    lh / 2.0,
                );
                ring.set_offset_f(x - pad_px, y - pad_px);
                ring.set_opacity((1.0 - p).powi(2) * if run.ending { fade } else { 1.0 });
                let fw = w * 0.86;
                let floor = &mut self.layers[GHOSTS + 1];
                floor.set_offset_f(x + (w - fw) / 2.0, y + h - 2.0 * s);
                floor.set_opacity(fade);
            }
            DragFx::Ghost => {
                for k in 0..GHOSTS {
                    let want = run.t - GHOST_DELAY[k];
                    let &(_, gx, gy) = run
                        .hist
                        .iter()
                        .rev()
                        .find(|&&(t, _, _)| t <= want)
                        .unwrap_or(&run.hist[0]);
                    let dist = (((gx - run.rect[0]) as f32).powi(2)
                        + ((gy - run.rect[1]) as f32).powi(2))
                    .sqrt();
                    // Afterimages only show once they have fallen behind, so a window
                    // you are holding still isn't tinted.
                    let strength = (dist / (40.0 * s)).min(1.0);
                    let l = &mut self.layers[k];
                    l.set_offset_f(gx as f32 - ox, gy as f32 - oy);
                    l.set_opacity(GHOST_ALPHA[k] * strength * fade);
                }
            }
            DragFx::Off => {}
        }
    }
}

/// A soft halo just outside the window edge: `n` thin rings out to `extent` logical px,
/// fading by `power`. `sag` lets the rings hang lower than they reach upward (a shadow).
fn halo(p: &mut sivix_compositor::Painter, wl: f32, hl: f32, c: Color, extent: f32, n: usize, peak: f32, power: f32, sag: f32) {
    let step = extent / n as f32;
    for i in (0..n).rev() {
        let o = (i as f32 + 1.0) * step;
        let a = peak * (1.0 - i as f32 / n as f32).powf(power);
        p.stroke_rrect(
            PAD - o,
            PAD - o,
            wl + 2.0 * o,
            hl + 2.0 * o + o * sag,
            RADIUS + o,
            c.with_alpha(a),
            step * 1.35,
        );
    }
}

/// A thin line hugging the outside of the window edge.
fn line(p: &mut sivix_compositor::Painter, wl: f32, hl: f32, c: Color, width: f32) {
    p.stroke_rrect(
        PAD - width,
        PAD - width,
        wl + 2.0 * width,
        hl + 2.0 * width,
        RADIUS + width,
        c,
        width,
    );
}
