//! The bent shapes of a dragged window. Other apps' windows can't be bent, so a picture of the
//! window is drawn over the real one in horizontal strips, each slanted to meet the next. The
//! shapes here always cover the whole real window, however far they are bent, so its straight
//! edges never show. Pure maths, tested on any host.

/// The bent window: lines from its top to its bottom, relative to the real window's top-left
/// corner, in physical pixels. Strip `i` lies between lines `i` and `i + 1`.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    /// (left end, height) of each line.
    pub lines: Vec<(f32, i32)>,
    /// Every line is this long.
    pub width: f32,
}

/// Points down the window whose offsets describe the bend.
const POINTS: usize = 24;
/// How far the window may bend sideways and stretch up and down, as parts of its size.
const MAX_SIDE: f32 = 0.16;
const MAX_STRETCH: f32 = 0.10;

#[derive(Clone, Copy, Debug, Default)]
struct Point {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bend {
    Wobble,
    Lean,
}

#[derive(Clone, Debug)]
pub struct Shape {
    bend: Bend,
    size: (f32, f32),
    /// How far down the window it is held, 0 to 1.
    grip: f32,
    points: [Point; POINTS],
    /// Speed, smoothed, and the tilt it causes (px) with the tilt's own speed.
    speed: (f32, f32),
    tilt: (f32, f32),
    pending: (f32, f32),
}

/// Follows `v` closely while small and levels off at `max`.
fn soft(v: f32, max: f32) -> f32 {
    max * (v / max).tanh()
}

impl Shape {
    pub fn new(bend: Bend, w: i32, h: i32, grip: f32) -> Self {
        Self {
            bend,
            size: (w as f32, h as f32),
            grip: grip.clamp(0.0, 1.0),
            points: [Point::default(); POINTS],
            speed: (0.0, 0.0),
            tilt: (0.0, 0.0),
            pending: (0.0, 0.0),
        }
    }

    /// The real window moved this far.
    pub fn moved(&mut self, dx: f32, dy: f32) {
        self.pending.0 += dx;
        self.pending.1 += dy;
        for (i, p) in self.points.iter_mut().enumerate() {
            // What is far from the pointer is left behind the most.
            let far = (i as f32 / (POINTS - 1) as f32 - self.grip).abs();
            p.x -= dx * far * 0.75;
            p.y -= dy * far * 0.35;
        }
    }

    pub fn step(&mut self, dt: f32) {
        let dt = dt.clamp(0.0005, 0.1);
        let (dx, dy) = std::mem::take(&mut self.pending);
        let follow = 1.0 - (-dt * 16.0).exp();
        self.speed.0 += (dx / dt - self.speed.0) * follow;
        self.speed.1 += (dy / dt - self.speed.1) * follow;
        let want = soft(self.speed.0 * 0.05, self.size.0.min(self.size.1 * 1.6) * 0.14);
        // Small steps keep the springs steady after a slow frame.
        let n = (dt / 0.004).ceil() as usize;
        let d = dt / n as f32;
        for _ in 0..n {
            self.tilt.1 += ((want - self.tilt.0) * 170.0 - self.tilt.1 * 17.0) * d;
            self.tilt.0 += self.tilt.1 * d;
            for (i, p) in self.points.iter_mut().enumerate() {
                let far = (i as f32 / (POINTS - 1) as f32 - self.grip).abs();
                let stiff = 230.0 - far * 150.0;
                p.vx += (-stiff * p.x - 9.0 * p.vx) * d;
                p.vy += (-stiff * p.y - 9.0 * p.vy) * d;
                p.x += p.vx * d;
                p.y += p.vy * d;
            }
        }
    }

    /// Forgets the bend, not the speed.
    pub fn flatten(&mut self) {
        self.points = [Point::default(); POINTS];
        self.tilt = (0.0, 0.0);
    }

    pub fn at_rest(&self) -> bool {
        match self.bend {
            Bend::Lean => self.tilt.0.abs() < 0.5 && self.tilt.1.abs() < 4.0,
            Bend::Wobble => self.points.iter().all(|p| p.x.abs() < 0.5 && p.y.abs() < 0.5 && p.vx.abs() < 6.0 && p.vy.abs() < 6.0),
        }
    }

    /// Sideways and downward offset at `f`, 0 (top) to 1 (bottom).
    fn at(&self, f: f32) -> (f32, f32) {
        match self.bend {
            Bend::Lean => (self.tilt.0 * (0.5 - f), 0.0),
            Bend::Wobble => {
                let t = f.clamp(0.0, 1.0) * (POINTS - 1) as f32;
                let i = (t as usize).min(POINTS - 2);
                let (a, b, u) = (self.points[i], self.points[i + 1], t - i as f32);
                let (mx, my) = (self.size.0 * MAX_SIDE, self.size.1 * MAX_STRETCH);
                (soft(a.x + (b.x - a.x) * u, mx), soft(a.y + (b.y - a.y) * u, my))
            }
        }
    }

    /// The bent window as `n` strips. The real window can be up to `ahead` seconds further
    /// along than the picture, so the side it moves towards reaches out that much more.
    pub fn outline(&self, n: usize, ahead: f32) -> Outline {
        let (w, h) = self.size;
        let reach = |v: f32| (v * ahead).clamp(-60.0, 60.0);
        let (rx, ry) = (reach(self.speed.0), reach(self.speed.1));
        let points: Vec<(f32, f32)> = (0..=n).map(|i| self.at(i as f32 / n as f32)).collect();
        // Every line is as much longer as the bend is wide, so both edges bend alike and
        // neither comes inside the real window.
        let most = points.iter().map(|p| p.0).fold(0.0, f32::max) - rx.min(0.0);
        let least = points.iter().map(|p| p.0).fold(0.0, f32::min) - rx.max(0.0);
        let mut heights: Vec<i32> = points
            .iter()
            .enumerate()
            .map(|(i, p)| (i as f32 / n as f32 * h + p.1).round() as i32)
            .collect();
        heights[0] = heights[0].min(ry.min(0.0).floor() as i32);
        heights[n] = heights[n].max((h + ry.max(0.0)).ceil() as i32);
        for i in 1..=n {
            heights[i] = heights[i].max(heights[i - 1] + 1);
        }
        Outline {
            lines: points.iter().zip(heights).map(|(p, y)| (p.0 - most, y)).collect(),
            width: w + most - least,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i32 = 1200;
    const H: i32 = 800;

    fn covers(o: &Outline) {
        assert!(o.lines[0].1 <= 0 && o.lines.last().unwrap().1 >= H, "{o:?}");
        for l in &o.lines {
            assert!(l.0 <= 0.01 && l.0 + o.width >= W as f32 - 0.01, "{o:?}");
        }
        assert!(o.lines.windows(2).all(|l| l[1].1 > l[0].1));
    }

    #[test]
    fn the_real_window_is_always_covered() {
        for bend in [Bend::Wobble, Bend::Lean] {
            for grip in [0.0, 0.02, 0.5] {
                let mut s = Shape::new(bend, W, H, grip);
                for f in 0..600 {
                    // Fast, changing direction, with slow frames now and then.
                    let (dx, dy) = ((f as f32 * 0.31).sin() * 90.0, (f as f32 * 0.17).cos() * 70.0);
                    s.moved(dx, dy);
                    s.step(if f % 50 == 0 { 0.09 } else { 0.006 });
                    covers(&s.outline(24, 0.01));
                }
            }
        }
    }

    #[test]
    fn it_reaches_ahead_of_a_moving_window() {
        let mut s = Shape::new(Bend::Lean, W, H, 0.02);
        for _ in 0..60 {
            s.moved(12.0, -6.0);
            s.step(0.006);
        }
        // 2000 px/s to the right and 1000 up: a frame later the window is 12 and 6 px on.
        let o = s.outline(24, 0.006);
        assert!(o.lines[0].1 <= -5);
        assert!(o.lines.iter().all(|l| l.0 + o.width >= W as f32 + 11.0));
    }

    #[test]
    fn it_comes_to_rest_as_the_plain_window() {
        for bend in [Bend::Wobble, Bend::Lean] {
            let mut s = Shape::new(bend, W, H, 0.02);
            for _ in 0..30 {
                s.moved(30.0, 12.0);
                s.step(0.006);
            }
            assert!(!s.at_rest());
            let mut t = 0.0;
            while !s.at_rest() {
                s.step(0.006);
                t += 0.006;
                assert!(t < 2.0, "{bend:?} takes too long to settle");
            }
            let o = s.outline(24, 0.006);
            assert!(o.width < W as f32 + 2.0 && o.lines.iter().all(|l| l.0 > -2.0));
        }
    }

    #[test]
    fn it_leans_forward_and_trails_behind() {
        for bend in [Bend::Wobble, Bend::Lean] {
            let mut s = Shape::new(bend, W, H, 0.02);
            for _ in 0..40 {
                s.moved(12.0, 0.0);
                s.step(0.006);
            }
            // Moving right: the top is ahead of the bottom.
            let o = s.outline(24, 0.0);
            assert!(o.lines[0].0 > o.lines[24].0 + 20.0, "{o:?}");
        }
    }

    #[test]
    fn the_bend_is_limited() {
        let mut s = Shape::new(Bend::Wobble, W, H, 0.0);
        for _ in 0..100 {
            s.moved(400.0, 400.0);
            s.step(0.006);
        }
        let o = s.outline(24, 0.01);
        assert!(o.width < W as f32 * 1.4 && o.lines[24].1 < H + H / 8 + 60);
    }
}
