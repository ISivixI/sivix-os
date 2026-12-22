//! The animation of an app window while it is dragged (chosen in setup).
//!
//! Everything is drawn by DirectComposition in one see-through, click-through window that
//! covers every monitor and never moves during a drag. A frame is a handful of property
//! changes sent to the compositor in a single commit, so all parts move together.
//!
//! * Comet draws a streak right *behind* the real window, which Windows itself keeps under
//!   the pointer.
//! * Wobble and Lean draw *over* the window. Windows owns other apps' pixels, so a snapshot
//!   is taken as the drag starts and bent (see `sivix_core::drag_shape`). It always covers
//!   the real window and is only shown while bent, so a window held still is the live one.
//!
//! Resizing a window (also a "move/size" drag) is left alone.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use sivix_compositor::{Gpu, Layer};
use sivix_core::drag_fx::DragFx;
use sivix_core::drag_shape::{Bend, Shape};
use sivix_platform::monitors::MonitorInfo;
use sivix_platform::sys;
use sivix_theme::motion::Animated;
use sivix_theme::Color;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use crate::grab::{capture_part, Thumb};
use crate::ui::child;
use crate::win::{Kind, Surface};

const RADIUS: f32 = 8.0;
/// Comet: glowing shapes left along the way, how far apart in time, and how far they may trail
/// (logical px).
const TRAIL: usize = 14;
const TRAIL_STEP: f32 = 0.018;
const TRAIL_MAX: f32 = 460.0;
/// The streak is soft, so it is drawn small and scaled up.
const TRAIL_SHRINK: f32 = 4.0;
/// Roughly how tall a strip of a bent window is (logical px), and how many there may be.
/// Strips are slanted to meet each other, so a few already make a smooth curve.
const STRIP: f32 = 32.0;
const STRIPS: std::ops::RangeInclusive<usize> = 8..=32;
/// Fastest the compositor is told about moves between frames, in seconds.
const MIN_COMMIT: f32 = 0.003;
const STILL_TICKS: u32 = 45;

/// The snapshot, once the worker thread has it, and how long it took (ms).
type Picture = Arc<Mutex<Option<(Option<Thumb>, f32)>>>;

struct Run {
    hwnd: isize,
    fx: DragFx,
    scale: f32,
    /// Visible window frame, physical screen px.
    rect: [i32; 4],
    start_size: (i32, i32),
    /// Fades the streak in and out.
    k: Animated,
    ending: bool,
    t: f32,
    hist: Vec<(f32, i32, i32)>,
    still: u32,
    /// How the window is bent (Wobble and Lean), and its picture on the way.
    shape: Option<Shape>,
    picture: Option<Picture>,
    /// Pixel rows where the picture was cut into strips; empty until it is there.
    cuts: Vec<i32>,
    last: Instant,
    last_follow: Instant,
    frames: u32,
    worst: f32,
    work: f32,
}

pub struct DragFxCtl {
    surf: Option<Surface>,
    /// Comet's streak, from its far end to the window.
    trail: Vec<Layer>,
    /// The bent picture: a holder that follows the window, and its strips.
    bent: Option<Layer>,
    strips: Vec<Layer>,
    /// The strips that are part of the current picture.
    used: usize,
    run: Option<Run>,
}

/// Where the visible frame sits inside the window's full rectangle.
fn frame_part(hwnd: isize, frame: [i32; 4]) -> [i32; 4] {
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(sys::hwnd(hwnd), &mut wr);
    }
    [frame[0] - wr.left, frame[1] - wr.top, frame[2] - wr.left, frame[3] - wr.top]
}

impl DragFxCtl {
    pub fn new() -> Self {
        Self { surf: None, trail: Vec::new(), bent: None, strips: Vec::new(), used: 0, run: None }
    }

    /// Is this the effect's own window?
    pub fn owns(&self, h: HWND) -> bool {
        self.surf.as_ref().is_some_and(|s| s.hwnd == h)
    }

    fn ensure_window(&mut self, gpu: &Gpu) -> bool {
        if self.surf.is_some() {
            return true;
        }
        match Surface::create(gpu, "Sivix OS Drag Effect", Kind::ClickThrough, [0, 0, 300, 200], 1.0) {
            Ok(s) => {
                for _ in 0..TRAIL {
                    let mut l = child(gpu, &s.target.root);
                    l.set_opacity(0.0);
                    self.trail.push(l);
                }
                let mut bent = child(gpu, &s.target.root);
                bent.set_opacity(0.0);
                self.bent = Some(bent);
                self.surf = Some(s);
                true
            }
            Err(e) => {
                sivix_core::log::line(&format!("drag effect: overlay failed: {e}"));
                false
            }
        }
    }

    pub fn begin(&mut self, gpu: &Gpu, hwnd: isize, fx: DragFx, color: Color, monitors: &[MonitorInfo]) -> bool {
        if fx == DragFx::Off || hwnd == 0 || monitors.is_empty() {
            return false;
        }
        self.finish();
        let Some(rect) = sys::window_frame_rect(hwnd) else { return false };
        let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
        if w < 120 || h < 60 || !self.ensure_window(gpu) {
            return false;
        }
        let (cx, cy) = ((rect[0] + rect[2]) / 2, (rect[1] + rect[3]) / 2);
        let scale = monitors
            .iter()
            .find(|m| m.contains(cx, cy))
            .or(monitors.first())
            .map_or(1.0, |m| m.scale);
        let bend = match fx {
            DragFx::Wobble => Some(Bend::Wobble),
            DragFx::Lean => Some(Bend::Lean),
            _ => None,
        };
        let picture = bend.map(|_| {
            let out: Picture = Default::default();
            let (to, part) = (out.clone(), frame_part(hwnd, rect));
            std::thread::spawn(move || {
                let t = Instant::now();
                let shot = capture_part(hwnd, part);
                *to.lock().unwrap() = Some((shot, t.elapsed().as_secs_f32() * 1000.0));
            });
            out
        });
        let mut k = Animated::ease(0.0, 170.0);
        k.set_target(1.0);
        let now = Instant::now();
        self.run = Some(Run {
            hwnd,
            fx,
            scale,
            rect,
            start_size: (w, h),
            k,
            ending: false,
            t: 0.0,
            hist: vec![(0.0, rect[0], rect[1])],
            still: 0,
            shape: bend.map(|b| Shape::new(b, w, h, (sys::cursor_pos().1 - rect[1]) as f32 / h as f32)),
            picture,
            cuts: Vec::new(),
            last: now,
            last_follow: now,
            frames: 0,
            worst: 0.0,
            work: 0.0,
        });
        if fx == DragFx::Comet {
            self.draw_streak(gpu, color);
        }
        self.apply();
        let all = monitors.iter().fold(monitors[0].rect, |a, m| {
            let r = m.rect;
            [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])]
        });
        if let Some(s) = &mut self.surf {
            s.show_behind(all, bend.is_none().then(|| sys::hwnd(hwnd)));
        }
        self.apply();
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

    /// The dragged window moved (location event). Mice report far more often than screens
    /// refresh, so between frames only the picture's place is updated, and not every time.
    pub fn moved(&mut self, hwnd: isize) -> bool {
        let Some(run) = &mut self.run else { return false };
        if run.hwnd != hwnd || run.ending || run.cuts.is_empty() || run.last_follow.elapsed().as_secs_f32() < MIN_COMMIT {
            return false;
        }
        run.last_follow = Instant::now();
        if !self.read_rect() {
            return true;
        }
        self.follow();
        true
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
                    if let Some(s) = &mut run.shape {
                        s.moved(moved.0 as f32, moved.1 as f32);
                    }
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

    pub fn tick(&mut self, gpu: &Gpu) -> bool {
        let Some(run) = &mut self.run else { return false };
        let now = Instant::now();
        let real = now.duration_since(run.last).as_secs_f32();
        let dt = real.clamp(0.001, 0.1);
        run.last = now;
        run.t += dt;
        run.frames += 1;
        if run.frames > 2 {
            run.worst = run.worst.max(real);
        }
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
        self.take_picture(gpu);
        let Some(run) = &mut self.run else { return false };
        run.k.step(dt);
        run.hist.push((run.t, run.rect[0], run.rect[1]));
        let keep = run.t - 0.6;
        run.hist.retain(|&(t, _, _)| t >= keep);
        if let Some(s) = &mut run.shape {
            s.step(dt);
        }
        // Without its picture there is nothing left to show once the window is dropped.
        let settled = run.cuts.is_empty() || run.shape.as_ref().is_none_or(Shape::at_rest);
        let streak_gone = run.fx != DragFx::Comet || (0..TRAIL).all(|i| run.streak(i).1 == 0.0);
        if run.ending && !run.k.is_moving() && settled && streak_gone {
            self.finish();
            return false;
        }
        self.apply();
        if let Some(run) = &mut self.run {
            run.work = run.work.max(now.elapsed().as_secs_f32());
        }
        true
    }

    /// Cuts the snapshot into strips once it has arrived.
    fn take_picture(&mut self, gpu: &Gpu) {
        let Some(run) = &mut self.run else { return };
        let Some((shot, ms)) = run.picture.as_ref().and_then(|p| p.lock().unwrap().take()) else { return };
        run.picture = None;
        let (w, h) = run.start_size;
        let Some(shot) = shot.filter(|s| (s.w as i32, s.h as i32) == (w, h)) else {
            sivix_core::log::line(&format!("drag effect: no picture of {}", sys::describe_window(run.hwnd)));
            return;
        };
        let Some(bent) = &self.bent else { return };
        let n = ((h as f32 / (STRIP * run.scale)) as usize).clamp(*STRIPS.start(), *STRIPS.end());
        while self.strips.len() < n {
            let l = child(gpu, bent);
            l.set_soft_edges();
            self.strips.push(l);
        }
        let cuts: Vec<i32> = (0..=n).map(|i| (i as i32 * h) / n as i32).collect();
        let radius = RADIUS * run.scale;
        let mut bmp = None;
        for i in 0..n {
            // One row of the next strip as well, so no gap can show where two meet.
            let (top, bottom) = (cuts[i], (cuts[i + 1] + 1).min(h));
            let drawn = self.strips[i].draw(gpu, w as u32, (bottom - top) as u32, 1.0, |p| {
                if bmp.is_none() {
                    bmp = p.create_bitmap(shot.w, shot.h, &shot.bgra);
                }
                if let Some(b) = &bmp {
                    p.push_clip(0.0, 0.0, w as f32, (bottom - top) as f32);
                    p.image_rounded(b, shot.w, shot.h, 0.0, -top as f32, w as f32, h as f32, radius);
                    p.pop_clip();
                }
            });
            if drawn.is_err() || bmp.is_none() {
                sivix_core::log::line("drag effect: couldn't draw the picture");
                return;
            }
        }
        self.used = n;
        run.cuts = cuts;
        // Start flat: the bend so far happened before there was anything to show.
        if let Some(s) = &mut run.shape {
            s.flatten();
        }
        sivix_core::log::line(&format!("drag effect: picture {w}x{h} in {ms:.0} ms, {n} strips"));
    }

    fn finish(&mut self) {
        if let Some(r) = self.run.take() {
            if r.frames > 5 {
                sivix_core::log::line(&format!(
                    "drag effect {:?}: {} frames, average {:.1} ms apart, longest gap {:.1} ms, most work {:.1} ms",
                    r.fx,
                    r.frames,
                    r.t * 1000.0 / r.frames as f32,
                    r.worst * 1000.0,
                    r.work * 1000.0
                ));
            }
        }
        for l in &mut self.trail {
            l.set_opacity(0.0);
            l.release_content();
        }
        if let Some(b) = &mut self.bent {
            b.set_opacity(0.0);
        }
        for l in &mut self.strips {
            l.release_content();
        }
        self.used = 0;
        if let Some(s) = &self.surf {
            s.hide();
        }
    }

    /// Draws Comet's shapes for the window's size (once per drag).
    fn draw_streak(&mut self, gpu: &Gpu, c: Color) {
        let Some(run) = &self.run else { return };
        let s = run.scale;
        let (w, h) = (run.start_size.0 as f32, run.start_size.1 as f32);
        let (wl, hl) = (w / s, h / s);
        let (sw, sh) = ((w / TRAIL_SHRINK).ceil() as u32, (h / TRAIL_SHRINK).ceil() as u32);
        for (i, layer) in self.trail.iter_mut().enumerate() {
            // Narrower towards the far end, with a soft edge.
            let inset = (1.0 - (i + 1) as f32 / TRAIL as f32) * wl.min(hl) * 0.34;
            let _ = layer.draw(gpu, sw, sh, s / TRAIL_SHRINK, |p| {
                for e in 0..3 {
                    let o = inset + e as f32 * 7.0;
                    p.fill_rrect(o, o, (wl - 2.0 * o).max(1.0), (hl - 2.0 * o).max(1.0), RADIUS + 10.0, c.with_alpha(0.34));
                }
            });
            layer.set_scale(TRAIL_SHRINK, TRAIL_SHRINK, 0.0, 0.0);
        }
    }

    /// Keeps the bent picture on the window.
    fn follow(&mut self) {
        let (Some(run), Some(surf), Some(bent)) = (&self.run, &self.surf, &mut self.bent) else { return };
        bent.set_offset((run.rect[0] - surf.rect[0]) as f32, (run.rect[1] - surf.rect[1]) as f32);
    }

    /// Everything for the current frame. The caller commits it in one go.
    fn apply(&mut self) {
        self.follow();
        let (Some(run), Some(surf)) = (&self.run, &self.surf) else { return };
        if run.fx == DragFx::Comet {
            let k = if run.ending { 1.0 } else { run.k.value().clamp(0.0, 1.0) };
            for (i, layer) in self.trail.iter_mut().enumerate() {
                let ((x, y), alpha) = run.streak(i);
                if alpha > 0.0 {
                    layer.set_offset_f(x - surf.rect[0] as f32, y - surf.rect[1] as f32);
                }
                layer.set_opacity(alpha * k);
            }
        }
        let (Some(shape), Some(bent)) = (&run.shape, &mut self.bent) else { return };
        let show = !run.cuts.is_empty() && !shape.at_rest();
        bent.set_opacity(if show { 1.0 } else { 0.0 });
        if !show {
            return;
        }
        // The real window may be a frame or two ahead of what is sent now.
        let frame = (run.t / run.frames.max(1) as f32).clamp(0.004, 0.017);
        let o = shape.outline(self.used, frame * 1.5);
        let sx = o.width / run.start_size.0 as f32;
        for (i, layer) in self.strips.iter_mut().take(self.used).enumerate() {
            let ((x0, y0), (x1, y1)) = (o.lines[i], o.lines[i + 1]);
            let rows = (run.cuts[i + 1] - run.cuts[i]) as f32;
            layer.set_slant(x0, y0 as f32, sx, (y1 - y0) as f32 / rows, (x1 - x0) / rows);
        }
    }
}

impl Run {
    /// Part `i` of Comet's streak (0 is the far end): where it is on the screen, and its
    /// opacity. Zero opacity once the window has stopped and the streak caught up.
    fn streak(&self, i: usize) -> ((f32, f32), f32) {
        let want = self.t - (TRAIL - i) as f32 * TRAIL_STEP;
        let after = self.hist.iter().position(|p| p.0 > want).unwrap_or(self.hist.len());
        let (x, y) = match (after.checked_sub(1).map(|b| self.hist[b]), self.hist.get(after)) {
            (Some(a), Some(b)) => {
                let u = (want - a.0) / (b.0 - a.0).max(0.0001);
                (a.1 as f32 + (b.1 - a.1) as f32 * u, a.2 as f32 + (b.2 - a.2) as f32 * u)
            }
            (Some(p), None) | (None, Some(&p)) => (p.1 as f32, p.2 as f32),
            (None, None) => (self.rect[0] as f32, self.rect[1] as f32),
        };
        let at = (self.rect[0] as f32, self.rect[1] as f32);
        let (mut dx, mut dy) = (x - at.0, y - at.1);
        let far = dx.hypot(dy);
        if far < 1.0 {
            return (at, 0.0);
        }
        let near = (i + 1) as f32 / TRAIL as f32;
        let max = TRAIL_MAX * self.scale * (1.0 - near * 0.9);
        if far > max {
            (dx, dy) = (dx * max / far, dy * max / far);
        }
        ((at.0 + dx, at.1 + dy), near * near * 0.5 * (far / (24.0 * self.scale)).min(1.0))
    }
}
