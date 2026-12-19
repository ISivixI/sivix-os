//! Debug overlay (Ctrl+Alt+Shift+F12): frame pacing and resource use, so the
//! performance targets can be checked on real hardware.
//!
//! It redraws at most 4×/s on a timer while visible — never per frame — so it doesn't
//! disturb what it measures.

use sivix_compositor::{Align, Gpu, Layer, Weight};
use sivix_core::frame_stats::FrameStats;
use sivix_platform::monitors::MonitorInfo;
use sivix_theme::Color;

use crate::ui::child;
use crate::win::{Kind, Surface};

const W: f32 = 340.0;
const H: f32 = 132.0;

pub struct Overlay {
    pub surf: Surface,
    content: Layer,
}

impl Overlay {
    pub fn new(gpu: &Gpu, mon: &MonitorInfo, bar_h: i32) -> windows::core::Result<Self> {
        let s = mon.scale;
        let x = mon.rect[0] + (12.0 * s) as i32;
        let y = mon.rect[1] + bar_h + (12.0 * s) as i32;
        let r = [x, y, x + (W * s) as i32, y + (H * s) as i32];
        let surf = Surface::create(gpu, "Sivix OS Frame Overlay", Kind::NoActivate, r, s)?;
        let content = child(gpu, &surf.target.root);
        surf.show(false);
        Ok(Self { surf, content })
    }

    pub fn draw(
        &mut self,
        gpu: &Gpu,
        stats: &FrameStats,
        monitors: &[MonitorInfo],
        animating: bool,
    ) {
        let s = self.surf.scale;
        let (ws, private) = sivix_platform::process::memory();
        let rates: Vec<String> = monitors
            .iter()
            .map(|m| format!("{} Hz", m.refresh_hz))
            .collect();
        let dwm = gpu
            .composition_rate_hz()
            .map(|r| format!("{r:.0} Hz"))
            .unwrap_or_else(|| "?".into());
        let lines = [
            format!(
                "frame avg {:.2} ms · p99 {:.2} ms · work p99 {:.2} ms",
                stats.avg_interval(),
                stats.p99_interval(),
                stats.p99_work()
            ),
            format!(
                "dropped {} of {} animation frames",
                stats.dropped, stats.frames
            ),
            format!("monitors {} · compositor {}", rates.join(" / "), dwm),
            format!(
                "memory {:.1} MB working set · {:.1} MB private",
                ws as f64 / 1048576.0,
                private as f64 / 1048576.0
            ),
            format!(
                "commits {} · {} · font {}",
                gpu.commits.get(),
                if animating { "animating" } else { "idle" },
                gpu.fonts.family()
            ),
        ];
        let bg = Color::BLACK.with_alpha(0.78);
        let fg = Color::WHITE;
        let warn = Color::hex(0xf6d32d);
        let late = stats.dropped > 0;
        let _ = self
            .content
            .draw(gpu, self.surf.w() as u32, self.surf.h() as u32, s, |p| {
                p.fill_rrect(0.0, 0.0, W, H, 12.0, bg);
                for (i, l) in lines.iter().enumerate() {
                    let c = if i == 1 && late { warn } else { fg };
                    p.text(
                        l,
                        12.0,
                        10.0 + i as f32 * 22.0,
                        W - 24.0,
                        22.0,
                        12.0,
                        Weight::Medium,
                        Align::Leading,
                        c,
                    );
                }
            });
    }
}
