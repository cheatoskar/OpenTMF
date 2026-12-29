//! Records live runs on the sim thread (`tmf_replay::RunRecorder` needs the concrete `ForeverSimulation`)
//! and writes the autosave at the finish. The sim keeps stepping after the finish; the samples of
//! the next 3 s are added to the autosave like the game does (when due, on a restart, or when the
//! track is left).

use crate::sim_factory::{OutcomeSlot, RunOutcome};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tmf_physics::ForeverSimulation;
use tmf_replay::{Player, ReplayOrigin, ReplayStore, RunRecorder, WriteOptions};
use tmf_scene::{
    CameraPose, CarModel, Input, Mode, RaceCamera, RenderScene, RenderSceneExtras, SimResult, SimSnapshot, Simulation,
    WheelState,
};

pub struct RecordingSim {
    inner: ForeverSimulation,
    rec: RunRecorder,
    slot: OutcomeSlot,
    finished: bool,
    horns_seen: u32,
    horn_open: bool,
    /// The horn is the first player's.
    has_horn: bool,
}

impl RecordingSim {
    /// On failure the simulation comes back so the run works without recording.
    #[allow(clippy::result_large_err)]
    pub fn new(inner: ForeverSimulation, scenario: &Path, player: Player) -> Result<(RecordingSim, OutcomeSlot), (ForeverSimulation, String)> {
        match ReplayStore::open_default() {
            Ok(store) => Self::with_store(inner, scenario, store, player),
            Err(e) => Err((inner, e.to_string())),
        }
    }

    #[allow(clippy::result_large_err)]
    pub fn with_store(
        inner: ForeverSimulation,
        scenario: &Path,
        store: ReplayStore,
        player: Player,
    ) -> Result<(RecordingSim, OutcomeSlot), (ForeverSimulation, String)> {
        let mut rec = match RunRecorder::new(store, player, scenario) {
            Ok(r) => r,
            Err(e) => return Err((inner, e.to_string())),
        };
        if let Ok(s) = inner.snapshot() {
            rec.observe_sim(&s, &inner);
        }
        let slot: OutcomeSlot = Arc::new(Mutex::new(None));
        let horns_seen = crate::sim_factory::HORN_PRESSES.load(std::sync::atomic::Ordering::Acquire);
        Ok((RecordingSim { inner, rec, slot: slot.clone(), finished: false, horns_seen, horn_open: false, has_horn: true }, slot))
    }

    pub fn set_autosave(&mut self, on: bool) {
        self.rec.set_autosave(on);
    }

    /// See [`RunRecorder::set_attempts_only`].
    pub fn set_attempts_only(&mut self, seat: Option<usize>) {
        self.rec.set_attempts_only(seat);
        self.has_horn = seat.unwrap_or(0) == 0;
    }

    #[allow(dead_code)]
    pub fn write_options(&self) -> &WriteOptions {
        self.rec.write_options()
    }

    #[allow(dead_code)]
    pub fn set_write_options(&mut self, options: WriteOptions) {
        self.rec.set_write_options(options);
    }

    /// Overrides the replay origin tag (`0x03092019` `tail_string_a`), keeping [`ReplayOrigin::Client`] default.
    #[allow(dead_code)]
    pub fn set_origin(&mut self, origin: ReplayOrigin) {
        let mut opts = self.rec.write_options().clone();
        opts.origin = origin;
        self.rec.set_write_options(opts);
    }

    fn observe(&mut self, s: &SimSnapshot) {
        if crate::sim_factory::RECORDING_MUTED.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        if s.tick == 0 {
            self.finished = false;
        }
        self.rec.observe_sim(s, &self.inner);
        // A press and release within one tick close on the next tick.
        use crate::sim_factory::{HORN_HELD, HORN_PRESSES};
        use std::sync::atomic::Ordering::Acquire;
        if self.horn_open && !HORN_HELD.load(Acquire) {
            self.rec.horn(false);
            self.horn_open = false;
        }
        let horns = HORN_PRESSES.load(Acquire);
        if self.has_horn && horns != self.horns_seen {
            self.horns_seen = horns;
            if self.horn_open {
                self.rec.horn(false);
            }
            self.rec.horn(true);
            self.horn_open = true;
        }
        if s.race_completed && !self.finished {
            self.finished = true;
            let r = self
                .rec
                .finish(&self.inner)
                .map_err(|e| e.to_string())
                .and_then(|f| f.ok_or_else(|| "no finish in the last state".to_string()))
                .map(|f| RunOutcome { finish_ms: f.finish_ms, previous_best_ms: f.previous_best_ms, autosaved: f.autosaved, replay: Arc::new(f.replay) });
            if let Err(e) = &r {
                eprintln!("run not saved: {e}");
            }
            *self.slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
        }
    }
}

impl RecordingSim {
    /// The attempt is over. `leaving`: the program may end next, so nothing is left to another thread.
    fn keep_try(&mut self, leaving: bool) {
        use std::sync::atomic::Ordering::Acquire;
        let limit = crate::sim_factory::KEEP_TRIES.load(Acquire) as usize;
        // Left while the finished run is shown again: it has not been kept yet.
        let shown = crate::sim_factory::RECORDING_MUTED.load(Acquire) && !(leaving && self.finished);
        if limit == 0 || shown {
            return;
        }
        let write = move |t: tmf_replay::tries::Try| {
            if let Err(e) = t.write(limit) {
                eprintln!("attempt not saved: {e}");
            }
        };
        match self.rec.take_try(&self.inner) {
            Ok(Some(t)) if leaving => write(t),
            Ok(Some(t)) => crate::writing::in_background(move || write(t)),
            Ok(None) => {}
            Err(e) => eprintln!("attempt not saved: {e}"),
        }
    }
}

/// The autosave of a track, if there is one.
pub fn autosave_of(track: &Path) -> Option<PathBuf> {
    let challenge = tmf_replay::file::challenge_bytes(&std::fs::read(track).ok()?).ok()?;
    let map = tmf_replay::MapInfo::from_challenge(&challenge).ok()?;
    let store = ReplayStore::open_default().ok()?;
    store.sort_autosave(&map);
    let path = store.autosave_path(&map);
    path.is_file().then_some(path)
}

/// Records the runs of the puzzle `track` as built in the editor: the autosave holds the built track, from which the
/// editor restores the solution.
pub fn puzzle_recorder(packs: PathBuf, track: PathBuf) -> tmf_editor_app::Recorder {
    let player = std::sync::OnceLock::new();
    tmf_editor_app::Recorder(Arc::new(move |sim, built: &Path| -> Box<dyn Simulation> {
        let player: &Player = player.get_or_init(|| crate::player::current(&packs, &track));
        match RecordingSim::new(sim, built, player.clone()) {
            Ok((rec, _)) => Box::new(rec),
            Err((sim, e)) => {
                eprintln!("puzzle run is not recorded: {e}");
                Box::new(sim)
            }
        }
    }))
}

impl Drop for RecordingSim {
    /// Leaving the track: the post-finish samples recorded so far go into the autosave.
    fn drop(&mut self) {
        if let Err(e) = self.rec.finish_tail() {
            eprintln!("replay tail not written: {e}");
        }
        self.keep_try(true);
    }
}

impl Simulation for RecordingSim {
    fn render_scene(&self) -> SimResult<RenderScene> {
        self.inner.render_scene()
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let s = self.inner.step(ticks)?;
        self.observe(&s);
        Ok(s)
    }
    fn snapshot(&self) -> SimResult<SimSnapshot> {
        self.inner.snapshot()
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        self.inner.push_input(input)
    }
    fn restart(&mut self) -> SimResult<SimSnapshot> {
        self.keep_try(false);
        let s = self.inner.restart()?;
        self.observe(&s);
        Ok(s)
    }
    fn car_model(&self) -> SimResult<Option<CarModel>> {
        self.inner.car_model()
    }
    fn wheel_states(&self) -> Option<[WheelState; 4]> {
        self.inner.wheel_states()
    }
    fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
        self.inner.wheel_ground()
    }
    fn turbo_type(&self) -> Option<u8> {
        self.inner.turbo_type()
    }
    fn body_tilt(&self) -> Option<tmf_scene::BodyTilt> {
        self.inner.body_tilt()
    }
    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        self.inner.race_camera(which)
    }
    fn render_scene_extras(&self) -> SimResult<Option<RenderSceneExtras>> {
        self.inner.render_scene_extras()
    }
    fn instance_block_names(&self) -> SimResult<Option<Vec<String>>> {
        self.inner.instance_block_names()
    }
    fn motion(&self) -> Option<tmf_scene::CarMotion> {
        self.inner.motion()
    }
    fn set_motion(&mut self, motion: &tmf_scene::CarMotion) -> SimResult<()> {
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
    fn car_body(&self) -> Option<tmf_scene::CarBody> {
        self.inner.car_body()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_replay::ReplayFile;

    /// The C15 test replay's inputs driven through the recorder like a live run; leaving the
    /// track before the tail is due still writes the post-finish samples, and the file replays to
    /// the original time.
    #[test]
    #[ignore = "needs the packs and testdata/C15-Speed_4869.Replay.Gbx"]
    fn recorded_run_with_tail_replays_to_the_finish() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let local = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
        let replay = if local.is_file() {
            local
        } else {
            std::env::var_os("TMF_C15_REPLAY")
                .map(PathBuf::from)
                .filter(|p| p.is_file())
                .unwrap_or(local)
        };
        let dir = std::env::temp_dir().join(format!("tmf-client-rec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let events = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap().inputs().unwrap();
        let inner = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
        let player = Player { nickname: "Tester".into(), login: "tester".into(), ..Player::default() };
        let (mut sim, slot) = RecordingSim::with_store(inner, &replay, ReplayStore::new(dir.clone()), player).map_err(|(_, e)| e).unwrap();
        crate::sim_factory::KEEP_TRIES.store(9, std::sync::atomic::Ordering::Release);
        sim.restart().unwrap();
        for ticks in [200, 500] {
            for _ in 0..ticks {
                sim.step(1).unwrap();
            }
            sim.restart().unwrap();
        }
        let mut s = sim.restart().unwrap();
        let mut next = 0;
        while !s.race_completed {
            assert!(s.race_time_ms < 60_000);
            // An event stamped T acts on the tick ending at T. Actions are FV_ACTION_* of tmf-physics-sys.
            while next < events.len() && i64::from(events[next].time_ms) <= s.race_time_ms as i64 + 10 {
                let e = events[next];
                next += 1;
                let pressed = e.switch_state == 1;
                let input = match e.action {
                    1 => Input::Switch { action: tmf_scene::InputAction::Accelerate, pressed },
                    3 => Input::Switch { action: tmf_scene::InputAction::Brake, pressed },
                    4 => Input::Steer(e.analog as f32 / 65536.0),
                    5 => Input::Switch { action: tmf_scene::InputAction::SteerLeft, pressed },
                    6 => Input::Switch { action: tmf_scene::InputAction::SteerRight, pressed },
                    _ => continue,
                };
                sim.push_input(input).unwrap();
            }
            s = sim.step(1).unwrap();
        }
        for _ in 0..150 {
            sim.step(1).unwrap();
        }
        let out = slot.lock().unwrap().clone().unwrap().unwrap();
        assert_eq!(out.finish_ms, 48_690);
        drop(sim);
        crate::sim_factory::KEEP_TRIES.store(0, std::sync::atomic::Ordering::Release);
        let path = out.autosaved.expect("autosave");
        let file = ReplayFile::read_path(&path).unwrap();
        // Two seconds are no attempt, five are one, and the finished one is there beside the autosave.
        let names = || {
            let files = std::fs::read_dir(path.with_file_name(tmf_replay::tries::FOLDER)).into_iter().flatten().flatten();
            let mut all: Vec<_> = files.map(|f| f.file_name().into_string().unwrap()).filter(|n| n.ends_with("Gbx")).collect();
            all.sort();
            all
        };
        let since = std::time::Instant::now();
        while names().len() < 2 && since.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let names = names();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names[0].starts_with("00001 open 0-0") && names[1].ends_with("finish 0-48-69.Replay.Gbx"), "{names:?}");
        let open = path.with_file_name(tmf_replay::tries::FOLDER).join(&names[0]);
        let read = ReplayFile::read_path(&open).unwrap();
        assert!(read.ghost.samples.as_ref().unwrap().count() >= 45, "the unfinished one has its way");
        let entry = tmf_library::read_record(tmf_library::FileMeta { path: open.to_string_lossy().into_owned(), size: 0, mtime_ns: 0 });
        assert!(matches!(&entry, tmf_library::Record::Replay(r) if r.time_ms.is_none()), "{entry:?}");
        let samples = file.ghost.samples.as_ref().unwrap().count();
        assert!(samples > 48_690 / 100 + 1 + 10, "{samples} samples: tail missing");
        assert_eq!(file.info.as_ref().unwrap().login, "tester");
        assert_eq!(
            file.ghost.inputs.as_ref().unwrap().tail_string_a,
            format!("{}.{}", tmf_replay::TOOL_NAME, tmf_replay::TOOL_VERSION)
        );
        assert_eq!(file.ghost.stunt_score, Some(54));
        assert_eq!(
            file.ghost.checkpoints,
            vec![(6250, 0), (16980, 21), (19620, 23), (24290, 24), (34520, 39), (41880, 42), (48690, 54)]
        );
        assert!(file.xml.as_deref().is_some_and(|x| x.contains(r#"stuntscore="54""#)));
        let mut back = ForeverSimulation::open(&packs, &path, Mode::Replay).unwrap();
        let mut snap = back.snapshot().unwrap();
        while !snap.race_completed && back.remaining_ticks() > 0 {
            snap = back.step(1).unwrap();
        }
        assert_eq!(snap.finish_time_ms, Some(48_690));
        println!("written: {}", path.display());
    }
}
