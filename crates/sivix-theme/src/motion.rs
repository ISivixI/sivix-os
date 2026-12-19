//! Motion that is frame-rate independent and interruptible.
//!
//! Springs are integrated with their exact closed-form solution, so stepping at 60 Hz
//! or 240 Hz lands on the same curve, and a mid-flight retarget keeps both position and
//! velocity — nothing ever jumps. `EaseOutCubic` is there for fades with a fixed
//! duration (GNOME uses ease-out curves of ~150–250 ms); its retarget starts from the
//! current value, so it is continuous too.

/// GNOME-like durations (milliseconds).
pub mod durations {
    pub const POPOVER: f32 = 200.0;
    pub const HOVER: f32 = 140.0;
    pub const TOGGLE: f32 = 160.0;
    pub const DASH_SLIDE: f32 = 250.0;
    pub const DASH_LABEL: f32 = 150.0;
    pub const LAUNCH_PULSE: f32 = 320.0;
    pub const OVERVIEW: f32 = 250.0;
}

/// A damped spring described by natural frequency (rad/s) and damping ratio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub omega: f32,
    pub zeta: f32,
}

impl Spring {
    /// Critically damped (no overshoot) and visually settled (within 1 %) after
    /// `settle_ms` — reads like an ease-out of that duration, but can be retargeted.
    pub fn smooth(settle_ms: f32) -> Self {
        Self {
            omega: 6.64 / (settle_ms.max(1.0) / 1000.0),
            zeta: 1.0,
        }
    }
    /// Slightly under-damped, for things that should "land" (e.g. the Dash sliding in).
    pub fn snappy(settle_ms: f32, zeta: f32) -> Self {
        Self {
            omega: 6.64 / (settle_ms.max(1.0) / 1000.0) / zeta.clamp(0.3, 1.0),
            zeta: zeta.clamp(0.3, 1.0),
        }
    }

    /// Advances displacement `x` (value − target) and velocity `v` by `t` seconds.
    pub fn step(&self, x: f32, v: f32, t: f32) -> (f32, f32) {
        let (x, v, t, w, z) = (
            x as f64,
            v as f64,
            t as f64,
            self.omega as f64,
            self.zeta as f64,
        );
        let (nx, nv) = if (z - 1.0).abs() < 1e-4 {
            let e = (-w * t).exp();
            let c = v + w * x;
            ((x + c * t) * e, (v - w * c * t) * e)
        } else if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * t).exp();
            let (s, co) = (wd * t).sin_cos();
            (
                e * (x * co + (v + z * w * x) / wd * s),
                e * (v * co - (w * w * x + z * w * v) / wd * s),
            )
        } else {
            let d = (z * z - 1.0).sqrt();
            let (r1, r2) = (-w * (z - d), -w * (z + d));
            let c1 = (v - r2 * x) / (r1 - r2);
            let c2 = x - c1;
            let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
            (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
        };
        (nx as f32, nv as f32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    Spring(Spring),
    /// Fixed duration in seconds.
    EaseOutCubic(f32),
}

/// One animated scalar (an offset, an opacity, a scale…).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animated {
    value: f32,
    velocity: f32,
    target: f32,
    curve: Curve,
    // Tween state: start value and elapsed time.
    from: f32,
    elapsed: f32,
    moving: bool,
}

impl Animated {
    pub fn new(value: f32, curve: Curve) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            curve,
            from: value,
            elapsed: 0.0,
            moving: false,
        }
    }
    pub fn spring(value: f32, settle_ms: f32) -> Self {
        Self::new(value, Curve::Spring(Spring::smooth(settle_ms)))
    }
    pub fn ease(value: f32, ms: f32) -> Self {
        Self::new(value, Curve::EaseOutCubic(ms / 1000.0))
    }

    pub fn value(&self) -> f32 {
        self.value
    }
    pub fn target(&self) -> f32 {
        self.target
    }
    pub fn is_moving(&self) -> bool {
        self.moving
    }

    /// Change where it is heading. Never jumps: position (and for springs, velocity)
    /// carry over. Returns true if this started motion.
    pub fn set_target(&mut self, target: f32) -> bool {
        if target == self.target && (self.moving || target == self.value) {
            return false;
        }
        self.target = target;
        self.from = self.value;
        self.elapsed = 0.0;
        self.moving = self.value != target || self.velocity != 0.0;
        self.moving
    }

    /// Jump immediately (no animation), e.g. for the first layout.
    pub fn snap(&mut self, value: f32) {
        *self = Self {
            value,
            velocity: 0.0,
            target: value,
            from: value,
            elapsed: 0.0,
            moving: false,
            curve: self.curve,
        };
    }

    pub fn set_curve(&mut self, curve: Curve) {
        self.curve = curve;
    }

    /// Advances by `dt` seconds. Returns true while still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.moving {
            return false;
        }
        let dt = dt.clamp(0.0, 0.1); // a stalled frame must not teleport
        match self.curve {
            Curve::Spring(s) => {
                let (x, v) = s.step(self.value - self.target, self.velocity, dt);
                self.value = self.target + x;
                self.velocity = v;
                let span = (self.target - self.from).abs().max(1.0);
                if x.abs() < 0.002 * span && v.abs() < 0.02 * span {
                    self.value = self.target;
                    self.velocity = 0.0;
                    self.moving = false;
                }
            }
            Curve::EaseOutCubic(d) => {
                self.elapsed += dt;
                let p = (self.elapsed / d.max(1e-3)).min(1.0);
                let e = 1.0 - (1.0 - p).powi(3);
                let prev = self.value;
                self.value = self.from + (self.target - self.from) * e;
                self.velocity = if dt > 0.0 {
                    (self.value - prev) / dt
                } else {
                    0.0
                };
                if p >= 1.0 {
                    self.value = self.target;
                    self.velocity = 0.0;
                    self.moving = false;
                }
            }
        }
        self.moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(a: &mut Animated, hz: f32, secs: f32) {
        let n = (hz * secs).round() as usize;
        for _ in 0..n {
            a.step(1.0 / hz);
        }
    }

    #[test]
    fn spring_is_frame_rate_independent() {
        let mut a60 = Animated::spring(0.0, 250.0);
        let mut a240 = Animated::spring(0.0, 250.0);
        a60.set_target(100.0);
        a240.set_target(100.0);
        run(&mut a60, 60.0, 0.1);
        run(&mut a240, 240.0, 0.1);
        assert!(
            (a60.value() - a240.value()).abs() < 0.01,
            "{} vs {}",
            a60.value(),
            a240.value()
        );
    }

    #[test]
    fn spring_settles_near_its_duration_without_overshoot() {
        let mut a = Animated::spring(0.0, 250.0);
        a.set_target(100.0);
        let mut max = 0.0f32;
        let mut t = 0.0;
        while a.step(1.0 / 144.0) {
            max = max.max(a.value());
            t += 1.0 / 144.0;
            assert!(t < 1.0, "never settled");
        }
        assert!(max <= 100.0 + 1e-3, "critically damped must not overshoot");
        assert!((0.2..0.45).contains(&t), "settled after {t}s");
        assert_eq!(a.value(), 100.0);
    }

    #[test]
    fn retarget_mid_flight_never_jumps() {
        // "No jump" = every frame moves no further than the curve's own speed allows,
        // including the very first frame after the retarget.
        let hz = 120.0;
        let dt = 1.0 / hz;
        for curve in [
            Curve::Spring(Spring::smooth(220.0)),
            Curve::EaseOutCubic(0.2),
        ] {
            let mut a = Animated::new(0.0, curve);
            a.set_target(100.0);
            run(&mut a, hz, 0.08);
            let before = a.value();
            a.set_target(-50.0);
            assert_eq!(a.value(), before, "retarget itself must not move the value");
            let span = (before - -50.0f32).abs();
            let bound = match curve {
                Curve::Spring(s) => (a.velocity.abs() + s.omega * span) * dt,
                Curve::EaseOutCubic(d) => 3.0 * span / d * dt,
            } * 1.01;
            let mut prev = before;
            for _ in 0..240 {
                a.step(dt);
                assert!(
                    (a.value() - prev).abs() <= bound,
                    "jump {prev} -> {} (bound {bound})",
                    a.value()
                );
                prev = a.value();
            }
            assert_eq!(a.value(), -50.0);
        }
    }

    #[test]
    fn spring_keeps_velocity_on_retarget() {
        let mut a = Animated::spring(0.0, 250.0);
        a.set_target(100.0);
        run(&mut a, 240.0, 0.05);
        let v = a.velocity;
        a.set_target(200.0);
        assert_eq!(a.velocity, v);
    }

    #[test]
    fn underdamped_and_overdamped_converge() {
        for zeta in [0.6, 1.4] {
            let mut a = Animated::new(0.0, Curve::Spring(Spring { omega: 30.0, zeta }));
            a.set_target(1.0);
            run(&mut a, 240.0, 2.0);
            assert!(!a.is_moving() && a.value() == 1.0, "zeta {zeta}");
        }
    }

    #[test]
    fn huge_dt_is_clamped() {
        let mut a = Animated::ease(0.0, 200.0);
        a.set_target(1.0);
        a.step(5.0);
        assert!(
            a.value() < 1.0,
            "a 5 s stall shouldn't finish a 200 ms fade in one step"
        );
    }

    #[test]
    fn idle_does_nothing() {
        let mut a = Animated::spring(3.0, 200.0);
        assert!(!a.set_target(3.0));
        assert!(!a.step(0.016));
    }
}
