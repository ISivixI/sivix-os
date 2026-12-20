//! The animation of an app window while it is dragged (chosen in setup).
//!
//! Windows draws other apps' pixels, so their real window can't be bent or scaled. What
//! we can do is show a *live copy* of it (a DWM thumbnail, the same thing Alt+Tab uses)
//! in a click-through window on top, and animate that copy: it lifts and grows, leaves
//! fading copies behind, stretches and wobbles, or pops. The copy always covers the real
//! window, so what you see is the window itself moving. A soft shadow and, for Pulse, a
//! ring and underglow are drawn with DirectComposition in a second window just below.
//! Resizing a window (also a "move/size" drag) is left alone.

use std::time::Instant;

use sivix_compositor::{Gpu, Layer};
use sivix_core::drag_fx::DragFx;
use sivix_platform::monitors::MonitorInfo;
use sivix_platform::sys;
use sivix_theme::motion::{Animated, Spring};
use sivix_theme::Color;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use crate::ui::child;
use crate::win::{CopyHost, Kind, Surface};

/// Logical px of room around the window for the shadow.
const PAD: f32 = 44.0;
const RADIUS: f32 = 8.0;
const GHOSTS: usize = 3;
const GHOST_DELAY: [f32; GHOSTS] = [0.30, 0.20, 0.10];
const GHOST_ALPHA: [f32; GHOSTS] = [0.22, 0.36, 0.52];
const LIFT_SCALE: f32 = 0.035;
const PULSE_SECS: f32 = 0.45;
const STILL_TICKS: u32 = 45;

struct Run {
    hwnd: isize,
    fx: DragFx,
    color: Color,
    scale: f32,
    /// Visible window frame, physical screen px.
    rect: [i32; 4],
    start_size: (i32, i32),
    /// Where the visible frame sits inside the window's full rect (for the copy's source).
    src: RECT,
    k: Animated,
    ending: bool,
    t: f32,
    hist: Vec<(f32, i32, i32)>,
    still: u32,
    jx: (f32, f32),
    jy: (f32, f32),
    last: Instant,
    /// Margins (physical px) of the copy window and the shadow window around the
    /// window; both are sized once per drag and only moved after that.
    host_m: i32,
    fx_m: i32,
}

struct Copies {
    host: CopyHost,
    /// Ghosts (oldest first) then the main copy, so the main one is drawn on top.
    thumbs: Vec<isize>,
}

pub struct DragFxCtl {
    fx_surf: Option<Surface>,
    /// 0 = shadow, 1 = ring, 2 = floor glow.
    layers: Vec<Layer>,
    copies: Option<Copies>,
    run: Option<Run>,
    logged: bool,
}

fn source_rect(hwnd: isize, frame: [i32; 4]) -> RECT {
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(sys::hwnd(hwnd), &mut wr);
    }
    RECT {
        left: frame[0] - wr.left,
        top: frame[1] - wr.top,
        right: frame[2] - wr.left,
        bottom: frame[3] - wr.top,
    }
}

impl DragFxCtl {
    pub fn new() -> Self {
        Self { fx_surf: None, layers: Vec::new(), copies: None, run: None, logged: false }
    }

    fn ensure_windows(&mut self, gpu: &Gpu) -> bool {
        if self.fx_surf.is_none() {
            match Surface::create(gpu, "Sivix OS Drag Effect", Kind::ClickThrough, [0, 0, 300, 200], 1.0) {
                Ok(s) => {
                    for _ in 0..3 {
                        let mut l = child(gpu, &s.target.root);
                        l.set_opacity(0.0);
                        self.layers.push(l);
                    }
                    self.fx_surf = Some(s);
                }
                Err(e) => {
                    sivix_core::log::line(&format!("drag effect: overlay failed: {e}"));
                    return false;
                }
            }
        }
        if self.copies.is_none() {
            match CopyHost::create("Sivix OS Drag Copy") {
                Ok(host) => self.copies = Some(Copies { host, thumbs: Vec::new() }),
                Err(e) => {
                    sivix_core::log::line(&format!("drag effect: copy window failed: {e}"));
                    return false;
                }
            }
        }
        true
    }

    fn release_thumbs(&mut self) {
        if let Some(c) = &mut self.copies {
            for t in c.thumbs.drain(..) {
                unsafe {
                    let _ = DwmUnregisterThumbnail(t);
                }
            }
        }
    }

    /// Registers live copies of `hwnd`: ghosts (for the trail) and the main copy last.
    fn register_thumbs(&mut self, hwnd: isize, n_ghosts: usize) -> bool {
        self.release_thumbs();
        let Some(c) = &mut self.copies else { return false };
        for _ in 0..=n_ghosts {
            match unsafe { DwmRegisterThumbnail(c.host.hwnd, HWND(hwnd as *mut _)) } {
                Ok(t) => c.thumbs.push(t),
                Err(e) => {
                    sivix_core::log::line(&format!("drag effect: live copy refused: {e}"));
                    break;
                }
            }
        }
        if c.thumbs.len() != n_ghosts + 1 {
            for t in c.thumbs.drain(..) {
                unsafe {
                    let _ = DwmUnregisterThumbnail(t);
                }
            }
            return false;
        }
        true
    }

    pub fn begin(&mut self, gpu: &Gpu, hwnd: isize, fx: DragFx, color: Color, monitors: &[MonitorInfo]) -> bool {
        if fx == DragFx::Off || hwnd == 0 {
            return false;
        }
        self.finish();
        let Some(rect) = sys::window_frame_rect(hwnd) else { return false };
        let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
        if w < 120 || h < 60 || !self.ensure_windows(gpu) {
            return false;
        }
        let ghosts = if fx == DragFx::Ghost { GHOSTS } else { 0 };
        if !self.register_thumbs(hwnd, ghosts) {
            return false;
        }
        let (cx, cy) = ((rect[0] + rect[2]) / 2, (rect[1] + rect[3]) / 2);
        let scale = monitors
            .iter()
            .find(|m| cx >= m.rect[0] && cx < m.rect[2] && cy >= m.rect[1] && cy < m.rect[3])
            .or(monitors.first())
            .map_or(1.0, |m| m.scale);
        let mut k = Animated::ease(0.0, 170.0);
        k.set_target(1.0);
        self.run = Some(Run {
            hwnd,
            fx,
            color,
            scale,
            rect,
            start_size: (w, h),
            src: source_rect(hwnd, rect),
            k,
            ending: false,
            t: 0.0,
            hist: vec![(0.0, rect[0], rect[1])],
            still: 0,
            jx: (0.0, 0.0),
            jy: (0.0, 0.0),
            last: Instant::now(),
            host_m: match fx {
                DragFx::Ghost => (380.0 * scale).round() as i32,
                DragFx::Jelly => (w.max(h) as f32 * 0.3).round() as i32 + 16,
                _ => (140.0 * scale).round() as i32,
            },
            fx_m: match fx {
                DragFx::Jelly => (w.max(h) as f32 * 0.3).round() as i32 + (PAD * scale).round() as i32 + 16,
                _ => ((PAD + 130.0) * scale).round() as i32,
            },
        });
        if !self.logged {
            self.logged = true;
            sivix_core::log::line(&format!("drag effect {fx:?}: live copy of {}", sys::describe_window(hwnd)));
        }
        self.draw_layers(gpu);
        let (hm, fm) = self.run.as_ref().map_or((0, 0), |r| (r.host_m, r.fx_m));
        if let Some(s) = &mut self.fx_surf {
            s.place([rect[0] - fm, rect[1] - fm, rect[2] + fm, rect[3] + fm]);
            s.show(false);
        }
        if let Some(c) = &mut self.copies {
            c.host.place([rect[0] - hm, rect[1] - hm, rect[2] + hm, rect[3] + hm], None);
        }
        self.apply();
        if let Some(c) = &self.copies {
            c.host.show();
        }
        true
    }

    pub fn active(&self) -> bool {
        self.run.is_some()
    }

    pub fn end(&mut self) {
        if let Some(r) = &mut self.run {
            r.ending = true;
            r.k.set_target(0.0);
        }
    }

    /// The dragged window moved (location event): follow it at once.
    pub fn moved(&mut self, hwnd: isize) {
        let follow = self.run.as_ref().is_some_and(|r| r.hwnd == hwnd && !r.ending);
        if follow && self.read_rect() {
            self.apply();
        }
    }

    /// Reads the window's frame. Returns false when the effect was cancelled (window gone
    /// or being resized rather than moved).
    fn read_rect(&mut self) -> bool {
        let Some(run) = &mut self.run else { return false };
        match sys::window_frame_rect(run.hwnd) {
            Some(r) => {
                if (r[2] - r[0], r[3] - r[1]) != run.start_size {
                    // A resize, or a maximized window being restored: no effect.
                    self.finish();
                    return false;
                }
                let moved = (r[0] - run.rect[0], r[1] - run.rect[1]);
                if moved != (0, 0) {
                    run.still = 0;
                    run.jx.0 -= moved.0 as f32 * 1.6;
                    run.jy.0 -= moved.1 as f32 * 1.6;
                }
                run.rect = r;
                true
            }
            None => {
                self.finish();
                false
            }
        }
    }

    pub fn tick(&mut self, _gpu: &Gpu) -> bool {
        let Some(run) = &mut self.run else { return false };
        let now = Instant::now();
        let dt = now.duration_since(run.last).as_secs_f32().clamp(0.001, 0.1);
        run.last = now;
        run.t += dt;
        let ending = run.ending;
        let before = run.rect;
        if !ending {
            if !self.read_rect() {
                return false;
            }
            let Some(run) = &mut self.run else { return false };
            if run.rect == before {
                run.still += 1;
            }
            if run.still > STILL_TICKS && !sys::left_button_down() {
                run.ending = true;
                run.k.set_target(0.0);
            }
        }
        let Some(run) = &mut self.run else { return false };
        run.k.step(dt);
        run.hist.push((run.t, run.rect[0], run.rect[1]));
        let keep = run.t - 0.6;
        run.hist.retain(|&(t, _, _)| t >= keep);
        if run.fx == DragFx::Jelly {
            // "Long drift": a big, slow trail while held that melts back with no bounce.
            let sp = if run.ending { Spring { omega: 10.0, zeta: 1.0 } } else { Spring { omega: 9.0, zeta: 0.8 } };
            let (w, h) = ((run.rect[2] - run.rect[0]) as f32, (run.rect[3] - run.rect[1]) as f32);
            let (mx, my) = (w * 0.3, h * 0.3);
            run.jx.0 = run.jx.0.clamp(-mx, mx);
            run.jy.0 = run.jy.0.clamp(-my, my);
            run.jx = sp.step(run.jx.0, run.jx.1, dt);
            run.jy = sp.step(run.jy.0, run.jy.1, dt);
        }
        let settled = run.fx != DragFx::Jelly || (run.jx.0.abs() < 0.5 && run.jy.0.abs() < 0.5 && run.jx.1.abs() < 5.0 && run.jy.1.abs() < 5.0);
        let ghosts_gone = run.fx != DragFx::Ghost || run.hist.iter().all(|&(_, x, y)| x == run.rect[0] && y == run.rect[1]);
        if run.ending && run.k.value() < 0.01 && !run.k.is_moving() && settled && ghosts_gone {
            self.finish();
            return false;
        }
        self.apply();
        true
    }

    fn finish(&mut self) {
        self.run = None;
        self.release_thumbs();
        for l in &mut self.layers {
            l.set_opacity(0.0);
        }
        if let Some(s) = &self.fx_surf {
            s.hide();
        }
        if let Some(c) = &self.copies {
            c.host.hide();
        }
    }

    /// Shadow, ring and floor pixels for the window's size (drawn once per drag).
    fn draw_layers(&mut self, gpu: &Gpu) {
        let Some(run) = &self.run else { return };
        let s = run.scale;
        let (w, h) = (run.rect[2] - run.rect[0], run.rect[3] - run.rect[1]);
        let (wl, hl) = (w as f32 / s, h as f32 / s);
        let pad = (PAD * s).round() as i32;
        let (lw, lh) = ((w + 2 * pad) as u32, (h + 2 * pad) as u32);
        let c = run.color;
        let _ = self.layers[0].draw(gpu, lw, lh, s, |p| {
            // A soft drop shadow, deeper below than above.
            for i in (0..22).rev() {
                let o = (i as f32 + 1.0) * 1.8;
                let a = 0.11 * (1.0 - i as f32 / 22.0).powf(2.2);
                p.fill_rrect(PAD - o, PAD - o + o * 0.45, wl + 2.0 * o, hl + 2.0 * o, RADIUS + o, Color::BLACK.with_alpha(a));
            }
        });
        if run.fx == DragFx::Pulse {
            let _ = self.layers[1].draw(gpu, lw, lh, s, |p| {
                for i in 0..6 {
                    let o = i as f32 * 2.0;
                    let a = 0.32 * (1.0 - i as f32 / 6.0);
                    p.stroke_rrect(PAD - 4.0 - o, PAD - 4.0 - o, wl + 8.0 + 2.0 * o, hl + 8.0 + 2.0 * o, RADIUS + 4.0 + o, c.with_alpha(a), 2.2);
                }
            });
            let fw = wl * 0.8;
            let _ = self.layers[2].draw(gpu, (fw * s).ceil() as u32, (44.0 * s).ceil() as u32, s, |p| {
                for i in 0..10 {
                    let t = i as f32 / 10.0;
                    let hh = 40.0 - t * 34.0;
                    let inset = t * fw * 0.3;
                    p.fill_rrect(inset, 0.0, fw - 2.0 * inset, hh, hh / 2.0, c.with_alpha(0.07));
                }
            });
        }
    }

    /// Positions both windows, the copies and the layers for the current state.
    fn apply(&mut self) {
        let Some(run) = &self.run else { return };
        let r = run.rect;
        let s = run.scale;
        let k = run.k.value().clamp(0.0, 1.0);
        let (w, h) = ((r[2] - r[0]) as f32, (r[3] - r[1]) as f32);
        let (cx, cy) = (r[0] as f32 + w / 2.0, r[1] as f32 + h / 2.0);

        // Where the main copy goes, in screen px.
        let grow = |f: f32| [cx - w * f / 2.0, cy - h * f / 2.0, cx + w * f / 2.0, cy + h * f / 2.0];
        let main: [f32; 4] = match run.fx {
            DragFx::Lift => grow(1.0 + LIFT_SCALE * k),
            DragFx::Pulse => {
                let p = (run.t / PULSE_SECS).clamp(0.0, 1.0);
                let pop = if run.t < 0.16 { 0.05 * (run.t / 0.16).sqrt() } else { 0.02 + 0.03 * (1.0 - (p - 0.35).max(0.0) / 0.65) };
                grow(1.0 + pop * k)
            }
            DragFx::Jelly => {
                // The copy stretches toward the side it lags on, so it always covers the
                // real window; overshooting the other way is the wobble.
                let (dx, dy) = (run.jx.0, run.jy.0);
                [r[0] as f32 + dx.min(0.0), r[1] as f32 + dy.min(0.0), r[2] as f32 + dx.max(0.0), r[3] as f32 + dy.max(0.0)]
            }
            _ => [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32],
        };
        let mut ghost_rects: Vec<([f32; 4], u8)> = Vec::new();
        if run.fx == DragFx::Ghost {
            for i in 0..GHOSTS {
                let want = run.t - GHOST_DELAY[i];
                let &(_, gx, gy) = run.hist.iter().rev().find(|&&(t, _, _)| t <= want).unwrap_or(&run.hist[0]);
                let dist = (((gx - r[0]) as f32).powi(2) + ((gy - r[1]) as f32).powi(2)).sqrt();
                let strength = (dist / (30.0 * s)).min(1.0);
                let a = (GHOST_ALPHA[i] * strength * 255.0).round() as u8;
                ghost_rects.push(([gx as f32, gy as f32, gx as f32 + w, gy as f32 + h], a));
            }
        }

        // Both windows keep their size for the whole drag and just follow the window.
        let pad = (PAD * s).round();
        let (hm, fm) = (run.host_m, run.fx_m);
        let host_r = [r[0] - hm, r[1] - hm, r[2] + hm, r[3] + hm];
        let fx_r = [r[0] - fm, r[1] - fm, r[2] + fm, r[3] + fm];
        if let Some(surf) = &mut self.fx_surf {
            if surf.rect[0] != fx_r[0] || surf.rect[1] != fx_r[1] {
                surf.move_to(fx_r[0], fx_r[1]);
            }
        }
        let (fox, foy) = (fx_r[0] as f32, fx_r[1] as f32);
        let mw = main[2] - main[0];
        let mh = main[3] - main[1];
        let shadow = &mut self.layers[0];
        shadow.set_scale(mw / w, mh / h, (w + 2.0 * pad) / 2.0, (h + 2.0 * pad) / 2.0);
        shadow.set_offset_f((main[0] + main[2]) / 2.0 - (w / 2.0 + pad) - fox, (main[1] + main[3]) / 2.0 - (h / 2.0 + pad) - foy);
        shadow.set_opacity(k);
        if run.fx == DragFx::Pulse {
            let p = (run.t / PULSE_SECS).clamp(0.0, 1.0);
            let ring = &mut self.layers[1];
            let g = 1.0 + 0.06 * (1.0 - (1.0 - p).powi(3));
            ring.set_scale(g, g, (w + 2.0 * pad) / 2.0, (h + 2.0 * pad) / 2.0);
            ring.set_offset_f(r[0] as f32 - pad - fox, r[1] as f32 - pad - foy);
            ring.set_opacity((1.0 - p).powi(2) * k);
            let floor = &mut self.layers[2];
            floor.set_offset_f(r[0] as f32 + w * 0.1 - fox, main[3] - 6.0 * s - foy);
            floor.set_opacity(k);
        }

        // The copies, last so they end up on top.
        let Some(c) = &mut self.copies else { return };
        if c.host.rect[0] != host_r[0] || c.host.rect[1] != host_r[1] {
            c.host.move_to(host_r[0], host_r[1]);
        }
        let (hx, hy) = (host_r[0] as f32, host_r[1] as f32);
        let to_rect = |q: [f32; 4]| RECT {
            left: (q[0] - hx).round() as i32,
            top: (q[1] - hy).round() as i32,
            right: (q[2] - hx).round() as i32,
            bottom: (q[3] - hy).round() as i32,
        };
        let set = |t: isize, q: [f32; 4], opacity: u8| {
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: to_rect(q),
                rcSource: run.src,
                opacity,
                fVisible: (opacity > 0).into(),
                fSourceClientAreaOnly: false.into(),
            };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(t, &props);
            }
        };
        let n = c.thumbs.len();
        for (i, (g, a)) in ghost_rects.iter().enumerate() {
            if i + 1 < n {
                set(c.thumbs[i], *g, *a);
            }
        }
        if let Some(&t) = c.thumbs.last() {
            set(t, main, 255);
        }
    }
}

impl Drop for DragFxCtl {
    fn drop(&mut self) {
        self.release_thumbs();
    }
}
