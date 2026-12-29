//! A recorded race with game modes (`mod_tape`) as an opponent, on tracks that bring these modes themselves. It drives as
//! it was driven, through portals from one place to the other, and shows its portals; nothing else knows of it.

#[cfg(feature = "fv")]
use std::path::Path;

#[cfg(feature = "fv")]
use glam::{Quat, Vec3};
#[cfg(feature = "fv")]
use tmf_modes::portals::{Board, Change};
#[cfg(feature = "fv")]
use tmf_modes::run::Run;
#[cfg(feature = "fv")]
use tmf_scene::TICK_MS;

#[cfg(feature = "fv")]
use crate::modes::portal::Rigid;
#[cfg(feature = "fv")]
use crate::modes::portal::view::{Door, doors};

/// Whether a run with the modes `ran` is an opponent on a track that asks for `asked`: it had all of them. Where the track
/// asks for none, the modes were the driver's own choice.
pub fn fits<'a, S: AsRef<str>>(ran: impl IntoIterator<Item = &'a str>, asked: &[S]) -> bool {
    let ran: Vec<&str> = ran.into_iter().collect();
    !asked.is_empty() && asked.iter().all(|a| ran.contains(&a.as_ref()))
}

/// The time a replay has in the lists of opponents of a track that asks for `asked`.
pub fn time<S: AsRef<str>>(r: &tmf_library::ReplayEntry, asked: &[S]) -> Option<u32> {
    match &r.mods {
        None => r.time_ms,
        Some(m) => m.time_ms.filter(|_| fits(m.modes.split(' '), asked)),
    }
}

/// Race time that a record may leave out between two rows (ticks).
#[cfg(feature = "fv")]
const MOST_MISSING: usize = 100;
#[cfg(feature = "fv")]
const MOST_SPLITS: usize = 10_000;

#[cfg(feature = "fv")]
#[derive(Clone, Copy)]
struct Tick {
    slot: u32,
    position: Vec3,
    rotation: Quat,
    velocity: Vec3,
}

/// The last attempt of the first driver, a tick for every 10 ms of race time.
#[cfg(feature = "fv")]
pub struct Past {
    ticks: Vec<Tick>,
    /// By the first tick behind the portal.
    jumps: Vec<(usize, Rigid)>,
    /// From that tick on.
    gates: Vec<(usize, Change)>,
    pub splits: Vec<u32>,
    pub finish_ms: Option<u32>,
}

#[cfg(feature = "fv")]
impl Past {
    /// `None`: nothing was driven, or the record makes no sense.
    pub fn of(run: &Run) -> Option<Past> {
        let player = run.players.first()?;
        // A part goes on after a pause; an attempt begins at 0.
        let from = player.parts.iter().rposition(|p| p.rows.get(1) == Some(&0)).unwrap_or(0);
        let mut p = Past::nothing();
        let mut passed = None;
        let rows = player.parts[from..].iter().flat_map(|part| (part.start..).zip(part.rows.chunks_exact(run.words)));
        for (slot, row) in rows {
            let time = row[1];
            let i = (time / TICK_MS) as usize;
            let s = crate::mod_tape::unpack(row, slot, player).0.snap;
            let rotation = Quat::from_array(s.car.rotation);
            let rotation = if rotation.length_squared() > 1e-6 { rotation.normalize() } else { Quat::IDENTITY };
            let tick = Tick { slot, position: s.car.position.into(), rotation, velocity: s.car.linear_velocity.into() };
            if i < p.ticks.len() {
                // The start holds the car, or its clock begins again.
                if i == 0 {
                    (p, passed) = (Past { ticks: vec![tick], ..Past::nothing() }, None);
                }
                continue;
            }
            if i > p.ticks.len() + MOST_MISSING {
                return None;
            }
            if let Some(last) = p.ticks.last() {
                let jump = run.jump(0, last.slot, slot).map(|j| crate::mod_tape::motion_of(&j.motion));
                p.jumps.extend(jump.map(|m| (i, m)));
            }
            let before = p.ticks.last().copied().unwrap_or(tick);
            p.ticks.resize(i, before);
            p.ticks.push(tick);
            let now = s.checkpoints_collected.saturating_add(s.laps_completed);
            let new = now.saturating_sub(passed.replace(now).unwrap_or(now));
            if s.race_completed {
                p.finish_ms = Some(s.finish_time_ms.unwrap_or(time));
                p.splits.extend(p.finish_ms);
                break;
            }
            for _ in 0..new {
                if p.splits.len() < MOST_SPLITS {
                    p.splits.push(time);
                }
            }
        }
        let ticks = &p.ticks;
        p.gates = run.gates.iter().map(|(slot, c)| (ticks.partition_point(|t| t.slot < *slot), *c)).filter(|(i, _)| *i < ticks.len()).collect();
        (!p.ticks.is_empty()).then_some(p)
    }

    fn nothing() -> Past {
        Past { ticks: Vec::new(), jumps: Vec::new(), gates: Vec::new(), splits: Vec::new(), finish_ms: None }
    }

    fn end_ms(&self) -> f64 {
        self.finish_ms.map_or((self.ticks.len() - 1) as f64 * f64::from(TICK_MS), f64::from)
    }

    /// `None` after the finish, or where the record ends.
    pub fn pose_at(&self, race_ms: f64) -> Option<(Vec3, Quat)> {
        if race_ms > self.end_ms() {
            return None;
        }
        let last = self.ticks.len() - 1;
        let t = (race_ms / f64::from(TICK_MS)).clamp(0.0, last as f64);
        let i = t as usize;
        let f = (t - i as f64) as f32;
        let (a, b) = (&self.ticks[i], &self.ticks[(i + 1).min(last)]);
        let (mut to, mut turned) = (b.position, b.rotation);
        if let Ok(k) = self.jumps.binary_search_by_key(&(i + 1), |j| j.0) {
            // On this side of the portal until the tick behind it.
            let m = &self.jumps[k].1;
            let back = Rigid { rot: m.rot.inverse(), from: m.to, to: m.from };
            (to, turned) = (back.point(to), back.rot * turned);
        } else if a.position.distance(b.position) > 1.0 + 2.0 * a.velocity.length().max(b.velocity.length()) * TICK_MS as f32 / 1000.0 {
            // Back at a checkpoint.
            (to, turned) = (a.position, a.rotation);
        }
        if a.rotation.dot(turned) < 0.0 {
            turned = -turned;
        }
        Some((a.position.lerp(to, f), a.rotation.lerp(turned, f)))
    }

    /// The portals that stood then.
    pub fn doors_at(&self, race_ms: f64) -> Vec<Door> {
        if race_ms > self.end_ms() {
            return Vec::new();
        }
        let now = (race_ms.max(0.0) / f64::from(TICK_MS)) as usize;
        let mut board = Board::default();
        for (_, c) in &self.gates[..self.gates.partition_point(|(i, _)| *i <= now)] {
            board.apply(c, None);
        }
        doors(&board)
    }
}

/// The run in `file`, a recorded race with modes, if it is one for the current race.
#[cfg(feature = "fv")]
pub fn load(file: &tmf_replay::ReplayFile, path: &Path, asked: &[&str]) -> Result<Past, String> {
    let refused = || Err("a run with game modes is no opponent on this track".to_string());
    if asked.is_empty() {
        return refused();
    }
    let run = crate::mod_play::record(file).ok_or("the replay has no record of the race")??;
    let modes = toml::from_str::<tmf_modes::options::RaceModes>(&run.modes).unwrap_or_default();
    if !fits(modes.modes.iter().map(String::as_str), asked) {
        return refused();
    }
    Past::of(&run).ok_or_else(|| format!("{}: nothing was driven", path.display()))
}

#[cfg(all(test, feature = "fv"))]
mod tests {
    use super::*;
    use crate::mod_tape::{Pedals, WORDS, motion_words, pack};
    use crate::modes::portal::view::player_look;
    use crate::sim_thread::Frame;
    use tmf_modes::portals::Gate;
    use tmf_modes::run::{Jump, Part, Player};

    /// 30 m/s along z; behind the portal at `jump` 500 m further on in x.
    fn row(tick: u32, jump: u32, finish: u32) -> [u32; WORDS] {
        let mut f = Frame::default();
        let s = &mut f.snap;
        (s.tick, s.race_time_ms) = (tick.into(), u64::from(tick) * 10);
        s.car.position = [if tick < jump { 0.0 } else { 500.0 }, 1.0, 0.3 * tick as f32];
        s.car.rotation = [0.0, 0.0, 0.0, 1.0];
        s.car.linear_velocity = [0.0, 0.0, 30.0];
        s.checkpoints_collected = tick / 40;
        (s.race_completed, s.finish_time_ms) = (tick >= finish, (tick >= finish).then_some(finish * 10 - 7));
        pack(&f, Pedals::default())
    }

    /// An attempt that was given up, and one of 150 ticks in two parts to the finish at tick 140.
    fn race() -> Run {
        let part = |start: u32, ticks: std::ops::Range<u32>| Part { start, rows: ticks.flat_map(|t| row(t, 61, 140)).collect() };
        let gate = |x: f32| Gate::new([x, 1.0, 18.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]).unwrap();
        let change = |slot, tick, gate| Change { owner: 0, slot, tick, gate };
        let motion = motion_words(&Rigid { rot: Quat::IDENTITY, from: Vec3::ZERO, to: Vec3::X * 500.0 });
        let jumps = vec![Jump { slot: 61, motion }, Jump { slot: 200 + 61, motion }];
        let gates = vec![
            (10, change(0, 1, Some(gate(0.0)))), (12, change(1, 2, Some(gate(500.0)))),
            (200, change(0, 1, None)), (200, change(1, 2, None)),
            (230, change(0, 3, Some(gate(0.0)))), (240, change(1, 4, Some(gate(500.0)))),
        ];
        // The start is held for a while.
        let parts = vec![part(0, 0..90), part(200, 0..100), part(300, 100..150)];
        Run { words: WORDS, players: vec![Player { parts, jumps, ..Default::default() }], gates, ..Default::default() }
    }

    #[test]
    fn only_with_the_modes_the_track_asks_for() {
        assert!(fits(["portal"], &["portal"]) && fits(["machines", "portal", "items"], &["portal", "machines"]));
        assert!(!fits(["portal"], &["portal", "machines"]) && !fits(["items"], &["portal"]));
        assert!(!fits::<&str>(["portal"], &[]), "the driver's own choice on an ordinary track");
    }

    #[test]
    fn the_last_attempt_drives_as_it_was_driven() {
        let run = race();
        let p = Past::of(&run).unwrap();
        assert_eq!((p.ticks.len(), p.finish_ms, p.splits.as_slice()), (141, Some(1393), &[400, 800, 1200, 1393][..]));
        for t in (0..=139).filter(|t| *t != 60) {
            let at = p.pose_at(f64::from(t) * 10.0).unwrap().0;
            assert_eq!(at, Vec3::new(if t < 61 { 0.0 } else { 500.0 }, 1.0, 0.3 * t as f32), "{t}");
        }
        assert!(p.pose_at(1393.0).is_some() && p.pose_at(1394.0).is_none());
        // Nothing in between the portals.
        for f in 0..=20 {
            let at = p.pose_at(600.0 + 0.5 * f64::from(f)).unwrap().0;
            assert!(at.x == if f < 20 { 0.0 } else { 500.0 } && (at.z - 18.0 - 0.015 * f as f32).abs() < 1e-3, "{at}");
        }
        // Without a finish up to the end of the record.
        let mut open = race();
        open.players[0].parts.truncate(2);
        let p = Past::of(&open).unwrap();
        assert!(p.finish_ms.is_none() && p.pose_at(990.0).is_some() && p.pose_at(991.0).is_none());
    }

    #[test]
    fn back_at_a_checkpoint_nothing_flies_there() {
        let mut run = race();
        let rows = &mut run.players[0].parts[1].rows;
        rows[80 * WORDS + 9] = 200f32.to_bits();
        let p = Past::of(&run).unwrap();
        let z = |ms: f64| p.pose_at(ms).unwrap().0.z;
        assert_eq!((z(795.0), z(800.0)), (0.3 * 79.0, 200.0));
    }

    #[test]
    fn its_portals_stand_from_when_they_were_placed() {
        let p = Past::of(&race()).unwrap();
        let count = |ms: f64| p.doors_at(ms).len();
        assert_eq!([0.0, 299.0, 300.0, 399.0, 400.0, 1390.0, 1400.0].map(count), [0, 0, 1, 1, 2, 2, 0]);
        let d = p.doors_at(500.0);
        assert_eq!((d[0].color, d[0].to), (player_look(0).0[0], Some(d[1].at)));
    }

    #[test]
    fn a_record_that_makes_no_sense_is_none() {
        assert!(Past::of(&Run { words: WORDS, ..Default::default() }).is_none());
        let mut run = race();
        run.players[0].parts[1].rows[50 * WORDS + 1] = u32::MAX;
        assert!(Past::of(&run).is_none());
    }
}
