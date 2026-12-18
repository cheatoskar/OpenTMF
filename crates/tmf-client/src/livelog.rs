//! Always-on performance recorder: one fixed-size ring of frame records per race session, written as a
//! small text file when the session ends. Nothing is printed or drawn per frame and nothing leaves the machine.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::time::Duration;

/// What ran in a frame besides drawing (set by the frame loop, see `redraw`).
pub mod mark {
    pub const TEXTURE: u32 = 1;
    pub const PIPELINE: u32 = 1 << 1;
    pub const BUFFER: u32 = 1 << 2;
    pub const BINDINGS: u32 = 1 << 3;
    pub const SIM_WAIT: u32 = 1 << 4;
    pub const SOUND: u32 = 1 << 5;
    pub const LOADING: u32 = 1 << 6;
    pub const MENU: u32 = 1 << 7;
    pub const SHOT: u32 = 1 << 8;
    pub const RESIZE: u32 = 1 << 9;
    /// The window had no focus or the race was paused; the frame is counted but kept out of the statistics.
    pub const ASIDE: u32 = 1 << 10;
    /// A new snapshot of the simulation arrived in this frame.
    pub const SNAPSHOT: u32 = 1 << 11;

    pub const NAMES: [(u32, &str); 12] = [
        (TEXTURE, "Texture upload"),
        (PIPELINE, "Pipeline creation"),
        (BUFFER, "Buffer reallocation"),
        (BINDINGS, "Texture bindings rebuilt"),
        (SIM_WAIT, "Waiting for sim thread"),
        (SOUND, "Sound"),
        (LOADING, "Loading"),
        (MENU, "Menu change"),
        (SHOT, "Screenshot"),
        (RESIZE, "Window size"),
        (ASIDE, "Focus/pause"),
        (SNAPSHOT, "new sim step"),
    ];

    pub fn describe(flags: u32) -> String {
        let v: Vec<&str> = NAMES.iter().filter(|(f, _)| flags & f != 0).map(|(_, n)| *n).collect();
        if v.is_empty() { "-".to_string() } else { v.join(", ") }
    }
}

/// Frame records kept per session (about 17 minutes at 500 FPS); older ones are overwritten.
pub const RING_FRAMES: usize = 1 << 19;
/// Files kept in the log folder.
const KEEP_FILES: usize = 60;
/// Sessions with fewer frames than this are not worth a file.
const MIN_FRAMES: usize = 200;

#[derive(Clone, Copy, Debug, Default)]
struct Rec {
    /// Microseconds since the session began (start of the frame).
    t_us: u64,
    total_us: u32,
    flags: u32,
    dom_us: u32,
    /// Index into [`PHASE_NAMES`] of the largest phase of the frame.
    dom: u8,
    /// Run segment for the display-time error; 0 = not measured (countdown, pause, replay speed other than 1).
    seg: u16,
    race_ms: i32,
    /// Displayed simulation time minus wall time in microseconds (only meaningful within one segment).
    err_us: i32,
}

/// Names of the frame phases in the order of `FrameSample::dominant`.
pub const PHASE_NAMES: [&str; 11] = [
    "Event loop/system",
    "Input",
    "Sim sync",
    "Logic/HUD",
    "Swapchain wait",
    "Menu/preparation",
    "Building commands",
    "Submit",
    "Present",
    "Scene preparation (particles)",
    "Follow-up (actions, settings)",
];

/// What the frame loop reports for one presented frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameInfo {
    pub total_us: u32,
    pub flags: u32,
    pub dom: u8,
    pub dom_us: u32,
    pub race_ms: i32,
    /// Start of the frame in microseconds since the session began.
    pub t_us: u64,
    /// Simulation time shown by this frame in microseconds, `None` when it cannot be compared with the wall clock.
    pub shown_sim_us: Option<i64>,
    /// Another attempt began (restart, respawn of the whole run): the error is measured anew.
    pub new_segment: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub track: String,
    pub resolution: [u32; 2],
    pub present_mode: String,
    pub gpu: String,
    pub settings: String,
    /// Which lightmap atlas the race shows (source, size, mood).
    pub lightmap: String,
    /// Local start time as `YYYY-MM-DD HH:MM:SS` and as `YYYYMMDD-HHMMSS` (file name).
    pub started_text: String,
    pub started_file: String,
}

pub struct LiveLog {
    meta: Meta,
    recs: Vec<Rec>,
    head: usize,
    total: u64,
    seg: u16,
    last_measured: bool,
}

impl LiveLog {
    pub fn new(meta: Meta) -> LiveLog {
        // Full size up front: doubling copied up to 8 MB inside a frame; the pages are touched only as frames come.
        LiveLog { meta, recs: Vec::with_capacity(RING_FRAMES), head: 0, total: 0, seg: 0, last_measured: false }
    }

    pub fn set_lightmap(&mut self, info: String) {
        self.meta.lightmap = info;
    }

    #[cfg(test)]
    pub fn frames(&self) -> u64 {
        self.total
    }

    pub fn push(&mut self, f: FrameInfo) {
        let mut rec = Rec {
            t_us: f.t_us,
            total_us: f.total_us,
            flags: f.flags,
            dom: f.dom,
            dom_us: f.dom_us,
            race_ms: f.race_ms,
            ..Rec::default()
        };
        match f.shown_sim_us {
            Some(sim) => {
                if !self.last_measured || f.new_segment {
                    self.seg = self.seg.wrapping_add(1).max(1);
                }
                rec.seg = self.seg;
                rec.err_us = (sim - f.t_us as i64).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                self.last_measured = true;
            }
            None => self.last_measured = false,
        }
        if self.recs.len() < RING_FRAMES {
            self.recs.push(rec);
        } else {
            self.recs[self.head] = rec;
            self.head = (self.head + 1) % RING_FRAMES;
        }
        self.total += 1;
    }

    /// Records in time order.
    fn ordered(&self) -> impl Iterator<Item = &Rec> {
        let (a, b) = self.recs.split_at(self.head);
        b.iter().chain(a.iter())
    }

    pub fn report(&self, reason: &str) -> String {
        let recs: Vec<Rec> = self.ordered().copied().collect();
        render_report(&self.meta, &recs, self.total, reason)
    }

    /// Writes the session file into `dir` and prunes old ones; returns the path (`None` for a session too short to matter).
    pub fn write(&self, dir: &Path, reason: &str) -> std::io::Result<Option<PathBuf>> {
        if self.recs.len() < MIN_FRAMES {
            return Ok(None);
        }
        std::fs::create_dir_all(dir)?;
        let name = format!("sitzung-{}-{}.txt", self.meta.started_file, slug(&self.meta.track));
        let path = dir.join(name);
        std::fs::write(&path, self.report(reason))?;
        prune(dir);
        Ok(Some(path))
    }
}

fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("sitzung-") && n.ends_with(".txt")))
        .collect();
    if files.len() <= KEEP_FILES {
        return;
    }
    files.sort();
    for p in &files[..files.len() - KEEP_FILES] {
        let _ = std::fs::remove_file(p);
    }
}

fn slug(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(40).collect();
    if t.is_empty() { "track".to_string() } else { t }
}

fn percentile(sorted: &[u32], p: f64) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

fn ms(us: u32) -> f64 {
    f64::from(us) / 1000.0
}

/// The first stretch of every measured segment is skipped: the simulation clock starts there and the first
/// ticks arrive late by construction.
const WARMUP_US: u64 = 300_000;

struct DisplayError {
    frames: usize,
    p50: u32,
    p99: u32,
    max: u32,
    step_p99: u32,
    step_max: u32,
    /// (error, time, race time) of the worst frames.
    worst: Vec<(u32, u64, i32)>,
}

/// Display-time error: the simulation time a frame shows against the ideal line (wall time), per segment with the
/// segment's median offset removed; all values in microseconds. `t_us` of a record is the time the frame was
/// handed to the swapchain.
fn display_error(recs: &[Rec]) -> Option<DisplayError> {
    let mut devs: Vec<u32> = Vec::new();
    let mut steps: Vec<u32> = Vec::new();
    let mut all: Vec<(u32, u64, i32)> = Vec::new();
    let mut i = 0;
    while i < recs.len() {
        if recs[i].seg == 0 {
            i += 1;
            continue;
        }
        let seg = recs[i].seg;
        let mut j = i;
        while j < recs.len() && recs[j].seg == seg {
            j += 1;
        }
        let t0 = recs[i].t_us + WARMUP_US;
        // Only frames of the statistics (not unfocused ones) define the line.
        let part: Vec<&Rec> = recs[i..j].iter().filter(|r| r.flags & mark::ASIDE == 0 && r.t_us >= t0).collect();
        if part.len() >= 8 {
            let mut e: Vec<i32> = part.iter().map(|r| r.err_us).collect();
            e.sort_unstable();
            let med = e[e.len() / 2];
            for r in &part {
                let d = r.err_us.abs_diff(med);
                devs.push(d);
                all.push((d, r.t_us, r.race_ms));
            }
            steps.extend(part.windows(2).map(|w| w[1].err_us.abs_diff(w[0].err_us)));
        }
        i = j;
    }
    if devs.is_empty() {
        return None;
    }
    devs.sort_unstable();
    steps.sort_unstable();
    all.sort_by_key(|e| std::cmp::Reverse(e.0));
    all.truncate(5);
    Some(DisplayError {
        frames: devs.len(),
        p50: percentile(&devs, 0.5),
        p99: percentile(&devs, 0.99),
        max: *devs.last().unwrap_or(&0),
        step_p99: percentile(&steps, 0.99),
        step_max: steps.last().copied().unwrap_or(0),
        worst: all,
    })
}

fn render_report(meta: &Meta, recs: &[Rec], total: u64, reason: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "OpenTMF performance log of a session (local only, nothing is transmitted)");
    let _ = writeln!(out, "Program version: {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, "Start (local time): {}", meta.started_text);
    let _ = writeln!(out, "Track: {}", meta.track);
    let _ = writeln!(out, "End: {reason}");
    let _ = writeln!(out, "Resolution: {}x{}   Present mode: {}", meta.resolution[0], meta.resolution[1], meta.present_mode);
    let _ = writeln!(out, "GPU: {}", meta.gpu);
    let _ = writeln!(out, "Settings: {}", meta.settings);
    if !meta.lightmap.is_empty() {
        let _ = writeln!(out, "{}", meta.lightmap);
    }

    let counted: Vec<&Rec> = recs.iter().filter(|r| r.flags & mark::ASIDE == 0).collect();
    let span_us = recs.last().map_or(0, |r| r.t_us + u64::from(r.total_us)) - recs.first().map_or(0, |r| r.t_us);
    let _ = writeln!(
        out,
        "Frames: {total} total, {} in the ring ({} in the statistics, {} without focus or while paused), span {:.1} s",
        recs.len(),
        counted.len(),
        recs.len() - counted.len(),
        span_us as f64 / 1e6
    );
    if counted.is_empty() {
        return out;
    }
    let mut sorted: Vec<u32> = counted.iter().map(|r| r.total_us).collect();
    sorted.sort_unstable();
    let sum: u64 = sorted.iter().map(|&t| u64::from(t)).sum();
    let median = percentile(&sorted, 0.5);
    let _ = writeln!(
        out,
        "Frame time ms: median {:.3}  p99 {:.3}  p99.9 {:.3}  maximum {:.3}   (average {:.0} FPS)",
        ms(median),
        ms(percentile(&sorted, 0.99)),
        ms(percentile(&sorted, 0.999)),
        ms(*sorted.last().unwrap_or(&0)),
        sorted.len() as f64 / (sum as f64 / 1e6)
    );
    let limit = median.saturating_mul(2);
    let outliers: Vec<&Rec> = counted.iter().copied().filter(|r| r.total_us > limit).collect();
    let over = |t: u32| sorted.iter().filter(|&&x| x > t).count();
    let _ = writeln!(
        out,
        "Outliers (> 2x median = {:.3} ms): {} ({:.2} %); over 4 ms: {}, over 8 ms: {}, over 16 ms: {}",
        ms(limit),
        outliers.len(),
        outliers.len() as f64 * 100.0 / counted.len() as f64,
        over(4000),
        over(8000),
        over(16_000)
    );

    if !outliers.is_empty() {
        let mut by_phase = [0usize; PHASE_NAMES.len()];
        let mut by_mark = [0usize; mark::NAMES.len()];
        for r in &outliers {
            by_phase[usize::from(r.dom).min(PHASE_NAMES.len() - 1)] += 1;
            for (i, (f, _)) in mark::NAMES.iter().enumerate() {
                if r.flags & f != 0 {
                    by_mark[i] += 1;
                }
            }
        }
        let list = |counts: &[usize], names: &mut dyn Iterator<Item = &str>| -> String {
            let mut v: Vec<(usize, &str)> = counts.iter().copied().zip(names).filter(|(n, _)| *n > 0).collect();
            v.sort_by_key(|e| std::cmp::Reverse(e.0));
            v.iter().map(|(n, name)| format!("{name} {n}")).collect::<Vec<_>>().join(", ")
        };
        let _ = writeln!(out, "Largest share of the outliers: {}", list(&by_phase, &mut PHASE_NAMES.iter().copied()));
        let _ = writeln!(out, "Outlier marks: {}", list(&by_mark, &mut mark::NAMES.iter().map(|(_, n)| *n)));
        let unexplained = outliers.iter().filter(|r| r.flags & !(mark::SNAPSHOT) == 0).count();
        let _ = writeln!(out, "Outliers without a mark: {unexplained}");
    }

    match display_error(recs) {
        Some(e) => {
            let _ = writeln!(
                out,
                "Display error (shown vs. ideal sim time, {} frames without the first 0.3 s): median {:.3} ms  p99 {:.3} ms  maximum {:.3} ms;  change from frame to frame p99 {:.3} ms, maximum {:.3} ms",
                e.frames,
                f64::from(e.p50) / 1000.0,
                f64::from(e.p99) / 1000.0,
                f64::from(e.max) / 1000.0,
                f64::from(e.step_p99) / 1000.0,
                f64::from(e.step_max) / 1000.0
            );
            let worst: Vec<String> =
                e.worst.iter().map(|(d, t, r)| format!("{:.3} ms at {:.3} s (race time {r} ms)", f64::from(*d) / 1000.0, *t as f64 / 1e6)).collect();
            let _ = writeln!(out, "Largest display errors: {}", worst.join("; "));
        }
        None => {
            let _ = writeln!(out, "Display error: no measurable frames (countdown, pause or playback at another speed)");
        }
    }

    if !outliers.is_empty() {
        const LISTED: usize = 120;
        let mut worst = outliers.clone();
        worst.sort_by_key(|r| std::cmp::Reverse(r.total_us));
        worst.truncate(LISTED);
        worst.sort_by_key(|r| r.t_us);
        let _ = writeln!(out, "\nOutliers (the {} worst, by time):", worst.len());
        let _ = writeln!(out, "  Time s | Race time ms | Frame ms | largest share (ms) | Marks");
        for r in worst {
            let _ = writeln!(
                out,
                "  {:7.3} | {:11} | {:8.3} | {} {:.3} | {}",
                r.t_us as f64 / 1e6,
                r.race_ms,
                ms(r.total_us),
                PHASE_NAMES[usize::from(r.dom).min(PHASE_NAMES.len() - 1)],
                ms(r.dom_us),
                mark::describe(r.flags & !mark::SNAPSHOT)
            );
        }
    }
    out
}

/// Marks for what the renderer did since the last frame.
pub fn marks_of(a: &tmf_render::activity::Activity) -> u32 {
    let mut m = 0;
    if a.textures > 0 {
        m |= mark::TEXTURE;
    }
    if a.pipelines > 0 {
        m |= mark::PIPELINE;
    }
    if a.buffers > 0 {
        m |= mark::BUFFER;
    }
    if a.bindings > 0 {
        m |= mark::BINDINGS;
    }
    if a.targets > 0 {
        m |= mark::RESIZE;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(t_us: u64, total_us: u32) -> FrameInfo {
        FrameInfo { total_us, t_us, ..Default::default() }
    }

    #[test]
    fn report_counts_outliers_against_twice_the_median() {
        let mut log = LiveLog::new(Meta { track: "A02-Race".into(), ..Default::default() });
        let mut t = 0u64;
        for i in 0..1000u32 {
            let total = if i == 500 { 9000 } else { 1000 };
            let mut f = frame(t, total);
            if i == 500 {
                f.flags = mark::TEXTURE;
                f.dom = 4;
                f.dom_us = 8500;
            }
            log.push(f);
            t += u64::from(total);
        }
        let r = log.report("Test");
        assert!(r.contains("median 1.000"), "{r}");
        assert!(r.contains("Outliers (> 2x median = 2.000 ms): 1 "), "{r}");
        assert!(r.contains("maximum 9.000"), "{r}");
        assert!(r.contains("Texture upload 1"), "{r}");
        assert!(r.contains("Swapchain wait 8.500"), "{r}");
    }

    #[test]
    fn frames_without_focus_stay_out_of_the_statistics() {
        let mut log = LiveLog::new(Meta::default());
        for i in 0..300u64 {
            let mut f = frame(i * 1000, 1000);
            if i == 150 {
                f.total_us = 5_000_000;
                f.flags = mark::ASIDE;
            }
            log.push(f);
        }
        let r = log.report("Test");
        assert!(r.contains("maximum 1.000"), "{r}");
        assert!(r.contains("1 without focus"), "{r}");
    }

    #[test]
    fn ring_overwrites_the_oldest_frames_and_keeps_time_order() {
        let mut log = LiveLog::new(Meta::default());
        for i in 0..(RING_FRAMES as u64 + 10) {
            log.push(frame(i, 1));
        }
        let first = log.ordered().next().map(|r| r.t_us);
        assert_eq!(first, Some(10));
        assert_eq!(log.ordered().count(), RING_FRAMES);
        assert_eq!(log.frames(), RING_FRAMES as u64 + 10);
    }

    #[test]
    fn display_error_is_zero_on_the_ideal_line_and_sees_a_stall() {
        let mut log = LiveLog::new(Meta::default());
        for i in 0..1000u64 {
            let t = i * 1000;
            let mut sim = t as i64 - 10_000;
            // The car stands still for 3 ms around frame 600 (late tick, no extrapolation).
            if (600..603).contains(&i) {
                sim = 600_000 - 10_000;
            }
            if i >= 603 {
                sim = t as i64 - 10_000;
            }
            log.push(FrameInfo { total_us: 1000, t_us: t, shown_sim_us: Some(sim), ..Default::default() });
        }
        let recs: Vec<Rec> = log.ordered().copied().collect();
        let e = display_error(&recs).unwrap();
        assert_eq!(e.frames, 1000 - 300);
        assert_eq!(e.p50, 0);
        assert_eq!(e.max, 2000);
        assert_eq!(e.step_max, 2000);
        assert_eq!(e.worst[0].0, 2000);
    }

    #[test]
    fn unmeasured_frames_split_segments() {
        let mut log = LiveLog::new(Meta::default());
        for i in 0..40u64 {
            let shown = if (10..20).contains(&i) { None } else { Some(i as i64 * 1000 + if i >= 20 { 777_000 } else { 0 }) };
            log.push(FrameInfo { total_us: 1000, t_us: i * 1000, shown_sim_us: shown, ..Default::default() });
        }
        let recs: Vec<Rec> = log.ordered().copied().collect();
        // Different offsets before and after the pause must not count as an error.
        let max = display_error(&recs).map_or(0, |e| e.max);
        assert_eq!(max, 0);
    }

    #[test]
    fn write_creates_the_file_and_skips_tiny_sessions() {
        let dir = std::env::temp_dir().join(format!("tmf-livelog-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut log = LiveLog::new(Meta { track: "A 02/x".into(), started_file: "19700101-000000".into(), ..Default::default() });
        for i in 0..50u64 {
            log.push(frame(i * 1000, 1000));
        }
        assert_eq!(log.write(&dir, "Test").unwrap(), None);
        for i in 50..400u64 {
            log.push(frame(i * 1000, 1000));
        }
        let p = log.write(&dir, "Test").unwrap().expect("file");
        assert!(p.file_name().unwrap().to_string_lossy().starts_with("sitzung-19700101-000000-A_02_x"));
        assert!(std::fs::read_to_string(&p).unwrap().contains("Track: A 02/x"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
