//! Rolling frame-time statistics for the debug overlay: how long between compositor
//! ticks while animating, how long our own work per frame took, and how many frames
//! were late (interval > 1.5 × the display's frame period).

const CAP: usize = 240;

#[derive(Clone, Debug)]
pub struct FrameStats {
    intervals: Vec<f32>,
    work: Vec<f32>,
    next: usize,
    pub dropped: u64,
    pub frames: u64,
    /// Expected frame period in ms (1000 / refresh rate of the fastest monitor).
    pub period_ms: f32,
}

impl FrameStats {
    pub fn new(refresh_hz: u32) -> Self {
        Self {
            intervals: Vec::with_capacity(CAP),
            work: Vec::with_capacity(CAP),
            next: 0,
            dropped: 0,
            frames: 0,
            period_ms: 1000.0 / refresh_hz.max(1) as f32,
        }
    }

    pub fn set_refresh(&mut self, hz: u32) {
        self.period_ms = 1000.0 / hz.max(1) as f32;
    }

    /// `interval_ms`: time since the previous animation frame (None for the first frame
    /// of an animation, which has no meaningful interval). `work_ms`: our CPU time.
    pub fn push(&mut self, interval_ms: Option<f32>, work_ms: f32) {
        self.frames += 1;
        if let Some(iv) = interval_ms {
            if iv > self.period_ms * 1.5 {
                // Each whole missed period is one dropped frame.
                self.dropped += ((iv / self.period_ms).round() as u64)
                    .saturating_sub(1)
                    .max(1);
            }
            if self.intervals.len() < CAP {
                self.intervals.push(iv);
                self.work.push(work_ms);
            } else {
                self.intervals[self.next] = iv;
                self.work[self.next] = work_ms;
            }
            self.next = (self.next + 1) % CAP;
        }
    }

    fn percentile(v: &[f32], p: f32) -> f32 {
        if v.is_empty() {
            return 0.0;
        }
        let mut s = v.to_vec();
        s.sort_by(|a, b| a.total_cmp(b));
        let i = ((s.len() - 1) as f32 * p).round() as usize;
        s[i]
    }

    pub fn avg_interval(&self) -> f32 {
        if self.intervals.is_empty() {
            0.0
        } else {
            self.intervals.iter().sum::<f32>() / self.intervals.len() as f32
        }
    }
    pub fn p99_interval(&self) -> f32 {
        Self::percentile(&self.intervals, 0.99)
    }
    pub fn p99_work(&self) -> f32 {
        Self::percentile(&self.work, 0.99)
    }
    pub fn reset(&mut self) {
        self.intervals.clear();
        self.work.clear();
        self.next = 0;
        self.dropped = 0;
        self.frames = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::FrameStats;

    #[test]
    fn counts_late_frames() {
        let mut s = FrameStats::new(144);
        s.push(None, 0.1);
        for _ in 0..100 {
            s.push(Some(6.94), 0.3);
        }
        assert_eq!(s.dropped, 0);
        s.push(Some(6.94 * 3.0), 0.3); // two refreshes missed
        assert_eq!(s.dropped, 2);
        assert!((s.avg_interval() - 7.08).abs() < 0.1);
        assert!(s.p99_interval() > 6.9);
    }

    #[test]
    fn ring_buffer_wraps() {
        let mut s = FrameStats::new(60);
        for i in 0..1000 {
            s.push(Some(16.6 + (i % 2) as f32 * 0.1), 0.5);
        }
        assert_eq!(s.frames, 1000);
        assert!(s.p99_work() > 0.4);
    }
}
