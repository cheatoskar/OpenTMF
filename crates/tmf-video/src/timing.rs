//! Deterministic sub-frame schedule. Frame i is sampled at `start + i / fps`; the physics keeps its
//! own 10 ms tick and the export only samples it at these fixed times.
//!
//! Model (from the game / TMVS): a video frame is the box average of K renders. Without motion
//! blur all K sit at the frame time and differ by a sub-pixel offset on an n x n grid
//! (`(i + 0.5) / n - 0.5` pixels). With motion blur sub-frame j sits at `t_f + j / (fps * K)`
//! (shutter opens at the frame time and runs forward); with a shutter angle below 360 only the
//! first `K * angle / 360` sub-frames exist. Every sub-frame also takes one grid cell.

use crate::settings::{ExportSettings, Rational, ShutterPhase};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubFrame {
    pub frame: u64,
    pub index: u32,
    pub count: u32,
    /// Timeline position of this sample in seconds.
    pub time_s: f64,
    /// Nominal time of the video frame.
    pub frame_time_s: f64,
    /// Sub-pixel shift of the projection in pixels, each within (-0.5, 0.5).
    pub jitter_px: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct FramePlan {
    start_s: f64,
    fps: Rational,
    frames: u64,
    grid: u32,
    blur: Option<(u32, u32, ShutterPhase)>,
    plain_count: u32,
    stride: u32,
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

impl FramePlan {
    pub fn new(s: &ExportSettings) -> Self {
        let n = s.supersample.max(1);
        let cells = n * n;
        // Coprime stride near the golden ratio so neighbouring time steps get distant grid cells.
        let mut stride = ((f64::from(cells) * 0.618_033_988_7).round() as u32).max(1);
        while gcd(stride, cells) != 1 {
            stride += 1;
        }
        Self {
            start_s: s.start_s,
            fps: s.fps,
            frames: s.frame_count(),
            grid: n,
            blur: s.motion_blur.map(|m| (m.subframes.max(1), s.sub_frames_per_frame(), m.phase)),
            plain_count: cells,
            stride,
        }
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn sub_frames_per_frame(&self) -> u32 {
        self.blur.map_or(self.plain_count, |b| b.1)
    }

    pub fn frame_time(&self, frame: u64) -> f64 {
        self.start_s + frame as f64 * f64::from(self.fps.den) / f64::from(self.fps.num)
    }

    pub fn sub_frame(&self, frame: u64, index: u32) -> SubFrame {
        let tf = self.frame_time(frame);
        let frame_dt = f64::from(self.fps.den) / f64::from(self.fps.num);
        let cells = self.grid * self.grid;
        let (count, time, cell) = match self.blur {
            None => (self.plain_count, tf, index % cells),
            Some((total, active, phase)) => {
                let step = frame_dt / f64::from(total);
                let shift = match phase {
                    ShutterPhase::Forward => 0.0,
                    ShutterPhase::Centered => -0.5 * step * f64::from(active - 1),
                };
                // With every cell used (active == n^2) this is TMVS' plain row-major order; otherwise the
                // coprime stride spreads the used cells over the grid instead of filling the first rows.
                let cell = if active == cells { index % cells } else { (index * self.stride) % cells };
                (active, tf + shift + f64::from(index) * step, cell)
            }
        };
        let n = self.grid;
        let off = |i: u32| if n == 1 { 0.0 } else { (i as f32 + 0.5) / n as f32 - 0.5 };
        SubFrame {
            frame,
            index,
            count,
            time_s: time,
            frame_time_s: tf,
            jitter_px: [off(cell % n), off(cell / n)],
        }
    }

    pub fn sub_frames(&self, frame: u64) -> impl Iterator<Item = SubFrame> + '_ {
        (0..self.sub_frames_per_frame()).map(move |i| self.sub_frame(frame, i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::MotionBlur;

    fn plan(f: impl FnOnce(&mut ExportSettings)) -> FramePlan {
        let mut s = ExportSettings { fps: Rational::new(50, 1), duration_s: 1.0, start_s: 2.0, ..Default::default() };
        f(&mut s);
        FramePlan::new(&s)
    }

    #[test]
    fn frame_times_are_exact() {
        let p = plan(|_| {});
        assert_eq!(p.frames(), 50);
        assert!((p.frame_time(0) - 2.0).abs() < 1e-12);
        assert!((p.frame_time(25) - 2.5).abs() < 1e-12);
        let ntsc = plan(|s| s.fps = Rational::new(30000, 1001));
        assert!((ntsc.frame_time(30000) - (2.0 + 1001.0)).abs() < 1e-6);
    }

    #[test]
    fn supersample_grid_is_centred_and_complete() {
        let p = plan(|s| s.supersample = 3);
        let subs: Vec<_> = p.sub_frames(0).collect();
        assert_eq!(subs.len(), 9);
        assert!(subs.iter().all(|s| s.time_s == subs[0].time_s));
        let sum: [f32; 2] = subs.iter().fold([0.0; 2], |a, s| [a[0] + s.jitter_px[0], a[1] + s.jitter_px[1]]);
        assert!(sum[0].abs() < 1e-5 && sum[1].abs() < 1e-5);
        let mut cells: Vec<_> = subs.iter().map(|s| ((s.jitter_px[0] * 6.0).round() as i32, (s.jitter_px[1] * 6.0).round() as i32)).collect();
        cells.sort();
        cells.dedup();
        assert_eq!(cells.len(), 9);
        assert!(subs.iter().all(|s| s.jitter_px.iter().all(|j| j.abs() < 0.5)));
    }

    #[test]
    fn no_supersampling_has_no_jitter() {
        let p = plan(|_| {});
        let s = p.sub_frame(3, 0);
        assert_eq!((s.count, s.jitter_px), (1, [0.0, 0.0]));
    }

    #[test]
    fn motion_blur_runs_forward_and_respects_shutter() {
        let p = plan(|s| s.motion_blur = Some(MotionBlur { subframes: 8, shutter_angle_deg: 180.0, phase: ShutterPhase::Forward }));
        let subs: Vec<_> = p.sub_frames(10).collect();
        assert_eq!(subs.len(), 4);
        assert!((subs[0].time_s - p.frame_time(10)).abs() < 1e-12);
        let step = 1.0 / 50.0 / 8.0;
        assert!((subs[3].time_s - (p.frame_time(10) + 3.0 * step)).abs() < 1e-12);
        assert!(subs[3].time_s < p.frame_time(11));
    }

    #[test]
    fn centered_shutter_straddles_the_frame_time() {
        let p = plan(|s| s.motion_blur = Some(MotionBlur { subframes: 4, shutter_angle_deg: 360.0, phase: ShutterPhase::Centered }));
        let subs: Vec<_> = p.sub_frames(0).collect();
        assert!(subs[0].time_s < p.frame_time(0) && subs[3].time_s > p.frame_time(0));
        let mid = (subs[0].time_s + subs[3].time_s) / 2.0;
        assert!((mid - p.frame_time(0)).abs() < 1e-12);
    }

    #[test]
    fn partial_shutter_spreads_jitter_over_the_grid() {
        let p = plan(|s| {
            s.supersample = 2;
            s.motion_blur = Some(MotionBlur { subframes: 4, shutter_angle_deg: 180.0, phase: ShutterPhase::Forward });
        });
        let subs: Vec<_> = p.sub_frames(0).collect();
        assert_eq!(subs.len(), 2);
        let mean_y: f32 = subs.iter().map(|s| s.jitter_px[1]).sum::<f32>() / subs.len() as f32;
        assert!(mean_y.abs() < 0.2, "used cells must not all sit in the first row");
    }

    #[test]
    fn blur_with_matching_grid_matches_tmvs_order() {
        let p = plan(|s| {
            s.supersample = 2;
            s.motion_blur = Some(MotionBlur { subframes: 4, shutter_angle_deg: 360.0, phase: ShutterPhase::Forward });
        });
        let subs: Vec<_> = p.sub_frames(0).collect();
        assert_eq!(subs[0].jitter_px, [-0.25, -0.25]);
        assert_eq!(subs[1].jitter_px, [0.25, -0.25]);
        assert_eq!(subs[2].jitter_px, [-0.25, 0.25]);
    }

    #[test]
    fn blur_with_other_counts_covers_all_cells() {
        let p = plan(|s| {
            s.supersample = 3;
            s.motion_blur = Some(MotionBlur { subframes: 9 + 7, shutter_angle_deg: 360.0, phase: ShutterPhase::Forward });
        });
        let mut cells: Vec<_> = p.sub_frames(0).take(9).map(|s| ((s.jitter_px[0] * 6.0).round() as i32, (s.jitter_px[1] * 6.0).round() as i32)).collect();
        cells.sort();
        cells.dedup();
        assert_eq!(cells.len(), 9);
    }
}
