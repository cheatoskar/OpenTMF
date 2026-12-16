//! FPS and frame-time statistics for the window title and the `--frames` run.

use std::time::Duration;

pub struct FpsWindow {
    window: Duration,
    acc: Duration,
    frames: u32,
}

impl FpsWindow {
    pub fn new(window: Duration) -> Self {
        Self { window, acc: Duration::ZERO, frames: 0 }
    }

    pub fn push(&mut self, frame: Duration) -> Option<(f64, f64)> {
        self.acc += frame;
        self.frames += 1;
        if self.acc >= self.window {
            let secs = self.acc.as_secs_f64();
            let r = (f64::from(self.frames) / secs, secs * 1000.0 / f64::from(self.frames));
            self.acc = Duration::ZERO;
            self.frames = 0;
            Some(r)
        } else {
            None
        }
    }
}

pub struct FrameLog {
    times_us: Vec<u32>,
}

impl Default for FrameLog {
    /// Room for about an hour at 500 FPS: growing a multi-megabyte log copies it inside a frame.
    fn default() -> Self {
        FrameLog { times_us: Vec::with_capacity(1 << 21) }
    }
}

impl FrameLog {
    pub fn push(&mut self, d: Duration) {
        self.times_us.push(d.as_micros().min(u128::from(u32::MAX)) as u32);
    }

    pub fn len(&self) -> usize {
        self.times_us.len()
    }

    /// (average FPS, median ms, 99th percentile ms, maximum ms)
    pub fn summary(&self) -> Option<(f64, f64, f64, f64)> {
        if self.times_us.is_empty() {
            return None;
        }
        let total: u64 = self.times_us.iter().map(|&t| u64::from(t)).sum();
        let fps = self.times_us.len() as f64 / (total as f64 / 1e6);
        let mut v = self.times_us.clone();
        v.sort_unstable();
        let pct = |p: f64| f64::from(v[((v.len() - 1) as f64 * p) as usize]) / 1000.0;
        Some((fps, pct(0.5), pct(0.99), f64::from(*v.last().unwrap_or(&0)) / 1000.0))
    }
}

pub fn percentile(sorted: &[u32], p: f64) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[((sorted.len() - 1) as f64 * p) as usize]
}

pub fn describe_us(values: &[u32]) -> String {
    let mut v = values.to_vec();
    v.sort_unstable();
    let ms = |x: u32| f64::from(x) / 1000.0;
    format!(
        "n={} p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms",
        v.len(),
        ms(percentile(&v, 0.5)),
        ms(percentile(&v, 0.99)),
        ms(v.last().copied().unwrap_or(0))
    )
}

/// Frame parts in microseconds. `gap` is the time between the end of the previous and the start of this frame
/// (event loop, OS); the rest is spent inside `redraw`.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameSample {
    pub total: u32,
    pub gap: u32,
    pub input: u32,
    pub refresh: u32,
    pub logic: u32,
    pub acquire: u32,
    pub prep: u32,
    /// Scene preparation between the menu part and the render call (camera, particles).
    pub fx: u32,
    pub encode: u32,
    /// Parts of `encode`: the scene renderer's recording and `CommandEncoder::finish`.
    pub scene: u32,
    pub finish: u32,
    pub submit: u32,
    pub present: u32,
    /// What the previous frame did after presenting (UI actions, settings, redraw request); part of the gap before this frame.
    pub tail: u32,
    /// GPU time of the scene pass of a frame finished in this one (`TMF_GPUTIME=1`, else 0).
    pub gpu: u32,
    /// Original menu/HUD: building the draw list and turning it into vertices (parts of `prep`).
    pub hud_draw: u32,
    pub hud_set: u32,
    pub new_snapshot: bool,
    pub sent_input: bool,
    /// Simulation tick and interpolation factor the frame was drawn with (0 outside a race).
    pub tick: u64,
    pub alpha: f32,
    /// Race time of the frame in ms (0 outside a race).
    pub race_ms: i32,
    /// Simulation time the frame shows in microseconds; `None` while it cannot be compared with the wall clock.
    pub shown_sim_us: Option<i64>,
    /// A restart began a new attempt in this frame.
    pub new_segment: bool,
}

impl FrameSample {
    const NAMES: [&'static str; 11] =
        ["gap", "input", "refresh", "logic", "acquire", "prep", "encode", "submit", "present", "fx", "tail"];

    fn parts(&self) -> [u32; 11] {
        [
            self.gap, self.input, self.refresh, self.logic, self.acquire, self.prep, self.encode, self.submit, self.present,
            self.fx, self.tail,
        ]
    }

    pub fn dominant(&self) -> (&'static str, u32) {
        let (i, v) = self.dominant_index();
        (Self::NAMES[i], v)
    }

    /// Index (in the order of `NAMES`) and size of the largest phase.
    pub fn dominant_index(&self) -> (usize, u32) {
        let p = self.parts();
        p.iter().enumerate().max_by_key(|(_, v)| **v).map_or((0, 0), |(i, v)| (i, *v))
    }
}

#[derive(Default)]
pub struct FrameProfile {
    samples: Vec<FrameSample>,
}

impl FrameProfile {
    pub fn push(&mut self, s: FrameSample) {
        self.samples.push(s);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// One CSV line per frame (`TMF_FRAMELOG=<file>`): frame time, phases, tick and alpha, to tell long frames
    /// from tick aliasing.
    pub fn write_csv(&self, path: &std::path::Path) -> std::io::Result<()> {
        use std::fmt::Write;
        let mut out = String::from("frame,t_ms,total_us,gap_us,input_us,refresh_us,logic_us,acquire_us,prep_us,encode_us,submit_us,present_us,new_snapshot,tick,alpha,fx_us,tail_us,race_ms,shown_sim_us,gpu_us,scene_us,finish_us
");
        let mut t_ms = 0.0f64;
        for (i, s) in self.samples.iter().enumerate() {
            t_ms += f64::from(s.total) / 1000.0;
            let _ = writeln!(
                out,
                "{i},{t_ms:.3},{},{},{},{},{},{},{},{},{},{},{},{},{:.4},{},{},{},{},{},{},{}",
                s.total, s.gap, s.input, s.refresh, s.logic, s.acquire, s.prep, s.encode, s.submit, s.present,
                u8::from(s.new_snapshot), s.tick, s.alpha, s.fx, s.tail, s.race_ms, s.shown_sim_us.unwrap_or(i64::MIN), s.gpu, s.scene, s.finish
            );
        }
        std::fs::write(path, out)
    }

    /// Report: percentiles per phase, the worst frames, and frames over `threshold_us` attributed to their largest phase.
    pub fn report(&self, threshold_us: u32) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        if self.samples.is_empty() {
            return out;
        }
        let _ = writeln!(out, "Phases per frame ({} frames):", self.samples.len());
        type Column = (&'static str, fn(&FrameSample) -> u32);
        let cols: [Column; 14] = [
            ("total", |s| s.total),
            ("gap", |s| s.gap),
            ("input", |s| s.input),
            ("refresh", |s| s.refresh),
            ("logic", |s| s.logic),
            ("acquire", |s| s.acquire),
            ("prep", |s| s.prep),
            ("encode", |s| s.encode),
            (" scene", |s| s.scene),
            (" finish", |s| s.finish),
            ("submit", |s| s.submit),
            ("present", |s| s.present),
            ("fx", |s| s.fx),
            ("tail", |s| s.tail),
        ];
        for (name, f) in cols {
            let v: Vec<u32> = self.samples.iter().map(f).collect();
            let _ = writeln!(out, "  {name:8} {}", describe_us(&v));
        }
        for (name, f) in [("hud-draw", (|s: &FrameSample| s.hud_draw) as fn(&FrameSample) -> u32), ("hud-set", |s| s.hud_set)] {
            let v: Vec<u32> = self.samples.iter().map(f).filter(|&g| g > 0).collect();
            if !v.is_empty() {
                let _ = writeln!(out, "  {name:8} {}", describe_us(&v));
            }
        }
        let gpu: Vec<u32> = self.samples.iter().map(|s| s.gpu).filter(|&g| g > 0).collect();
        if !gpu.is_empty() {
            let _ = writeln!(out, "  gpu-pass {}", describe_us(&gpu));
        }
        let slow: Vec<&FrameSample> = self.samples.iter().filter(|s| s.total > threshold_us).collect();
        let _ = writeln!(
            out,
            "Frames over {:.1} ms: {} of {} ({:.2} %)",
            f64::from(threshold_us) / 1000.0,
            slow.len(),
            self.samples.len(),
            slow.len() as f64 * 100.0 / self.samples.len() as f64
        );
        let mut by_cause: Vec<(&str, usize)> = Vec::new();
        for s in &slow {
            let name = s.dominant().0;
            match by_cause.iter_mut().find(|(n, _)| *n == name) {
                Some(e) => e.1 += 1,
                None => by_cause.push((name, 1)),
            }
        }
        by_cause.sort_by_key(|e| std::cmp::Reverse(e.1));
        for (name, n) in by_cause {
            let _ = writeln!(out, "  largest share in '{name}': {n} frames");
        }
        let with_snap = slow.iter().filter(|s| s.new_snapshot).count();
        let with_input = slow.iter().filter(|s| s.sent_input).count();
        let _ = writeln!(out, "  of these with a new snapshot: {with_snap}, with a sent input: {with_input}");
        // Timestamps of slow frames: reveals a cadence such as the refresh rate.
        let mut t_ms = 0.0f64;
        let mut stamps = Vec::new();
        for s in &self.samples {
            t_ms += f64::from(s.total) / 1000.0;
            if s.total > threshold_us && stamps.len() < 40 {
                stamps.push(format!("{t_ms:.0}"));
            }
        }
        let _ = writeln!(out, "Slow frames at (ms): {}", stamps.join(" "));
        let mut worst: Vec<(usize, &FrameSample)> = self.samples.iter().enumerate().collect();
        worst.sort_by_key(|(_, s)| std::cmp::Reverse(s.total));
        let _ = writeln!(out, "Worst frames (us): no. total | gap input refresh logic acquire prep encode submit present");
        for (idx, s) in worst.iter().take(8) {
            let _ = writeln!(
                out,
                "  #{idx:<5} {:7} | {:6} {:5} {:7} {:6} {:7} {:4} {:6} {:6} {:7}{}{}",
                s.total,
                s.gap,
                s.input,
                s.refresh,
                s.logic,
                s.acquire,
                s.prep,
                s.encode,
                s.submit,
                s.present,
                if s.new_snapshot { " [snap]" } else { "" },
                if s.sent_input { " [input]" } else { "" },
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_reports_every_half_second() {
        let mut w = FpsWindow::new(Duration::from_millis(500));
        let mut reports = 0;
        for _ in 0..1000 {
            if let Some((fps, ms)) = w.push(Duration::from_millis(5)) {
                reports += 1;
                assert!((fps - 200.0).abs() < 1.0 && (ms - 5.0).abs() < 0.1);
            }
        }
        assert_eq!(reports, 10);
    }

    #[test]
    fn log_summary() {
        let mut l = FrameLog::default();
        for _ in 0..99 {
            l.push(Duration::from_millis(1));
        }
        l.push(Duration::from_millis(11));
        let (fps, med, p99, max) = l.summary().unwrap();
        assert!((fps - 1000.0 / 1.1).abs() < 1.0);
        assert!((med - 1.0).abs() < 1e-6 && (max - 11.0).abs() < 1e-6 && p99 <= 11.0);
    }

    #[test]
    fn profile_attributes_slow_frames_to_dominant_phase() {
        let mut p = FrameProfile::default();
        for _ in 0..98 {
            p.push(FrameSample { total: 800, acquire: 50, encode: 200, present: 100, ..Default::default() });
        }
        p.push(FrameSample { total: 9000, present: 8000, encode: 300, ..Default::default() });
        p.push(FrameSample { total: 6000, gap: 5500, new_snapshot: true, ..Default::default() });
        let r = p.report(2000);
        assert!(r.contains("Frames over 2.0 ms: 2 of 100"), "{r}");
        assert!(r.contains("'present': 1 frames") && r.contains("'gap': 1 frames"), "{r}");
        assert!(r.contains("with a new snapshot: 1"), "{r}");
        assert_eq!(p.len(), 100);
        let s = FrameSample { gap: 1, encode: 7, present: 3, ..Default::default() };
        assert_eq!(s.dominant(), ("encode", 7));
    }

    #[test]
    fn describe_handles_empty_and_orders() {
        assert!(describe_us(&[]).contains("n=0"));
        let d = describe_us(&[3000, 1000, 2000]);
        assert!(d.contains("p50 2.000") && d.contains("max 3.000"), "{d}");
    }
}
