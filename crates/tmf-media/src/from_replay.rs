//! The clip the original gives a replay that carries none (analysis of the original executable): a time
//! track, a game camera track, the clips of the track's group where the ghost ran through their zones, one track per ghost.
//! The group is the race end's (challenge + 0x188) and only without one that of the race (+ 0x184).

use std::collections::HashMap;

use tmf_gbx::mediatracker::{Block, Clip, ClipGroup, TimeKey, Track};

use crate::edit;

/// One ghost of the replay as its recorded samples tell it.
#[derive(Clone, Debug, Default)]
pub struct Ghost {
    pub name: String,
    /// Node index of the ghost in the replay.
    pub node: u32,
    /// Seconds from one sample to the next.
    pub period: f32,
    pub positions: Vec<[f32; 3]>,
}

impl Ghost {
    /// analysis of the original executable.
    pub fn duration(&self) -> f32 {
        self.positions.len() as f32 * self.period
    }
}

/// Track names, already in the game's language.
#[derive(Clone, Debug)]
pub struct Names {
    pub time: String,
    pub camera: String,
    /// With `%1` for the ghost's name.
    pub ghost: String,
}

/// Blocks, their keys and corners the clips of the group may bring in together; no real track comes near it.
const MAX_BROUGHT: usize = 200_000;

/// The point of the car the zones look at lies this far above its origin.
const RAISE: f32 = 0.6;

/// analysis of the original executable: when the ghost enters which zone. A zone does not fire twice in
/// a row; its conditions are not asked.
pub fn trigger_times(group: &ClipGroup, ghost: &Ghost, cell: [f32; 3]) -> Vec<(f32, usize)> {
    // A made-up replay can have millions of cells and samples.
    let mut zones: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
    for (k, t) in group.triggers.iter().enumerate() {
        for c in &t.coords {
            let of = zones.entry(*c).or_default();
            if of.last() != Some(&k) {
                of.push(k);
            }
        }
    }
    let mut out = Vec::new();
    let mut last = None;
    for (i, p) in ghost.positions.iter().enumerate() {
        let c = crate::cell_of([p[0], p[1] + RAISE, p[2]], cell);
        if let Some(k) = zones.get(&c).and_then(|of| of.iter().copied().find(|k| last != Some(*k))) {
            out.push((i as f32 * ghost.period, k));
            last = Some(k);
        }
    }
    out
}

fn track(name: &str, block: Block) -> Track {
    Track { name: name.into(), keep_playing: false, blocks: vec![block], extra: [0, 0] }
}

pub fn clip(ghosts: &[Ghost], group: Option<&ClipGroup>, cell: [f32; 3], names: &Names) -> Option<Clip> {
    let first = ghosts.first()?;
    let end = first.duration();
    let key = |t| TimeKey { time: t, value: t, tangent: 1.0 };
    let mut tracks = vec![
        track(&names.time, Block::Time { keys: vec![key(0.0), key(end)] }),
        track(&names.camera, Block::CameraGame { start: 0.0, end, camera: edit::DEFAULT_CAMERA.into(), clip_ent_id: -1 }),
    ];
    if let Some(group) = group {
        let times = trigger_times(group, first, cell);
        let weight = |b: &Block| match b {
            Block::Triangles2D(t) | Block::Triangles3D(t) => t.positions.len() + t.triangles.len(),
            b => crate::overview::key_count(b),
        };
        let weights: Vec<usize> = group.clips.iter().map(|c| 1 + c.tracks.iter().map(|t| 1 + t.blocks.iter().map(|b| 1 + weight(b)).sum::<usize>()).sum::<usize>()).collect();
        let mut room = MAX_BROUGHT;
        for (n, &(t, k)) in times.iter().enumerate() {
            let Some(c) = group.clips.get(k) else { continue };
            let Some(left) = room.checked_sub(weights[k]) else { break };
            room = left;
            let keeps = c.tracks.iter().any(|t| t.keep_playing);
            let last = c.tracks.iter().flat_map(|t| &t.blocks).map(|b| b.range().1).fold(0.0, f32::max);
            let next = times.get(n + 1).map_or(f32::MAX, |(t, _)| *t);
            let stop = if keeps { f32::MAX } else { t + last }.min(next).min(end);
            if t >= stop {
                continue;
            }
            for mut tr in c.tracks.clone() {
                tr.blocks.retain_mut(|b| edit::cut(b, 0.0, stop - t));
                for b in &mut tr.blocks {
                    edit::shift(b, t);
                }
                if tr.keep_playing
                    && let Some(b) = tr.blocks.last_mut()
                {
                    edit::extend(b, stop);
                }
                tr.keep_playing = false;
                tracks.push(tr);
            }
        }
    }
    tracks.extend(ghosts.iter().map(|g| ghost_track(g, end, names)));
    Some(Clip { name: String::new(), tracks, local_player_clip_ent_index: 0 })
}

/// `CGameCtnMediaTrack` of a analysis of the original executable.
fn ghost_track(g: &Ghost, end: f32, names: &Names) -> Track {
    let block = Block::Ghost { start: 0.0, end, ghost_node: g.node, inline: false, offset: 0.0, ghost_raw: Vec::new() };
    track(&names.ghost.replace("%1", &g.name), block)
}

/// What the original adds to the own clip of a replay of game version 0.1.9 (analysis of the original executable):
/// a track for every ghost, as long as the clip.
pub fn add_ghosts(clip: &mut Clip, ghosts: &[Ghost], names: &Names) {
    let end = clip.tracks.iter().filter_map(|t| t.blocks.last()).map(|b| b.range().1).fold(0.0, f32::max);
    clip.tracks.extend(ghosts.iter().map(|g| ghost_track(g, end, names)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{BlockKind, new_block};
    use tmf_gbx::mediatracker::ClipTrigger;

    const CELL: [f32; 3] = [32.0, 8.0, 32.0];

    fn names() -> Names {
        Names { time: "Time".into(), camera: "Camera".into(), ghost: "Ghost:%1".into() }
    }

    /// Runs along x with 32 m/s: one cell per second.
    fn ghost(seconds: usize) -> Ghost {
        Ghost { name: "a".into(), node: 1, period: 0.1, positions: (0..seconds * 10).map(|i| [i as f32 * 3.2 + 0.1, 0.0, 1.0]).collect() }
    }

    fn zone(x: &[i32]) -> ClipTrigger {
        ClipTrigger { coords: x.iter().map(|x| [*x, 0, 0]).collect(), ..Default::default() }
    }

    fn cam(len: f32, keep: bool) -> Clip {
        let t = Track { name: "cam".into(), keep_playing: keep, blocks: vec![new_block(BlockKind::CameraCustom, 0.0, len)], extra: [0, 0] };
        Clip { tracks: vec![t], ..Default::default() }
    }

    #[test]
    fn a_replay_without_zones_gets_time_camera_and_ghost() {
        let c = clip(&[ghost(10)], None, CELL, &names()).unwrap();
        let n: Vec<&str> = c.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(n, ["Time", "Camera", "Ghost:a"]);
        assert!(c.tracks.iter().all(|t| t.blocks[0].range() == (0.0, 10.0)));
        assert!(clip(&[], None, CELL, &names()).is_none());
    }

    #[test]
    fn zone_clips_run_until_the_next_one_or_their_end() {
        let g = ClipGroup { clips: vec![cam(5.0, false), cam(1.0, true), cam(1.0, false)], triggers: vec![zone(&[2]), zone(&[4]), zone(&[8])] };
        let c = clip(&[ghost(10)], Some(&g), CELL, &names()).unwrap();
        let r: Vec<(f32, f32)> = c.tracks[2..5].iter().map(|t| t.blocks[0].range()).collect();
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
        assert!(near(r[0], (2.0, 4.0)), "cut at the next zone: {r:?}");
        assert!(near(r[1], (4.0, 8.0)), "keeps playing until the next zone: {r:?}");
        assert!(near(r[2], (8.0, 9.0)), "its own end: {r:?}");
        assert_eq!(c.tracks.len(), 6);
        assert!(c.tracks.iter().all(|t| !t.keep_playing));
    }

    #[test]
    fn a_zone_fires_again_only_after_another_one() {
        let g = ClipGroup { clips: vec![Clip::default(); 2], triggers: vec![zone(&[1, 3, 5]), zone(&[4])] };
        let t: Vec<usize> = trigger_times(&g, &ghost(8), CELL).into_iter().map(|x| x.1).collect();
        assert_eq!(t, [0, 1, 0]);
    }
}
