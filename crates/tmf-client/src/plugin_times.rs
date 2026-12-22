//! GPU times per pass for plugins (`gpu_times`): the renderer's scene sections and the TMVS chain's profiler under the
//! names opentmf_plugin.h lists, as averages per frame over a short window.

use std::time::{Duration, Instant};
use tmf_render::{GpuTimings, TmvsPassTime};

const WINDOW: Duration = Duration::from_millis(250);

pub struct PluginTimes {
    since: Instant,
    /// Frame-weighted sums: opaque, dynamic, sky, transparent, resolve, whole pass, post.
    sum: [f64; 7],
    frames: u32,
}

impl PluginTimes {
    pub fn new() -> PluginTimes {
        PluginTimes { since: Instant::now(), sum: [0.0; 7], frames: 0 }
    }

    pub fn add(&mut self, t: &GpuTimings) {
        let v = [t.opaque_ms, t.dynamic_ms, t.sky_ms, t.transparent_ms, t.resolve_ms, t.total_ms, t.post_ms];
        for (s, x) in self.sum.iter_mut().zip(v) {
            *s += x * f64::from(t.frames);
        }
        self.frames += t.frames;
    }

    /// The finished window's passes; `tmvs` is asked only then.
    pub fn take(&mut self, tmvs: impl FnOnce() -> Option<Vec<TmvsPassTime>>) -> Option<Vec<(String, f32)>> {
        if self.since.elapsed() < WINDOW || self.frames == 0 {
            return None;
        }
        let mean = self.sum.map(|s| s / f64::from(self.frames));
        *self = PluginTimes::new();
        let mut out = scene_passes(&mean);
        out.extend(tmvs().iter().flat_map(|l| tmvs_passes(l)));
        Some(out)
    }
}

fn scene_passes(mean: &[f64; 7]) -> Vec<(String, f32)> {
    let [sections @ .., all, post] = mean;
    let mut out: Vec<(&str, f64)> = ["scene/opaque", "scene/dynamic", "scene/sky", "scene/transparent", "scene/resolve"].into_iter().zip(*sections).collect();
    // Without timestamps inside passes only the whole pass is known.
    if sections.iter().all(|s| *s == 0.0) {
        out = vec![("scene/all", *all)];
    }
    out.push(("scene/post", *post));
    out.into_iter().filter(|p| p.1 > 0.0).map(|(n, ms)| (n.to_string(), ms as f32)).collect()
}

/// Per frame: a pass that runs several times counts as often, one that skips frames less.
fn tmvs_passes(list: &[TmvsPassTime]) -> Vec<(String, f32)> {
    let frames = list.iter().find(|p| p.label == "chain").or_else(|| list.iter().find(|p| p.label == "pack")).map_or(0, |p| p.frames);
    if frames == 0 {
        return Vec::new();
    }
    list.iter()
        .filter_map(|p| Some((public_name(&p.label)?, (p.ms * f64::from(p.frames) / f64::from(frames)) as f32)))
        .collect()
}

/// `None` for the profiler's own sums.
fn public_name(label: &str) -> Option<String> {
    if matches!(label, "chain" | "pack") {
        return None;
    }
    if let Some(p) = label.strip_prefix("host:") {
        return Some(format!("host/{p}"));
    }
    Some(match label.strip_prefix("pack:") {
        Some(p) => match p.strip_prefix("pack ").and_then(|r| r.split_once(' ')) {
            Some((id, pass)) => format!("pack/{id}/{pass}"),
            None => format!("host/{p}"),
        },
        None => format!("tmvs/{}", label.strip_prefix("PS_").unwrap_or(label)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(label: &str, ms: f64, frames: u32) -> TmvsPassTime {
        TmvsPassTime { label: label.into(), ms, p10_ms: ms, frames }
    }

    #[test]
    fn labels_become_public_names_with_times_per_frame() {
        let l = [
            p("host:casters-near", 1.0, 5),
            p("pack:depth copy", 0.5, 10),
            p("PS_LinearDepth", 0.25, 10),
            p("PS_BilateralBlur", 0.125, 40),
            p("sky-env", 0.5, 10),
            p("pack:pack tmvs-full bloom-down-1", 0.75, 10),
            p("chain", 9.0, 10),
            p("pack", 9.0, 10),
        ];
        let want = [
            ("host/casters-near", 0.5),
            ("host/depth copy", 0.5),
            ("tmvs/LinearDepth", 0.25),
            ("tmvs/BilateralBlur", 0.5),
            ("tmvs/sky-env", 0.5),
            ("pack/tmvs-full/bloom-down-1", 0.75),
        ];
        assert_eq!(tmvs_passes(&l), want.map(|(n, ms)| (n.to_string(), ms)));
        assert!(tmvs_passes(&l[..2]).is_empty(), "no finished frame yet");
    }

    #[test]
    fn scene_sections_or_the_whole_pass() {
        let names = |v: &[f64; 7]| scene_passes(v).into_iter().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(names(&[1.0, 0.1, 0.2, 0.3, 0.4, 2.0, 0.5]), ["scene/opaque", "scene/dynamic", "scene/sky", "scene/transparent", "scene/resolve", "scene/post"]);
        assert_eq!(names(&[0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0]), ["scene/all"]);
    }
}
