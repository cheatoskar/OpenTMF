//! Records a race with game modes while it is driven. Portals, items and collisions act on the cars from outside, so its
//! inputs do not give it again; what is drawn and heard of every tick is kept instead (`tmf_modes::run`) and shown by
//! `mod_play`. [`wrap`] lies around everything else that changes a player's simulation.
//!
//! All players share one time line. Those who start together get the same slots, so that their cars stay as they were to
//! each other; who starts again alone goes on at the slot the others have reached.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use glam::{Quat, Vec3};
use tmf_modes::View;
use tmf_modes::portals::Change;
use tmf_modes::run::{self, Jump, Part, Run};
use tmf_scene::{
    BodyTilt, CameraPose, CarBody, CarModel, CarMotion, Input, InputAction, Mode, RaceCamera, RenderScene, RenderSceneExtras, SimResult, SimSnapshot, Simulation,
    TICK_MS, WheelSlip, WheelState,
};

use crate::modes::Rules;
use crate::modes::portal::Rigid;
use crate::modes::portal::sim::{Jumps, Shared, lock};
use crate::sim_factory::{HORN_PRESSES, RECORDING_MUTED};
use crate::sim_thread::{Frame, cam_index};

/// Words of a row; a later version may append some.
pub const WORDS: usize = 84;
/// Words of a row in the first version; what is missing reads as 0.
pub const MIN_WORDS: usize = 83;
/// Who starts within so many slots after another starts with them.
const JOIN: u32 = 25;
/// So far behind the others a simulation has stood still (its countdown, a pause of its own).
const LAG: u32 = 25;
/// Ticks kept after a player's finish, as in an ordinary replay.
const TAIL: u32 = 3000 / TICK_MS;
/// Rows that lie in one piece.
const CHUNK: usize = 1024;

/// What the driver does, for the sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pedals {
    pub gas: bool,
    pub brake: bool,
    /// The horn was pressed since the last tick.
    pub horn: bool,
}

struct RowOut([u32; WORDS], usize);

impl RowOut {
    fn word(&mut self, v: u32) {
        self.0[self.1] = v;
        self.1 += 1;
    }

    fn floats(&mut self, v: &[f32]) {
        v.iter().for_each(|f| self.word(f.to_bits()));
    }
}

struct RowIn<'a>(std::slice::Iter<'a, u32>);

impl RowIn<'_> {
    fn word(&mut self) -> u32 {
        self.0.next().copied().unwrap_or(0)
    }

    /// Numbers no picture has become 0.
    fn floats<const N: usize>(&mut self) -> [f32; N] {
        std::array::from_fn(|_| Some(f32::from_bits(self.word())).filter(|v| v.abs() < 1e7).unwrap_or(0.0))
    }
}

const HAS_GROUND: u32 = 8;
const HAS_WHEELS: u32 = 9;
const HAS_SLIP: u32 = 10;
const HAS_TURBO: u32 = 11;
const TURBO: u32 = 12;
const HAS_TILT: u32 = 14;
const HAS_CAMERA: u32 = 15;
const HAS_NEAR: u32 = 18;
const HAS_FAR: u32 = 21;
const GAS: u32 = 24;
const BRAKE: u32 = 25;
const HORN: u32 = 26;
const COMPLETED: u32 = 27;
const HAS_STUNTS: u32 = 28;
/// The car stands in a portal. Never set in recordings of versions in which it went through as a whole.
const IN_PORTAL: u32 = 29;
const BURNOUT: u32 = 30;

pub fn pack(f: &Frame, p: Pedals) -> [u32; WORDS] {
    let (s, c) = (&f.snap, &f.snap.car);
    let mut bits = 0u32;
    let mut set = |bit: u32, on: bool| bits |= u32::from(on) << bit;
    for i in 0..4 {
        set(i as u32, c.wheel_contact[i]);
        set(4 + i as u32, f.ground.is_some_and(|g| g[i].1));
    }
    for (bit, on) in [(HAS_GROUND, f.ground.is_some()), (HAS_WHEELS, f.wheels.is_some()), (HAS_SLIP, f.slip.is_some()), (HAS_TILT, f.tilt.is_some())] {
        set(bit, on);
    }
    for (i, cam) in f.cams.iter().enumerate() {
        set(HAS_CAMERA + i as u32, cam.is_some());
        set(HAS_NEAR + i as u32, cam.is_some_and(|c| c.near.is_some()));
        set(HAS_FAR + i as u32, cam.is_some_and(|c| c.far.is_some()));
    }
    for (bit, on) in [(GAS, p.gas), (BRAKE, p.brake), (HORN, p.horn), (COMPLETED, s.race_completed), (HAS_STUNTS, s.stunts_score.is_some()), (HAS_TURBO, f.turbo.is_some()), (IN_PORTAL, f.in_portal), (BURNOUT, c.burnout)] {
        set(bit, on);
    }
    bits |= u32::from(f.turbo.unwrap_or(0).min(3)) << TURBO;
    let mut r = RowOut([0; WORDS], 0);
    r.word(bits);
    r.word(u32::try_from(s.race_time_ms).unwrap_or(u32::MAX));
    r.word(s.finish_time_ms.unwrap_or(u32::MAX));
    for v in [s.checkpoints_collected, s.laps_completed, s.respawn_count, s.stunts_score.unwrap_or(0)] {
        r.word(v);
    }
    r.floats(&c.position);
    r.floats(&c.rotation);
    r.floats(&c.linear_velocity);
    r.floats(&c.angular_velocity);
    r.floats(&[c.signed_speed, c.rpm]);
    r.word(c.gear as u32);
    for w in f.wheels.unwrap_or_default() {
        r.floats(&[w.spin, w.steer, w.suspension]);
    }
    let g = f.ground.unwrap_or_default().map(|(id, _)| u32::from(id));
    r.word(g[0] | g[1] << 16);
    r.word(g[2] | g[3] << 16);
    for w in f.slip.unwrap_or_default() {
        r.floats(&[w.ratio, w.speed]);
    }
    let t = f.tilt.unwrap_or_default();
    r.floats(&[t.side, t.forward]);
    for c in f.cams {
        let c = c.unwrap_or_default();
        r.floats(&c.position);
        // The picture is made from these; right after a portal the rotation is blended another way.
        r.floats(&c.forward);
        r.floats(&c.up);
        r.floats(&[c.fov_deg, c.near.unwrap_or(0.0), c.far.unwrap_or(0.0)]);
    }
    r.floats(&[t.turbo]);
    debug_assert_eq!(r.1, WORDS);
    r.0
}

/// The frame of a row and what the driver did; `slot` counts as its tick and its time.
pub fn unpack(row: &[u32], slot: u32, player: &run::Player) -> (Frame, Pedals) {
    let mut r = RowIn(row.iter());
    let bits = r.word();
    let on = |bit: u32| bits >> bit & 1 != 0;
    let _race_time = r.word();
    let finish = r.word();
    let [checkpoints, laps, respawns, stunts] = std::array::from_fn(|_| r.word());
    let mut f = Frame::default();
    let c = &mut f.snap.car;
    (c.position, c.rotation, c.linear_velocity, c.angular_velocity) = (r.floats(), r.floats(), r.floats(), r.floats());
    [c.signed_speed, c.rpm] = r.floats();
    c.gear = r.word() as i32;
    c.wheel_contact = std::array::from_fn(|i| on(i as u32));
    c.burnout = on(BURNOUT);
    let wheels = std::array::from_fn(|_| {
        let [spin, steer, suspension] = r.floats();
        WheelState { spin, steer, suspension }
    });
    let ground = [r.word(), r.word()];
    let slip = std::array::from_fn(|_| {
        let [ratio, speed] = r.floats();
        WheelSlip { ratio, speed }
    });
    let [side, forward] = r.floats();
    f.cams = std::array::from_fn(|i| {
        let (position, forward, up) = (r.floats(), r.floats(), r.floats());
        let [fov_deg, near, far] = r.floats();
        let z = Vec3::from_array(forward).normalize_or(Vec3::Z);
        let x = Vec3::from_array(up).cross(z).normalize_or(z.any_orthonormal_vector());
        let rotation = Quat::from_mat3(&glam::Mat3::from_cols(x, z.cross(x), z)).to_array();
        let i = i as u32;
        on(HAS_CAMERA + i).then_some(CameraPose {
            position,
            rotation,
            forward,
            up,
            fov_deg,
            near: on(HAS_NEAR + i).then_some(near),
            far: on(HAS_FAR + i).then_some(far),
        })
    });
    let [turbo] = r.floats();
    f.wheels = on(HAS_WHEELS).then_some(wheels);
    f.ground = on(HAS_GROUND).then(|| std::array::from_fn(|i| ((ground[i / 2] >> (16 * (i % 2))) as u16, on(4 + i as u32))));
    f.slip = on(HAS_SLIP).then_some(slip);
    f.tilt = on(HAS_TILT).then_some(BodyTilt { side, forward, turbo });
    f.in_portal = on(IN_PORTAL);
    f.turbo = on(HAS_TURBO).then_some((bits >> TURBO & 3) as u8);
    let s = &mut f.snap;
    (s.tick, s.race_time_ms) = (u64::from(slot), u64::from(slot) * u64::from(TICK_MS));
    (s.checkpoints_collected, s.laps_completed, s.respawn_count) = (checkpoints, laps, respawns);
    s.stunts_score = on(HAS_STUNTS).then_some(stunts);
    s.race_completed = on(COMPLETED);
    s.finish_time_ms = Some(finish).filter(|t| *t != u32::MAX);
    (s.checkpoints_total, s.laps_total) = (player.checkpoints, player.laps);
    (f, Pedals { gas: on(GAS), brake: on(BRAKE), horn: on(HORN) })
}

pub fn motion_words(m: &Rigid) -> [f32; 10] {
    let ([a, b, c, d], [e, f, g], [h, i, j]) = (m.rot.to_array(), m.from.to_array(), m.to.to_array());
    [a, b, c, d, e, f, g, h, i, j]
}

pub fn motion_of(w: &[f32; 10]) -> Rigid {
    let q = Quat::from_xyzw(w[0], w[1], w[2], w[3]);
    let rot = if q.length_squared() > 1e-6 { q.normalize() } else { Quat::IDENTITY };
    Rigid { rot, from: Vec3::new(w[4], w[5], w[6]), to: Vec3::new(w[7], w[8], w[9]) }
}

/// Rows in pieces: a long race never copies all of them while the simulation waits.
#[derive(Clone, Default)]
struct Rows {
    full: Vec<Arc<Vec<u32>>>,
    now: Vec<u32>,
}

impl Rows {
    fn len(&self) -> u32 {
        ((self.full.len() * CHUNK * WORDS + self.now.len()) / WORDS) as u32
    }

    fn push(&mut self, row: &[u32; WORDS]) {
        if self.now.capacity() == 0 {
            self.now.reserve_exact(CHUNK * WORDS);
        }
        self.now.extend_from_slice(row);
        if self.now.len() == CHUNK * WORDS {
            self.full.push(Arc::new(std::mem::take(&mut self.now)));
        }
    }

    fn truncate(&mut self, rows: u32) {
        while rows < self.len() - (self.now.len() / WORDS) as u32 {
            let Some(last) = self.full.pop() else { break };
            self.now = last.to_vec();
        }
        self.now.truncate((rows as usize - self.full.len() * CHUNK) * WORDS);
    }

    fn all(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.len() as usize * WORDS);
        self.full.iter().for_each(|c| out.extend_from_slice(c));
        out.extend_from_slice(&self.now);
        out
    }
}

#[derive(Clone, Default)]
struct Track {
    parts: Vec<(u32, Rows)>,
    jumps: Vec<Jump>,
    /// Of the last run that arrived.
    finish_ms: Option<u32>,
    checkpoints: u32,
    laps: u32,
    /// The common start the player took part in last.
    start: u32,
    /// Until the player starts again nothing is taken down.
    idle: bool,
    /// Rows since the finish of the current run.
    after: Option<u32>,
}

impl Track {
    fn end(&self) -> u32 {
        self.parts.last().map_or(0, |(s, r)| s + r.len())
    }

    /// Forgets everything from `slot` on.
    fn cut(&mut self, slot: u32) {
        self.parts.retain(|(s, r)| *s < slot && r.len() > 0);
        if let Some((s, r)) = self.parts.last_mut().filter(|(s, r)| s + r.len() > slot) {
            r.truncate(slot - *s);
        }
        self.jumps.retain(|j| j.slot < slot);
    }
}

#[derive(Clone, Default)]
struct Reel {
    tracks: Vec<Track>,
    views: Vec<(u32, View)>,
    gates: Vec<(u32, Change)>,
    /// The portals after the last of `gates`.
    standing: Vec<Change>,
    /// Number and slot of the last common start.
    start: (u32, u32),
    /// Slot the modes and portals were last looked at.
    looked: Option<u32>,
    rows: usize,
    full: bool,
}

/// The picture of a race with others for the recording of player `k` alone, who is the first one there.
fn alone(v: View, k: usize) -> View {
    View { cars: v.cars.get(k).copied().into_iter().collect(), tows: Vec::new(), ..v }
}

impl Reel {
    fn new(players: usize) -> Reel {
        Reel { tracks: vec![Track::default(); players], ..Default::default() }
    }

    /// Nothing is taken down until the players start again.
    fn idle(players: usize) -> Reel {
        let mut r = Reel::new(players);
        r.tracks.iter_mut().for_each(|t| t.idle = true);
        r
    }

    fn end(&self) -> u32 {
        self.tracks.iter().map(Track::end).max().unwrap_or(0)
    }

    /// Player `k` starts a run; `row`: the car at the start. Returns its slot.
    fn begin(&mut self, k: usize, row: &[u32; WORDS]) -> Option<u32> {
        if self.tracks.len() == 1 {
            *self = Reel::new(1);
        }
        let end = self.end();
        if self.tracks[k].start == self.start.0 || end.saturating_sub(self.start.1) > JOIN {
            self.start = (self.start.0 + 1, end);
        }
        let (number, slot) = self.start;
        let t = &mut self.tracks[k];
        t.cut(slot);
        (t.start, t.idle, t.after) = (number, false, None);
        t.parts.push((slot, Rows::default()));
        self.add(k, row)
    }

    fn add(&mut self, k: usize, row: &[u32; WORDS]) -> Option<u32> {
        let end = self.end();
        let t = &mut self.tracks[k];
        if t.idle || self.full {
            return None;
        }
        if let Some(n) = &mut t.after {
            *n += 1;
            if *n > TAIL {
                return None;
            }
        }
        if end > t.end() + LAG {
            t.parts.push((end, Rows::default()));
        }
        let (start, rows) = t.parts.last_mut()?;
        rows.push(row);
        let slot = *start + rows.len() - 1;
        self.rows += 1;
        if self.rows >= run::MAX_ROWS {
            self.full = true;
            println!("The race is too long for a replay");
        }
        Some(slot)
    }

    fn watch(&mut self, slot: u32, tape: &Tape) {
        if self.looked.is_some_and(|l| slot <= l) {
            return;
        }
        self.looked = Some(slot);
        if let Some(all) = &tape.portals {
            let all = lock(all);
            if !all.changes().eq(self.standing.iter().copied()) {
                let now: Vec<Change> = all.changes().collect();
                drop(all);
                let gone = self.standing.iter().filter(|c| !now.iter().any(|n| (n.owner, n.slot) == (c.owner, c.slot))).map(|c| Change { gate: None, ..*c });
                let new = now.iter().filter(|c| !self.standing.contains(c)).copied();
                self.gates.extend(gone.chain(new).map(|c| (slot, c)));
                self.standing = now;
            }
        }
        let view = tape.rules.as_ref().and_then(|r| r.picture());
        if let Some(v) = view.map(|v| if let Some(s) = tape.about.single { alone(v, s.player) } else { v })
            && self.views.last().is_none_or(|(_, last)| *last != v)
        {
            self.views.push((slot, v));
        }
    }
}

/// Where the attempts of a race go ("Save every attempt", `tmf_replay::tries`).
#[derive(Clone, Debug)]
pub struct Keep {
    /// So many are kept on a track; 0: none.
    pub limit: &'static AtomicU32,
    /// `None`: to the player's other replays.
    #[cfg_attr(not(feature = "fv"), allow(dead_code))]
    pub root: Option<std::path::PathBuf>,
}

impl Default for Keep {
    fn default() -> Self {
        Keep { limit: &crate::sim_factory::KEEP_TRIES, root: None }
    }
}

impl Keep {
    fn limit(&self) -> usize {
        self.limit.load(Ordering::Acquire) as usize
    }
}

/// The tape has a single player of a race with others and is only there for the attempts.
#[derive(Clone, Copy, Debug)]
pub struct Single {
    /// Number in the rules of the race.
    pub player: usize,
    /// In split screen, for the name of the file.
    pub seat: Option<usize>,
}

/// What is known of the race before it starts.
#[derive(Clone, Debug, Default)]
pub struct About {
    pub names: Vec<String>,
    /// [`tmf_modes::options::RaceModes`] of the race.
    pub modes: tmf_modes::options::RaceModes,
    pub course: String,
    #[cfg_attr(not(feature = "fv"), allow(dead_code))]
    pub track: Option<std::path::PathBuf>,
    #[cfg_attr(not(feature = "fv"), allow(dead_code))]
    pub packs: Option<std::path::PathBuf>,
    /// `None`: attempts are not kept, whatever the player wants.
    pub tries: Option<Keep>,
    pub single: Option<Single>,
}

pub struct Tape {
    reel: Mutex<Reel>,
    about: About,
    portals: Option<Shared>,
    rules: Option<Arc<dyn Rules>>,
}

impl Tape {
    pub fn new(about: About, portals: Option<Shared>, rules: Option<Arc<dyn Rules>>) -> Arc<Tape> {
        Arc::new(Tape { reel: Mutex::new(Reel::new(about.names.len().clamp(1, run::MAX_PLAYERS))), about, portals, rules })
    }

    /// All players are about to start again: what was driven is no longer asked for.
    pub fn begin_new(&self) {
        let mut r = lock(&self.reel);
        *r = Reel::idle(r.tracks.len());
    }

    /// Whether the next attempt is taken down: one that is only there to be kept needs the switch.
    fn wanted(&self) -> bool {
        self.about.single.is_none() || cfg!(feature = "fv") && self.about.tries.as_ref().is_some_and(|k| k.limit() > 0)
    }

    /// The race is over for everybody: an attempt without a finish ends here, and until the next start nothing is taken down.
    pub fn close(self: &Arc<Self>) {
        if lock(&self.reel).tracks.iter().any(|t| t.after.is_some()) {
            return;
        }
        #[cfg(feature = "fv")]
        self.keep_try(false);
        self.begin_new();
    }

    /// The race so far; `None` if there is nothing or too much of it.
    pub fn run(&self) -> Option<Run> {
        let reel = lock(&self.reel).clone();
        self.run_of(reel)
    }

    fn run_of(&self, reel: Reel) -> Option<Run> {
        if reel.full {
            return None;
        }
        let names = self.about.names.iter().cloned().chain(std::iter::repeat(String::new()));
        let players = reel.tracks.into_iter().zip(names).filter(|(t, _)| t.end() > 0).map(|(t, name)| run::Player {
            name,
            finish_ms: t.finish_ms,
            checkpoints: t.checkpoints,
            laps: t.laps,
            parts: t.parts.iter().filter(|(_, r)| r.len() > 0).map(|(start, r)| Part { start: *start, rows: r.all() }).collect(),
            jumps: t.jumps,
        });
        let with_others = if self.about.single.is_some() { WITH_OTHERS } else { "" };
        let run = Run {
            client: env!("CARGO_PKG_VERSION").into(),
            modes: format!("{with_others}{}", toml::to_string(&self.about.modes).unwrap_or_default()),
            course: self.about.course.clone(),
            words: WORDS,
            players: players.collect(),
            views: reel.views,
            gates: reel.gates,
        };
        (!run.players.is_empty()).then_some(run)
    }

    /// Writes the race as `name` into `dir`, on a thread of its own: packing a long one takes a moment.
    #[cfg(feature = "fv")]
    pub fn save(self: &Arc<Self>, dir: std::path::PathBuf, name: &str) -> JoinHandle<()> {
        let (tape, name) = (self.clone(), marked(name));
        std::thread::spawn(move || match tape.file().and_then(|b| tmf_replay::ReplayStore::new(dir).save(&name, &b).map_err(|e| e.to_string())) {
            Ok(p) => {
                println!("Replay saved: {}", p.display());
                crate::plugin_host::replay_saved(&p);
            }
            Err(e) => eprintln!("Replay not saved: {e}"),
        })
    }

    #[cfg(not(feature = "fv"))]
    pub fn save(self: &Arc<Self>, _dir: std::path::PathBuf, name: &str) -> JoinHandle<()> {
        eprintln!("Replay {} not saved: this build has no replays", marked(name));
        std::thread::spawn(|| {})
    }

    /// The attempt of the only player on the tape is over ("Save every attempt", `tmf_replay::tries`). `leaving`: the
    /// program may end next, so nothing is left to another thread; those of several players would take too long for that.
    #[cfg(feature = "fv")]
    fn keep_try(self: &Arc<Self>, leaving: bool) {
        let Some((limit, root)) = self.about.tries.as_ref().map(|k| (k.limit(), k.root.clone())).filter(|k| k.0 > 0) else { return };
        let reel = {
            let mut r = lock(&self.reel);
            if r.tracks.len() != 1 || r.end() * TICK_MS < tmf_replay::tries::SHORTEST_MS {
                return;
            }
            if self.about.single.is_some() { std::mem::replace(&mut *r, Reel::idle(1)) } else { r.clone() }
        };
        let tape = self.clone();
        let write = move || {
            let store = root.map_or_else(tmf_replay::ReplayStore::open_default, |r| Ok(tmf_replay::ReplayStore::new(r))).map_err(|e| e.to_string());
            if let Err(e) = store.and_then(|s| tape.write_try(reel, &s, limit)) {
                eprintln!("attempt not saved: {e}");
            }
        };
        if leaving && self.about.single.is_none() { write() } else { crate::writing::in_background(write) }
    }

    #[cfg(feature = "fv")]
    fn write_try(&self, reel: Reel, store: &tmf_replay::ReplayStore, limit: usize) -> Result<std::path::PathBuf, String> {
        let run = self.run_of(reel).ok_or("the race was too long")?;
        let player = &run.players[0];
        let last = player.parts.last().and_then(|p| p.rows.chunks_exact(WORDS).next_back()).ok_or("nothing was driven")?;
        let snap = unpack(last, 0, player).0.snap;
        // The row's own race time.
        let end_ms = last[1];
        let track = self.about.track.as_deref().ok_or("no track file")?;
        let challenge = std::fs::read(track).map_err(|e| e.to_string())?;
        let map = tmf_replay::file::challenge_bytes(&challenge).and_then(|c| tmf_replay::MapInfo::from_challenge(&c)).map_err(|e| e.to_string())?;
        let replay = self.file_of(&run)?;
        let seat = self.about.single.and_then(|s| s.seat);
        let made = tmf_replay::tries::Try::of_modes(store, &map, player.finish_ms, end_ms, snap.checkpoints_collected as usize, seat, replay);
        made.write(limit).map_err(|e| e.to_string())
    }

    #[cfg(feature = "fv")]
    fn file(&self) -> Result<Vec<u8>, String> {
        self.file_of(&self.run().ok_or("nothing was driven, or the race was too long")?)
    }

    #[cfg(feature = "fv")]
    fn file_of(&self, run: &Run) -> Result<Vec<u8>, String> {
        let track = self.about.track.as_deref().ok_or("no track file")?;
        let (packs, note) = (self.about.packs.as_deref(), self.note(run));
        // The profile is that of the first player at this computer.
        let seat = self.about.single.and_then(|s| s.seat).unwrap_or(0);
        write(run, track, &note, |k, name| {
            let known = match packs.filter(|_| k + seat == 0) {
                Some(p) => crate::player::current(p, track),
                None if seat > 0 => tmf_replay::Player { nickname: format!("P{}", seat + 1), ..Default::default() },
                None => Default::default(),
            };
            tmf_replay::Player { nickname: if name.is_empty() { known.nickname } else { name }, ..known }
        })
    }

    #[cfg(feature = "fv")]
    fn note(&self, run: &Run) -> tmf_replay::mod_run::ModNote {
        let modes = &self.about.modes.modes;
        // Never without a word: the list shows it.
        let modes = if modes.is_empty() { "mod".to_string() } else { modes.join(" ") };
        tmf_replay::mod_run::ModNote { client: run.client.clone(), modes, time_ms: run.players.first().and_then(|p| p.finish_ms) }
    }
}

/// First line of [`Run::modes`] in the recording of one player of a race with others: some gates only work in such a race.
const WITH_OTHERS: &str = "players = 2\n";

/// How many players the race had, as far as its modes care.
pub fn players_of(run: &Run) -> usize {
    let told = run.modes.parse::<toml::Table>().ok().and_then(|t| t.get("players")?.as_integer()).unwrap_or(0);
    run.players.len().max(usize::try_from(told).unwrap_or(0).min(run::MAX_PLAYERS))
}

/// The modes named in a replay's header, as the menu shows them.
pub fn modes_text(names: &str) -> String {
    let mut all: Vec<&str> = names.split_whitespace().map(|m| tmf_ui::addons::of_mode(m).map_or(m, |a| a.name)).collect();
    // An add-on with two modes is named once.
    all.dedup();
    all.join(" + ")
}

const MARK: &str = "(Mod)";

/// A file name says that it is no ordinary run, whatever the player calls it.
pub fn marked(name: &str) -> String {
    let name = name.trim();
    if name.ends_with(MARK) { name.to_string() } else { format!("{name} {MARK}") }
}

/// The replay file: the record, and for programs that do not know it a ghost of every player.
#[cfg(feature = "fv")]
fn write(run: &Run, track: &std::path::Path, note: &tmf_replay::mod_run::ModNote, player: impl Fn(usize, String) -> tmf_replay::Player) -> Result<Vec<u8>, String> {
    use tmf_replay::{GhostTick, MapInfo, RunData};
    let text = |e: tmf_replay::gbx::FormatError| e.to_string();
    let challenge = tmf_replay::file::challenge_bytes(&std::fs::read(track).map_err(|e| e.to_string())?).map_err(text)?;
    let map = MapInfo::from_challenge(&challenge).map_err(text)?;
    let vehicle = tmf_replay::default_vehicle(&tmf_replay::file::collection_name(&map.ident.collection));
    let sample = |k: usize, slot: u32| {
        let (_, row) = run.row(k, slot)?;
        let (f, pedals) = unpack(row, slot, &run.players[k]);
        let mut v = tmf_replay::ghost::vehicle_inputs(&f.snap);
        (v.gas, v.brake) = (f32::from(u8::from(pedals.gas)), f32::from(u8::from(pedals.brake)));
        v.wheel_steer = f.wheels.map_or(0.0, |w| w[0].steer);
        if let Some(g) = f.ground {
            (v.surface, v.sliding) = (g.map(|g| g.0), g.map(|g| g.1));
        }
        let mut tick = GhostTick::from_snapshot(&f.snap);
        tick.vehicle = tmf_replay::samples::VehicleBytes::encode(&v);
        Some(tick)
    };
    let step = tmf_replay::writer::SAMPLE_PERIOD_MS / TICK_MS;
    let runs: Vec<RunData> = (0..run.players.len())
        .map(|k| RunData {
            challenge: if k == 0 { challenge.clone() } else { Vec::new() },
            map: map.clone(),
            vehicle: vehicle.clone(),
            player: player(k, run.players[k].name.clone()),
            events: Vec::new(),
            finish_ms: None,
            end_ms: 0,
            checkpoints: Vec::new(),
            respawns: 0,
            stunt_score: 0,
            samples: (0..run.end()).step_by(step as usize).filter_map(|s| sample(k, s.saturating_sub(tmf_replay::samples::SAMPLE_LAG_MS / TICK_MS))).collect(),
        })
        .collect();
    tmf_replay::write_mod_replay(&runs, note, &run.to_bytes()).map_err(text)
}

/// Shows the driven race again on the simulation it was driven with (the end-of-race replay of a player alone).
struct Again {
    run: Arc<Run>,
    slot: u32,
    /// See [`crate::mod_play::set_portals`].
    stand: Option<usize>,
}

struct TapeSim {
    inner: Box<dyn Simulation>,
    tape: Arc<Tape>,
    player: usize,
    /// Of the portals around `inner`.
    jumps: Jumps,
    /// The state after the last tick, whether driven or shown.
    last: Frame,
    pedals: Pedals,
    horns: u32,
    /// The current attempt is taken down.
    taken: bool,
    again: Option<Again>,
}

/// Takes down what player `k` does with `sim`.
pub fn wrap(tape: &Arc<Tape>, k: usize, sim: Box<dyn Simulation>, jumps: Jumps) -> Box<dyn Simulation> {
    let Ok(s) = sim.snapshot() else { return sim };
    if k >= lock(&tape.reel).tracks.len() {
        return sim;
    }
    let mut t = TapeSim { last: Frame::default(), inner: sim, tape: tape.clone(), player: k, jumps, pedals: Pedals::default(), horns: 0, taken: true, again: None };
    t.begin(s);
    Box::new(t)
}

impl TapeSim {
    fn begin(&mut self, s: SimSnapshot) {
        self.pedals = Pedals::default();
        self.horns = HORN_PRESSES.load(Ordering::Acquire);
        self.last = Frame::capture(&*self.inner, s);
        let mut reel = lock(&self.tape.reel);
        self.taken = self.tape.wanted();
        if !self.taken {
            *reel = Reel::idle(1);
            return;
        }
        let slot = reel.begin(self.player, &pack(&self.last, self.pedals));
        let t = &mut reel.tracks[self.player];
        (t.checkpoints, t.laps) = (self.last.snap.checkpoints_total, self.last.snap.laps_total);
        if let Some(slot) = slot {
            reel.watch(slot, &self.tape);
        }
    }

    fn note(&mut self) {
        if !self.taken {
            return;
        }
        let mut pedals = self.pedals;
        if self.player == 0 && self.tape.about.single.and_then(|s| s.seat).unwrap_or(0) == 0 {
            let horns = HORN_PRESSES.load(Ordering::Acquire);
            pedals.horn = std::mem::replace(&mut self.horns, horns) != horns;
        }
        let row = pack(&self.last, pedals);
        let s = &self.last.snap;
        let jump = self.jumps.at(s.tick);
        let mut reel = lock(&self.tape.reel);
        let Some(slot) = reel.add(self.player, &row) else { return };
        let t = &mut reel.tracks[self.player];
        // Only known once the race runs.
        (t.checkpoints, t.laps) = (s.checkpoints_total, s.laps_total);
        t.jumps.extend(jump.map(|m| Jump { slot, motion: motion_words(&m) }));
        if s.race_completed && t.after.is_none() {
            t.finish_ms = Some(s.finish_time_ms.unwrap_or(s.race_time_ms as u32));
            t.after = Some(0);
        }
        reel.watch(slot, &self.tape);
    }

    fn show(&mut self) -> SimSnapshot {
        if let Some(a) = &mut self.again {
            let slot = a.slot;
            if let Some((_, row)) = a.run.row(0, slot) {
                (self.last, _) = unpack(row, slot, &a.run.players[0]);
            }
            if let Some(j) = slot.checked_sub(1).and_then(|before| a.run.jump(0, before, slot)) {
                self.jumps.push(u64::from(slot), motion_of(&j.motion));
            }
            if let Some(p) = &self.tape.portals {
                crate::mod_play::set_portals(p, &a.run, slot, &mut a.stand);
            }
        }
        self.last.snap.clone()
    }

    /// The portals stand where they stood when the race was over.
    fn stop_showing(&mut self) {
        if let (Some(a), Some(p)) = (self.again.take(), &self.tape.portals) {
            crate::mod_play::set_portals(p, &a.run, u32::MAX, &mut None);
        }
    }
}

#[cfg(feature = "fv")]
impl Drop for TapeSim {
    fn drop(&mut self) {
        self.tape.keep_try(true);
    }
}

impl Simulation for TapeSim {
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        for _ in 0..ticks {
            if let Some(a) = &mut self.again {
                a.slot = (a.slot + 1).min(a.run.end().saturating_sub(1));
                self.show();
                continue;
            }
            let s = self.inner.step(1)?;
            self.last = Frame::capture(&*self.inner, s);
            self.note();
        }
        Ok(self.last.snap.clone())
    }

    fn restart(&mut self) -> SimResult<SimSnapshot> {
        let muted = RECORDING_MUTED.load(Ordering::Acquire);
        let shown = muted && self.tape.about.single.is_none();
        let run = self.again.as_ref().map(|a| a.run.clone()).filter(|_| shown);
        if let Some(run) = run.or_else(|| shown.then(|| self.tape.run())?.filter(|r| r.players.len() == 1).map(Arc::new)) {
            self.jumps.forget();
            self.again = Some(Again { run, slot: 0, stand: None });
            return Ok(self.show());
        }
        self.stop_showing();
        #[cfg(feature = "fv")]
        self.tape.keep_try(false);
        let s = self.inner.restart()?;
        if !muted {
            self.begin(s.clone());
        } else {
            self.last = Frame::capture(&*self.inner, s.clone());
        }
        Ok(s)
    }

    fn push_input(&mut self, input: Input) -> SimResult<()> {
        if self.again.is_some() {
            return Ok(());
        }
        match input {
            Input::Switch { action: InputAction::Accelerate, pressed } => self.pedals.gas = pressed,
            Input::Switch { action: InputAction::Brake, pressed } => self.pedals.brake = pressed,
            _ => {}
        }
        self.inner.push_input(input)
    }

    fn snapshot(&self) -> SimResult<SimSnapshot> {
        Ok(self.last.snap.clone())
    }
    fn wheel_states(&self) -> Option<[WheelState; 4]> {
        self.last.wheels
    }
    fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
        self.last.ground
    }
    fn wheel_slip(&self) -> Option<[WheelSlip; 4]> {
        self.last.slip
    }
    fn body_tilt(&self) -> Option<BodyTilt> {
        self.last.tilt
    }
    fn turbo_type(&self) -> Option<u8> {
        self.last.turbo
    }
    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        self.last.cams[cam_index(which)]
    }

    fn render_scene(&self) -> SimResult<RenderScene> {
        self.inner.render_scene()
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn car_model(&self) -> SimResult<Option<CarModel>> {
        self.inner.car_model()
    }
    fn render_scene_extras(&self) -> SimResult<Option<RenderSceneExtras>> {
        self.inner.render_scene_extras()
    }
    fn instance_block_names(&self) -> SimResult<Option<Vec<String>>> {
        self.inner.instance_block_names()
    }
    fn motion(&self) -> Option<CarMotion> {
        self.inner.motion()
    }
    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        self.inner.set_motion(motion)
    }
    fn set_portals(&mut self, portals: &[tmf_scene::PortalHole]) -> bool {
        self.inner.set_portals(portals)
    }
    fn set_lifts(&mut self, lifts: &[tmf_scene::LiftBox]) -> bool {
        self.inner.set_lifts(lifts)
    }
    fn portal_inside(&self) -> Option<usize> {
        self.inner.portal_inside()
    }
    fn car_body(&self) -> Option<CarBody> {
        self.inner.car_body()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mod_play::{self, Show};
    use crate::modes::portal::sim::PortalSim;
    use tmf_modes::portals::Gate;
    use tmf_scene::CarState;

    /// Rolls along its velocity; everything a frame holds changes with the tick.
    struct Fake {
        tick: u64,
        car: CarState,
        finish: u64,
    }

    impl Fake {
        fn new(lane: f32, finish: u64) -> Box<Fake> {
            let car = CarState { position: [lane, 1.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], linear_velocity: [0.0, 0.0, 30.0], wheel_contact: [true, false, true, true], gear: 3, ..Default::default() };
            Box::new(Fake { tick: 0, car, finish })
        }
    }

    impl Simulation for Fake {
        fn render_scene(&self) -> SimResult<RenderScene> {
            Ok(RenderScene::default())
        }
        fn mode(&self) -> Mode {
            Mode::Live
        }
        fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
            for _ in 0..ticks {
                self.tick += 1;
                for i in 0..3 {
                    self.car.position[i] += 0.01 * self.car.linear_velocity[i];
                }
                self.car.rpm = 1000.0 + (self.tick as f32).sqrt();
            }
            self.snapshot()
        }
        fn snapshot(&self) -> SimResult<SimSnapshot> {
            let done = self.tick >= self.finish;
            Ok(SimSnapshot {
                tick: self.tick,
                race_time_ms: self.tick * 10,
                car: self.car,
                checkpoints_collected: (self.tick / 50) as u32,
                checkpoints_total: 4,
                finish_time_ms: done.then_some(self.finish as u32 * 10 + 3),
                race_completed: done,
                ..Default::default()
            })
        }
        fn push_input(&mut self, _: Input) -> SimResult<()> {
            Ok(())
        }
        fn restart(&mut self) -> SimResult<SimSnapshot> {
            *self = *Fake::new(self.car.position[0].round(), self.finish);
            self.snapshot()
        }
        fn wheel_states(&self) -> Option<[WheelState; 4]> {
            Some([WheelState { spin: 0.3 * self.tick as f32, steer: 0.1, suspension: 0.02 }; 4])
        }
        fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
            Some([(1, false), (u16::MAX, true), (self.tick as u16, false), (6, true)])
        }
        fn turbo_type(&self) -> Option<u8> {
            Some((self.tick / 20 % 3) as u8)
        }
        fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
            let p = self.car.position;
            (which != RaceCamera::Cockpit).then_some(CameraPose { position: [p[0], p[1] + 2.0, p[2] - 5.0], rotation: [0.0, 0.0, 0.0, 1.0], forward: [0.0, 0.0, 1.0], up: [0.0, 1.0, 0.0], fov_deg: 75.0, near: Some(0.1), far: None })
        }
        fn motion(&self) -> Option<CarMotion> {
            Some(CarMotion { position: self.car.position, rotation: self.car.rotation, velocity: self.car.linear_velocity, angular_velocity: self.car.angular_velocity })
        }
        fn set_motion(&mut self, m: &CarMotion) -> SimResult<()> {
            (self.car.position, self.car.rotation, self.car.linear_velocity, self.car.angular_velocity) = (m.position, m.rotation, m.velocity, m.angular_velocity);
            Ok(())
        }
    }

    /// One across the way of lane 0 at z = 5, the other 50 m to the side, leading along +X.
    fn gates() -> [Gate; 2] {
        let gate = |c, n| Gate::new(c, n, [0.0, 1.0, 0.0]).unwrap();
        [gate([0.0, 1.0, 5.0], [0.0, 0.0, -1.0]), gate([50.0, 1.0, 20.0], [1.0, 0.0, 0.0])]
    }

    fn place(all: &Shared, tick: u32) {
        for (slot, g) in (0..).zip(gates()) {
            lock(all).apply(&Change { owner: 0, slot, tick: tick + u32::from(slot), gate: Some(g) }, None);
        }
    }

    fn about(players: usize) -> About {
        let modes = tmf_modes::options::RaceModes { modes: vec!["portal".into()], ..Default::default() };
        About { names: vec![String::new(); players], modes, course: tmf_modes::objects::Course::default().to_string(), ..Default::default() }
    }

    fn same(a: &Frame, b: &Frame) {
        assert_eq!((a.snap.car, a.wheels, a.ground, a.turbo), (b.snap.car, b.wheels, b.ground, b.turbo));
        assert_eq!((a.snap.finish_time_ms, a.snap.race_completed, a.snap.checkpoints_collected, a.snap.checkpoints_total), (b.snap.finish_time_ms, b.snap.race_completed, b.snap.checkpoints_collected, b.snap.checkpoints_total));
        for (x, y) in a.cams.iter().zip(&b.cams) {
            assert_eq!(x.map(|c| (c.position, c.forward, c.up, c.fov_deg, c.near, c.far)), y.map(|c| (c.position, c.forward, c.up, c.fov_deg, c.near, c.far)));
            if let (Some(x), Some(y)) = (x, y) {
                let turned = |c: &CameraPose| Quat::from_array(c.rotation);
                assert!(turned(x).dot(turned(y)).abs() > 0.99, "{x:?} {y:?}");
            }
        }
    }

    #[test]
    fn a_row_says_whether_the_car_stands_in_a_portal() {
        for in_portal in [false, true] {
            let row = pack(&Frame { in_portal, ..Default::default() }, Pedals::default());
            assert_eq!(row[0] >> IN_PORTAL, u32::from(in_portal), "the bits above are free");
            assert_eq!(unpack(&row, 0, &run::Player::default()).0.in_portal, in_portal);
        }
    }

    fn driven() -> (Arc<Tape>, Vec<Frame>, Vec<u64>) {
        let all = Shared::default();
        let (sim, jumps) = PortalSim::new(Fake::new(0.0, 150), all.clone(), Arc::default());
        let tape = Tape::new(about(1), Some(all.clone()), None);
        let mut sim = wrap(&tape, 0, Box::new(sim), jumps.clone());
        let mut frames = vec![Frame::capture(&*sim, sim.snapshot().unwrap())];
        let mut jumped = Vec::new();
        for t in 1..=200u64 {
            if t == 10 {
                place(&all, 1);
            }
            let s = sim.step(1).unwrap();
            jumped.extend(jumps.at(t).map(|_| t));
            frames.push(Frame::capture(&*sim, s));
        }
        (tape, frames, jumped)
    }

    #[test]
    fn a_race_through_a_portal_comes_back_exactly() {
        let (tape, frames, jumped) = driven();
        assert_eq!(jumped.len(), 1, "drives through once");
        let run = Run::from_bytes(&tape.run().unwrap().to_bytes()).unwrap();
        assert_eq!((run.end(), run.players[0].finish_ms, run.players[0].jumps.len()), (201, Some(1503), 1));
        assert_eq!(run.gates.iter().map(|(s, _)| *s).collect::<Vec<_>>(), [10, 10]);

        let show = Arc::new(Show::of(run));
        let mut played = mod_play::simulation(Fake::new(0.0, 1), show.clone());
        same(&Frame::capture(&*played, played.snapshot().unwrap()), &frames[0]);
        for (t, f) in frames.iter().enumerate().skip(1) {
            let s = played.step(1).unwrap();
            assert_eq!((s.tick, s.race_time_ms), (t as u64, 10 * t as u64));
            same(&Frame::capture(&*played, s), f);
            assert_eq!(show.jumps.at(t as u64).is_some(), jumped.contains(&(t as u64)), "{t}");
        }
        let end = played.step(5).unwrap();
        assert_eq!(end.tick, 200, "stays at the end");
        let back = played.seek(jumped[0] - 1).unwrap().unwrap();
        assert_eq!(back.car, frames[jumped[0] as usize - 1].snap.car);
        assert_eq!(played.step(1).unwrap().car, frames[jumped[0] as usize].snap.car);
        assert!(show.jumps.at(jumped[0]).is_some(), "jumps again after going back");
    }

    #[test]
    fn portals_stand_from_the_tick_they_were_placed() {
        let run = driven().0.run().unwrap();
        let (all, mut stand) = (Shared::default(), None);
        let mut count = |slot| {
            mod_play::set_portals(&all, &run, slot, &mut stand);
            lock(&all).gates().count()
        };
        assert_eq!([count(0), count(9), count(10), count(200), count(3)], [0, 0, 2, 2, 0]);
    }

    #[test]
    fn a_restart_takes_the_portals_out_of_the_record() {
        let all = Shared::default();
        let tape = Tape::new(about(2), Some(all.clone()), None);
        let mut sims: Vec<_> = (0..2)
            .map(|k| {
                let (sim, jumps) = PortalSim::new(Fake::new(100.0 * k as f32, 100_000), all.clone(), Arc::new((k as u8).into()));
                wrap(&tape, k, Box::new(sim), jumps)
            })
            .collect();
        let mut drive = |n: u32| (0..n).for_each(|_| sims.iter_mut().for_each(|s| drop(s.step(1).unwrap())));
        drive(3);
        place(&all, 1);
        drive(7);
        // The other one starts again: nothing of this happens.
        sims[1].restart().unwrap();
        assert_eq!(lock(&all).gates().count(), 2);
        sims[0].restart().unwrap();
        sims.iter_mut().for_each(|s| drop(s.step(5).unwrap()));
        place(&all, 3);
        sims.iter_mut().for_each(|s| drop(s.step(5).unwrap()));
        let run = Run::from_bytes(&tape.run().unwrap().to_bytes()).unwrap();
        let gates: Vec<_> = run.gates.iter().map(|(_, c)| (c.slot, c.gate.is_some())).collect();
        assert_eq!(gates, [(0, true), (1, true), (0, false), (1, false), (0, true), (1, true)]);
        // Shown, they go with the restart and come again.
        let (shown, mut stand) = (Shared::default(), None);
        let mut count = |slot| {
            mod_play::set_portals(&shown, &run, slot, &mut stand);
            lock(&shown).gates().count()
        };
        let [first, gone, again] = [0, 2, 4].map(|i| run.gates[i].0);
        assert!(first < gone && gone < again);
        assert_eq!([count(first), count(gone - 1), count(gone), count(again - 1), count(again)], [2, 2, 0, 0, 2]);
    }

    #[test]
    fn a_new_attempt_alone_replaces_the_old_one() {
        let tape = Tape::new(about(1), None, None);
        let mut sim = wrap(&tape, 0, Fake::new(0.0, 1000), Jumps::default());
        sim.step(40).unwrap();
        sim.restart().unwrap();
        sim.step(7).unwrap();
        let run = tape.run().unwrap();
        assert_eq!((run.players[0].parts.len(), run.end()), (1, 8));
    }

    #[test]
    fn players_keep_one_clock() {
        let tape = Tape::new(about(2), None, None);
        let mut sims: Vec<_> = (0..2).map(|k| wrap(&tape, k, Fake::new(k as f32, 100_000), Jumps::default())).collect();
        for _ in 0..100 {
            sims.iter_mut().for_each(|s| drop(s.step(1).unwrap()));
        }
        let starts = |r: &Run| r.players.iter().map(|p| p.parts.iter().map(|p| p.start).collect::<Vec<_>>()).collect::<Vec<_>>();
        assert_eq!(starts(&tape.run().unwrap()), [[0], [0]]);
        // One starts again alone, waits for its countdown and goes on beside the other.
        sims[1].restart().unwrap();
        sims[0].step(300).unwrap();
        sims[1].step(1).unwrap();
        let run = tape.run().unwrap();
        assert_eq!(starts(&run), [vec![0], vec![0, 101, 401]]);
        // Both start again, the second a few ticks behind the first.
        sims[0].step(3).unwrap();
        sims[0].restart().unwrap();
        sims[0].step(2).unwrap();
        sims[1].step(4).unwrap();
        sims[1].restart().unwrap();
        let run = tape.run().unwrap();
        let last = |k: usize| run.players[k].parts.last().unwrap().start;
        assert_eq!(last(0), last(1), "side by side as at every common start");
        assert!(Run::from_bytes(&run.to_bytes()).is_ok(), "parts do not overlap");
        // A new match: nothing is left of the old one, and who is still driving in it is not taken down.
        tape.begin_new();
        sims[1].step(5).unwrap();
        assert!(tape.run().is_none());
        sims.iter_mut().for_each(|s| drop(s.restart().unwrap()));
        assert_eq!(starts(&tape.run().unwrap()), [[0], [0]]);
    }

    #[test]
    fn a_name_always_says_that_it_is_a_mod_run() {
        assert_eq!([marked("A01"), marked("A01 (Mod)")], ["A01 (Mod)", "A01 (Mod)"]);
        assert_eq!(modes_text("portal unknown"), format!("{} + unknown", tmf_ui::addons::of_mode("portal").unwrap().name));
    }

    /// A race in split screen and one on a server, with a switch of their own for the test.
    #[cfg(feature = "fv")]
    mod apart {
        use super::*;
        use tmf_modes::{CarView, Effect, Event, PlayerTick};
        use tmf_replay::imported::Imported;

        struct Seen(Mutex<View>);

        impl Rules for Seen {
            fn exchange(&self, _: usize, _: PlayerTick, _: &mut Vec<Effect>) {}
            fn restart(&self, _: usize) {}
            fn close(&self, _: usize) {}
            fn set_left(&self, _: usize, _: bool) {}
            fn look(&self) -> (View, Vec<Event>) {
                Default::default()
            }
            fn picture(&self) -> Option<View> {
                Some(self.0.lock().unwrap().clone())
            }
        }

        struct Place {
            dir: std::path::PathBuf,
            track: std::path::PathBuf,
        }

        impl Place {
            fn new(name: &str) -> Place {
                let dir = std::env::temp_dir().join(format!("tmf-{name}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir).unwrap();
                let track = dir.join("t.Challenge.Gbx");
                std::fs::write(&track, tmf_editor::Map::new("Stadium", "Day", "Tape", "tmnf-rust").challenge.write().unwrap()).unwrap();
                Place { dir, track }
            }

            fn tape(&self, limit: &'static AtomicU32, single: Single, name: &str, rules: Option<Arc<dyn Rules>>) -> Arc<Tape> {
                let tries = Some(Keep { limit, root: Some(self.dir.join("replays")) });
                Tape::new(About { names: vec![name.into()], track: Some(self.track.clone()), tries, single: Some(single), ..about(1) }, None, rules)
            }

            /// What the replay editor finds on the track, oldest first.
            fn kept(&self) -> Vec<std::path::PathBuf> {
                crate::writing::finish_writing();
                let challenge = std::fs::read(&self.track).unwrap();
                let map = tmf_replay::MapInfo::from_challenge(&tmf_replay::file::challenge_bytes(&challenge).unwrap()).unwrap();
                tmf_replay::tries::of_track(&tmf_replay::ReplayStore::new(self.dir.join("replays")), &map).into_iter().map(|t| t.0).collect()
            }

            fn names(&self) -> Vec<String> {
                self.kept().iter().map(|p| p.file_name().unwrap().to_string_lossy().replace(".Replay.Gbx", "")).collect()
            }
        }

        fn recorded(p: &std::path::Path) -> Run {
            let file = tmf_replay::ReplayFile::read_path(p).unwrap();
            Run::from_bytes(&tmf_replay::mod_run::record(&file).unwrap().unwrap()).unwrap()
        }

        #[test]
        fn every_seat_keeps_its_own_attempts() {
            static LIMIT: AtomicU32 = AtomicU32::new(0);
            let place = Place::new("seats");
            let view = View { cars: vec![CarView::default(), CarView { shield: true, ..CarView::default() }], tows: vec![(1, 0)], ..Default::default() };
            let rules: Arc<dyn Rules> = Arc::new(Seen(Mutex::new(view)));
            let tapes: Vec<_> = (0..2).map(|k| place.tape(&LIMIT, Single { player: k, seat: Some(k) }, ["", "Somebody"][k], Some(rules.clone()))).collect();
            // Around the record of the whole race, as with game modes.
            let race = Tape::new(about(2), None, Some(rules.clone()));
            let mut sims: Vec<_> = (0..2)
                .map(|k| {
                    let inner = wrap(&race, k, Fake::new(10.0 * k as f32, 450), Jumps::default());
                    wrap(&tapes[k], 0, inner, Jumps::default())
                })
                .collect();
            // Switched off nothing is taken down, let alone written.
            sims.iter_mut().for_each(|s| drop(s.step(400).unwrap()));
            assert!(tapes.iter().all(|t| t.run().is_none() && lock(&t.reel).rows == 0));
            sims.iter_mut().for_each(|s| drop(s.restart().unwrap()));
            assert_eq!(place.names(), [""; 0]);

            LIMIT.store(1000, Ordering::Release);
            sims.iter_mut().for_each(|s| drop(s.restart().unwrap()));
            // The first gives up, starts once more by mistake and then leaves; the second arrives and leaves later.
            sims[0].step(350).unwrap();
            sims[1].step(500).unwrap();
            sims[0].restart().unwrap();
            sims[0].step(100).unwrap();
            sims[0].restart().unwrap();
            sims[0].step(310).unwrap();
            crate::writing::finish_writing();
            drop(sims.remove(0));
            crate::writing::finish_writing();
            sims.clear();
            assert_eq!(place.names(), ["00001 open 0-03-50 cp7 P1 (Mod)", "00002 open 0-03-10 cp6 P1 (Mod)", "00003 finish 0-04-50 P2 (Mod)"]);

            let files = place.kept();
            let (cars, bad) = tmf_replay::imported::read_all(&files, &Default::default());
            assert_eq!((cars.len(), bad), (3, 0));
            let own = tmf_replay::Player::default().nickname;
            let seen: Vec<_> = cars.iter().map(|c| (c.name.as_str(), c.race_time_ms, c.path.pose_at(1000.0).unwrap().position[0])).collect();
            assert_eq!(seen, [(own.as_str(), None, 0.0), (own.as_str(), None, 0.0), ("Somebody", None, 10.0)]);
            let run = recorded(&files[2]);
            assert_eq!((run.players.len(), run.players[0].finish_ms, run.end(), players_of(&run)), (1, Some(4503), 501, 2));
            let [(0, v)] = &run.views[..] else { panic!("{:?}", run.views) };
            assert!(v.cars.len() == 1 && v.cars[0].shield && v.tows.is_empty(), "the own car alone: {v:?}");
            assert!(toml::from_str::<tmf_modes::options::RaceModes>(&run.modes).unwrap().modes == ["portal"]);
            assert_eq!(race.run().unwrap().players.len(), 2, "the record of the race is still that of both");
            std::fs::remove_dir_all(&place.dir).unwrap();
        }

        #[test]
        fn on_a_server_the_own_run_ends_with_the_race() {
            static LIMIT: AtomicU32 = AtomicU32::new(1000);
            let place = Place::new("server");
            let cars = (0..9).map(|k| CarView { at_gate: k == 7, ..CarView::default() }).collect();
            let rules: Arc<dyn Rules> = Arc::new(Seen(Mutex::new(View { cars, ..Default::default() })));
            let tape = place.tape(&LIMIT, Single { player: 7, seat: None }, "", Some(rules));
            let mut sim = wrap(&tape, 0, Fake::new(0.0, 400), Jumps::default());
            // A race that ends before the car has started.
            tape.close();
            sim.restart().unwrap();
            sim.step(320).unwrap();
            // The time is up, and the car rolls on until the next round.
            tape.close();
            sim.step(500).unwrap();
            tape.close();
            sim.restart().unwrap();
            // Arrives as the last one: what follows the finish is there too.
            sim.step(410).unwrap();
            tape.close();
            sim.step(1000).unwrap();
            // The connection is gone, the track is another one.
            crate::writing::finish_writing();
            drop(sim);
            assert_eq!(place.names(), ["00001 open 0-03-20 cp6 (Mod)", "00002 finish 0-04-00 (Mod)"]);
            // Without the file the server had sent.
            std::fs::write(place.dir.join("gone"), std::fs::read(&place.track).unwrap()).unwrap();
            let files = place.kept();
            std::fs::remove_file(&place.track).unwrap();
            let show = Arc::new(Show::of(recorded(&files[1])));
            assert_eq!((show.run.end(), show.raced(), show.run.views[0].1.cars[0].at_gate), (701, 2, true));
            let mut played = mod_play::simulation(Fake::new(0.0, 1), show);
            assert!((played.step(300).unwrap().car.position[2] - 90.0).abs() < 0.01);
            let file = tmf_replay::ReplayFile::read_path(&files[0]).unwrap();
            assert_eq!(file.embedded_map, std::fs::read(place.dir.join("gone")).unwrap(), "the track is in the replay");
            assert_eq!(Imported::read(&files[0]).unwrap().len(), 1);
            std::fs::remove_dir_all(&place.dir).unwrap();
        }

        /// Two cars of the original physics, one behind the other's back; the first drives the recorded run.
        #[test]
        #[ignore = "needs the packs and testdata/C15-Speed_4869.Replay.Gbx"]
        fn a_race_of_two_on_c15_is_the_same_with_and_without() {
            use tmf_physics::ForeverSimulation;
            static LIMIT: AtomicU32 = AtomicU32::new(0);
            let packs = tmf_paths::find_packs(None).expect("packs");
            let local = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
            let replay = if local.is_file() { local } else { std::env::var_os("TMF_C15_REPLAY").expect("TMF_C15_REPLAY").into() };
            let dir = std::env::temp_dir().join(format!("tmf-c15pair-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let place = Place { dir, track: replay.clone() };
            let events = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap().inputs().unwrap();
            let drive = |limit: Option<u32>| {
                LIMIT.store(limit.unwrap_or(0), Ordering::Release);
                let mut sims: Vec<Box<dyn Simulation>> = (0..2)
                    .map(|k| {
                        let sim: Box<dyn Simulation> = Box::new(ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap());
                        if limit.is_none() { sim } else { wrap(&place.tape(&LIMIT, Single { player: k, seat: Some(k) }, "", None), 0, sim, Jumps::default()) }
                    })
                    .collect();
                let (mut next, mut all) = (0, Vec::new());
                let mut slowest = std::time::Duration::ZERO;
                sims.iter_mut().for_each(|s| drop(s.restart().unwrap()));
                sims[1].push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
                loop {
                    let now = all.len() as i64 * 10;
                    while next < events.len() && i64::from(events[next].time_ms) <= now + 10 {
                        let e = events[next];
                        next += 1;
                        let pressed = e.switch_state == 1;
                        let action = match e.action {
                            1 => InputAction::Accelerate,
                            3 => InputAction::Brake,
                            5 => InputAction::SteerLeft,
                            6 => InputAction::SteerRight,
                            4 => {
                                sims[0].push_input(Input::Steer(e.analog as f32 / 65536.0)).unwrap();
                                continue;
                            }
                            _ => continue,
                        };
                        sims[0].push_input(Input::Switch { action, pressed }).unwrap();
                    }
                    let s = sims[0].step(1).unwrap();
                    let other = sims[1].step(1).unwrap().car;
                    let done = s.race_completed;
                    all.push((s.car, other, s.finish_time_ms));
                    if done || all.len() > 6000 {
                        break;
                    }
                }
                for s in &mut sims {
                    let at = std::time::Instant::now();
                    s.restart().unwrap();
                    slowest = slowest.max(at.elapsed());
                }
                let at = std::time::Instant::now();
                sims.clear();
                println!("switch {limit:?}: restart {slowest:?}, leaving {:?}", at.elapsed());
                all
            };
            let plain = drive(None);
            assert_eq!(plain.last().unwrap().2, Some(48_690));
            assert!(plain == drive(Some(0)), "with the switch off");
            assert_eq!(place.names(), [""; 0]);
            assert!(plain == drive(Some(1000)), "with the switch on");
            let files = place.kept();
            let names = place.names();
            assert!(names.len() == 2 && names.iter().any(|n| n.ends_with("finish 0-48-69 P1 (Mod)")) && names.iter().any(|n| n.contains(" open 0-48-69 ") && n.ends_with("P2 (Mod)")), "{names:?}");
            for (f, n) in files.iter().zip(&names) {
                println!("{n}: {} KB", std::fs::metadata(f).unwrap().len() / 1024);
                let run = recorded(f);
                let second = n.contains("P2");
                for (i, t) in plain.iter().enumerate() {
                    let car = unpack(run.row(0, i as u32 + 1).unwrap().1, 0, &run.players[0]).0.snap.car;
                    let was = if second { &t.1 } else { &t.0 };
                    assert_eq!((car.position, car.rotation, car.linear_velocity), (was.position, was.rotation, was.linear_velocity), "{n}, tick {i}");
                }
                // The ghost of the editor and the physics that shows the track of the file.
                let car = Imported::read(f).unwrap().remove(0);
                let shown = Vec3::from(car.path.pose_at(20_000.0).unwrap().position);
                let was = if second { plain[1999].1 } else { plain[1999].0 };
                assert!(shown.distance(Vec3::from(was.position)) < 0.5, "{n}: {shown} {:?}", was.position);
                let ghost = tmf_replay::GhostTrack::from_replay(&packs, f).unwrap();
                assert_eq!(ghost.source, tmf_replay::GhostSource::RecordedSamples, "not computed again");
                let track = ForeverSimulation::open(&packs, &crate::sim_factory::fv_path(f), Mode::Live).unwrap();
                let mut played = mod_play::simulation(Box::new(track), Arc::new(Show::of(run)));
                for ms in (10..=48_690).step_by(10) {
                    let was = &plain[ms / 10 - 1];
                    assert_eq!(played.step(1).unwrap().car.position, if second { was.1.position } else { was.0.position }, "{n} played, {ms} ms");
                }
                let entry = tmf_library::read_record(tmf_library::FileMeta { path: f.to_string_lossy().into_owned(), size: 0, mtime_ns: 0 });
                assert!(matches!(&entry, tmf_library::Record::Replay(r) if r.time_ms.is_none()), "{entry:?}");
            }
            std::fs::remove_dir_all(&place.dir).unwrap();
        }
    }

    /// The MediaTracker takes the car from it, nothing takes a time.
    #[cfg(feature = "fv")]
    #[test]
    fn an_attempt_is_kept_beside_the_ordinary_ones() {
        let dir = std::env::temp_dir().join(format!("tmf-modtry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let track = dir.join("t.Challenge.Gbx");
        std::fs::write(&track, tmf_editor::Map::new("Stadium", "Day", "Tape", "tmnf-rust").challenge.write().unwrap()).unwrap();
        let store = tmf_replay::ReplayStore::new(dir.join("replays"));
        let mut names = Vec::new();
        for ticks in [400, 120] {
            let tape = Tape::new(About { track: Some(track.clone()), ..about(1) }, None, None);
            let mut sim = wrap(&tape, 0, Fake::new(0.0, 150), Jumps::default());
            sim.step(ticks).unwrap();
            let reel = lock(&tape.reel).clone();
            let path = tape.write_try(reel, &store, 10).unwrap();
            names.push(path.file_name().unwrap().to_string_lossy().into_owned());
            let file = tmf_replay::ReplayFile::read_path(&path).unwrap();
            assert!(tmf_replay::mod_run::is_mod_run(&file));
            assert!(crate::ghost::Ghost::load(&path.clone().into()).is_err(), "no opponent");
            let cars = tmf_replay::imported::Imported::read(&path).unwrap();
            assert_eq!((cars.len(), cars[0].race_time_ms), (1, None));
            let z = cars[0].path.pose_at(1000.0).unwrap().position[2];
            assert!((z - 30.0).abs() < 3.5, "{z}");
        }
        assert_eq!(names, ["00001 finish 0-01-50 (Mod).Replay.Gbx", "00002 open 0-01-20 cp2 (Mod).Replay.Gbx"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Through the file, as saving and watching do it.
    #[cfg(feature = "fv")]
    #[test]
    fn the_file_keeps_the_race_and_is_no_valid_run() {
        let dir = std::env::temp_dir().join(format!("tmf-modtape-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let track = dir.join("t.Challenge.Gbx");
        std::fs::write(&track, tmf_editor::Map::new("Stadium", "Day", "Tape", "tmnf-rust").challenge.write().unwrap()).unwrap();
        let (tape, frames, _) = driven();
        let run = tape.run().unwrap();
        let bytes = write(&run, &track, &tape.note(&run), |_, _| tmf_replay::Player::default()).unwrap();
        let file = tmf_replay::ReplayFile::parse(&bytes).unwrap();
        assert!(tmf_replay::mod_run::is_mod_run(&file));
        assert_eq!((file.info.as_ref().unwrap().time_ms, file.ghost.race_time_ms), (None, None));
        let note = tmf_replay::mod_run::ModNote::of_xml(file.xml.as_deref().unwrap()).unwrap();
        assert_eq!((note.modes.as_str(), note.time_ms, note.client.as_str()), ("portal", Some(1503), env!("CARGO_PKG_VERSION")));
        let path = dir.join("r.Replay.Gbx");
        std::fs::write(&path, &bytes).unwrap();
        assert!(crate::ghost::Ghost::load(&path.clone().into()).is_err(), "no opponent");
        let show = mod_play::begin(Some(&path)).unwrap();
        assert!(mod_play::current(Some(&path)).is_some() && mod_play::current(Some(&track)).is_none());
        assert_eq!((&show.run, show.modes.modes.as_slice()), (&run, &["portal".to_string()][..]));
        let mut sim = mod_play::simulation(Fake::new(0.0, 1), show);
        assert_eq!(sim.step(200).unwrap().car, frames[200].snap.car);
        mod_play::begin(None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
