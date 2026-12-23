//! Portals in the simulation (experiment `portal`): a [`Simulation`] around the real one that moves the car when it
//! drives into a portal. The physics itself knows nothing of it (`Simulation::set_motion`).

use crate::portal::{Entry, Portal, Rigid, enters, leave};
use crate::sim_thread::{Frame, SimView};
use glam::{Quat, Vec3};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tmf_modes::portals::Board;
use tmf_scene::{
    BodyTilt, CameraPose, CarModel, CarMotion, Input, Mode, RaceCamera, RenderScene, RenderSceneExtras, SimResult,
    SimSnapshot, Simulation, TICK_MS, WheelSlip, WheelState,
};

const DT: f32 = TICK_MS as f32 / 1000.0;
/// Ticks after a jump in which no portal takes the car.
const COOLDOWN: u32 = 10;
/// Ticks over which the race cameras go from the view carried through the portal to their own.
const CAMERA_BLEND: u32 = 40;
/// A race camera this far from the car has not followed it yet.
const CAMERA_LOST: f32 = 40.0;
/// Jumps kept for the render thread, which looks at least every few ticks.
const KEEP: usize = 8;

/// The portals of all players; every car can use every one.
pub type Shared = Arc<Mutex<Board>>;

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, Debug)]
struct Jump {
    /// Counts the jumps of a simulation from 1.
    seq: u64,
    /// The snapshot of this tick is the first one behind the portal.
    tick: u64,
    motion: Rigid,
}

/// The jumps of one simulation, for its render side.
#[derive(Clone, Default)]
pub struct Jumps(Arc<Mutex<Vec<Jump>>>);

impl Jumps {
    /// How often the car went through a portal since the race was loaded (`tmf_modes::portals::jump_mark`).
    #[allow(dead_code)] // for the car states of the network race
    pub fn count(&self) -> u64 {
        lock(&self.0).last().map_or(0, |j| j.seq)
    }

    /// What moved the car in this tick.
    pub fn at(&self, tick: u64) -> Option<Rigid> {
        lock(&self.0).iter().rfind(|j| j.tick == tick).map(|j| j.motion)
    }

    pub fn push(&self, tick: u64, motion: Rigid) {
        let mut jumps = lock(&self.0);
        if jumps.len() >= KEEP {
            jumps.remove(0);
        }
        let seq = jumps.last().map_or(0, |j| j.seq) + 1;
        jumps.push(Jump { seq, tick, motion });
    }

    /// Ticks do not go on from the last one. The number of the last jump does, or the next one would look like an old one.
    pub fn forget(&self) {
        lock(&self.0).iter_mut().for_each(|j| j.tick = u64::MAX);
    }

    /// Call after every `SimView::refresh` that brought something new. If the car jumped between the two frames, the
    /// earlier one moves along, so what is drawn between them stays on the far side. Returns whether the car jumped
    /// since the last call (`seen`).
    pub fn join(&self, view: &mut SimView, seen: &mut u64) -> bool {
        let jumps = lock(&self.0);
        let now = view.curr.snap.tick;
        if let Some(j) = jumps.iter().rfind(|j| j.tick <= now && view.prev.snap.tick < j.tick) {
            view.prev = Arc::new(moved_frame(&view.prev, &j.motion));
        }
        let last = jumps.iter().rev().find(|j| j.tick <= now).map_or(0, |j| j.seq);
        std::mem::replace(seen, last.max(*seen)) < last
    }
}

fn moved_snapshot(s: &mut SimSnapshot, m: &Rigid) {
    let turn = |v: [f32; 3]| (m.rot * Vec3::from_array(v)).to_array();
    let rot = |q: [f32; 4]| (m.rot * Quat::from_array(q)).normalize().to_array();
    s.car.position = m.point(Vec3::from_array(s.car.position)).to_array();
    s.car.rotation = rot(s.car.rotation);
    s.car.linear_velocity = turn(s.car.linear_velocity);
    s.car.angular_velocity = turn(s.car.angular_velocity);
    for e in &mut s.car_ellipsoids {
        e.center = m.point(Vec3::from_array(e.center)).to_array();
        e.rotation = rot(e.rotation);
    }
}

pub fn moved_pose(p: &CameraPose, m: &Rigid) -> CameraPose {
    CameraPose {
        position: m.point(Vec3::from_array(p.position)).to_array(),
        rotation: (m.rot * Quat::from_array(p.rotation)).normalize().to_array(),
        forward: (m.rot * Vec3::from_array(p.forward)).to_array(),
        up: (m.rot * Vec3::from_array(p.up)).to_array(),
        ..*p
    }
}

pub fn moved_frame(f: &Frame, m: &Rigid) -> Frame {
    let mut f = f.clone();
    moved_snapshot(&mut f.snap, m);
    for c in f.cams.iter_mut().flatten() {
        *c = moved_pose(c, m);
    }
    f
}

fn motion_of(s: &SimSnapshot) -> CarMotion {
    CarMotion {
        position: s.car.position,
        rotation: s.car.rotation,
        velocity: s.car.linear_velocity,
        angular_velocity: s.car.angular_velocity,
    }
}

/// Race cameras at a jump, as poses for a car at the origin.
struct Carried {
    cams: [(RaceCamera, Option<CameraPose>); 3],
    age: u32,
}

pub struct PortalSim {
    inner: Box<dyn Simulation>,
    portals: Shared,
    /// Number of the driver on the board; a server says it only after the simulation was built.
    driver: Arc<AtomicU8>,
    jumps: Jumps,
    /// Motion after the last tick.
    last: CarMotion,
    wait: u32,
    /// The portal the car came out of, closed to it until it is clear of the opening: on the floor it would fall back in.
    left: Option<Portal>,
    carried: Option<Carried>,
    /// The simulation cannot move the car: said once, then portals do nothing.
    refused: bool,
}

impl PortalSim {
    pub fn new(inner: Box<dyn Simulation>, portals: Shared, driver: Arc<AtomicU8>) -> (PortalSim, Jumps) {
        let jumps = Jumps::default();
        let last = inner.snapshot().map(|s| motion_of(&s)).unwrap_or_default();
        (PortalSim { inner, portals, driver, jumps: jumps.clone(), last, wait: 0, left: None, carried: None, refused: false }, jumps)
    }

    /// Looks at the tick just computed; a car that drove into a portal comes out of the other one in the same tick.
    fn after_tick(&mut self, s: &mut SimSnapshot) {
        let now = self.inner.motion().unwrap_or_else(|| motion_of(s));
        let before = std::mem::replace(&mut self.last, now);
        if let Some(c) = &mut self.carried {
            c.age += 1;
            if c.age >= CAMERA_BLEND {
                self.carried = None;
            }
        }
        self.wait = self.wait.saturating_sub(1);
        self.left = self.left.filter(|p| !p.is_left_by(&now));
        if self.wait > 0 || self.refused {
            return;
        }
        let held = s.race_time_ms == 0;
        let hit = lock(&self.portals)
            .pairs_for(self.driver.load(Ordering::Relaxed))
            .map(|p| p.map(Portal::from))
            .flat_map(|[a, b]| [(a, b), (b, a)])
            .filter(|(a, _)| self.left != Some(*a))
            .find_map(|(a, b)| enters(&a, &before, &now, DT).map(|e| (a, b, e)))
            // The start holds the car.
            .filter(|(_, _, e)| *e != Entry::Dropped || !held);
        if let Some((a, b, e)) = hit {
            self.jump(&a, &b, &now, e, s);
        }
    }

    fn jump(&mut self, a: &Portal, b: &Portal, now: &CarMotion, e: Entry, s: &mut SimSnapshot) {
        let (out, rigid) = leave(a, b, now, e);
        // Before the move: `set_motion` may put the cameras elsewhere.
        let home = Rigid { rot: Quat::from_array(now.rotation).normalize().inverse(), from: Vec3::from_array(now.position), to: Vec3::ZERO };
        let cams = crate::sim_thread::RACE_CAMERAS.map(|c| (c, self.race_camera(c).map(|p| moved_pose(&p, &home))));
        if let Err(err) = self.inner.set_motion(&out) {
            eprintln!("Portal: {err}");
            self.refused = true;
            return;
        }
        self.carried = Some(Carried { cams, age: 0 });
        moved_snapshot(s, &rigid);
        // The slowest speed out of a portal may exceed the one going in.
        s.car.linear_velocity = out.velocity;
        self.last = out;
        self.wait = COOLDOWN;
        self.left = Some(*b);
        self.jumps.push(s.tick, rigid);
    }
}

impl Simulation for PortalSim {
    fn render_scene(&self) -> SimResult<RenderScene> {
        self.inner.render_scene()
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let mut last = None;
        for _ in 0..ticks {
            let mut s = self.inner.step(1)?;
            self.after_tick(&mut s);
            last = Some(s);
        }
        last.map_or_else(|| self.inner.snapshot(), Ok)
    }
    fn snapshot(&self) -> SimResult<SimSnapshot> {
        self.inner.snapshot()
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        self.inner.push_input(input)
    }
    fn restart(&mut self) -> SimResult<SimSnapshot> {
        let s = self.inner.restart()?;
        (self.last, self.wait, self.left, self.carried) = (motion_of(&s), 0, None, None);
        self.jumps.forget();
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
    fn wheel_slip(&self) -> Option<[WheelSlip; 4]> {
        self.inner.wheel_slip()
    }
    fn body_tilt(&self) -> Option<BodyTilt> {
        self.inner.body_tilt()
    }
    fn turbo_type(&self) -> Option<u8> {
        self.inner.turbo_type()
    }
    /// After a jump the camera first keeps its place relative to the car, then goes over to its own pose: the race
    /// cameras follow the car with springs that know nothing of portals.
    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        let own = self.inner.race_camera(which);
        let Some(c) = &self.carried else { return own };
        let Some(kept) = c.cams.iter().find(|(w, _)| *w == which).and_then(|(_, p)| *p) else { return own };
        let car = Vec3::from_array(self.last.position);
        let kept = moved_pose(&kept, &Rigid { rot: Quat::from_array(self.last.rotation).normalize(), from: Vec3::ZERO, to: car });
        match own {
            Some(own) if c.age > 0 && Vec3::from_array(own.position).distance(car) < CAMERA_LOST => {
                let t = c.age as f32 / CAMERA_BLEND as f32;
                Some(crate::interp::lerp_camera(&kept, &own, t * t * (3.0 - 2.0 * t)))
            }
            _ => Some(kept),
        }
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
        self.inner.set_motion(motion)?;
        self.last = *motion;
        Ok(())
    }
    fn car_body(&self) -> Option<tmf_scene::CarBody> {
        self.inner.car_body()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interp::{InterpolatedCar, interpolate};
    use tmf_modes::portals::Change;
    use tmf_scene::{CarState, SimError};

    /// A car that drives straight on, with a camera 7 m behind it that does not follow jumps for `lag` ticks.
    struct Fake {
        tick: u64,
        m: CarMotion,
        cam: Vec3,
        movable: bool,
    }

    impl Fake {
        fn start() -> Fake {
            let m = CarMotion { rotation: Quat::IDENTITY.to_array(), velocity: [0.0, 0.0, 60.0], ..Default::default() };
            Fake { tick: 0, m, cam: Vec3::new(0.0, 3.0, -7.0), movable: true }
        }
        fn snap(&self) -> SimSnapshot {
            let car = CarState {
                position: self.m.position,
                rotation: self.m.rotation,
                linear_velocity: self.m.velocity,
                angular_velocity: self.m.angular_velocity,
                ..Default::default()
            };
            SimSnapshot { tick: self.tick, car, ..Default::default() }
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
                let v = Vec3::from_array(self.m.velocity);
                self.m.position = (Vec3::from_array(self.m.position) + v * DT).to_array();
                self.cam = Vec3::from_array(self.m.position) - v.normalize() * 7.0 + Vec3::Y * 3.0;
            }
            Ok(self.snap())
        }
        fn snapshot(&self) -> SimResult<SimSnapshot> {
            Ok(self.snap())
        }
        fn push_input(&mut self, _: Input) -> SimResult<()> {
            Ok(())
        }
        fn restart(&mut self) -> SimResult<SimSnapshot> {
            *self = Fake { movable: self.movable, ..Fake::start() };
            Ok(self.snap())
        }
        fn race_camera(&self, _: RaceCamera) -> Option<CameraPose> {
            let f = Vec3::from_array(self.m.velocity).normalize();
            Some(CameraPose { position: self.cam.to_array(), rotation: self.m.rotation, forward: f.to_array(), up: [0.0, 1.0, 0.0], fov_deg: 75.0, near: None, far: None })
        }
        fn motion(&self) -> Option<CarMotion> {
            Some(self.m)
        }
        fn set_motion(&mut self, m: &CarMotion) -> SimResult<()> {
            if !self.movable {
                return Err(SimError("no".into()));
            }
            self.m = *m;
            Ok(())
        }
    }

    fn portals() -> Shared {
        let a = Portal::new(Vec3::new(0.0, 2.5, 30.0), Vec3::NEG_Z, Vec3::Y);
        let b = Portal::new(Vec3::new(500.0, 2.5, 0.0), Vec3::X, Vec3::Y);
        board(&[(0, 0, a), (3, 1, a), (0, 1, b)])
    }

    /// Owner, slot and place of each portal.
    fn board(all: &[(u8, u8, Portal)]) -> Shared {
        let mut b = Board::default();
        for (tick, (owner, slot, p)) in (1..).zip(all) {
            b.apply(&Change { owner: *owner, slot: *slot, tick, gate: Some(p.gate()) }, None);
        }
        Arc::new(Mutex::new(b))
    }

    /// Steps until the car jumped; returns the frames before and after that tick.
    fn run(sim: &mut PortalSim, jumps: &Jumps) -> Option<(Frame, Frame)> {
        let s = sim.snapshot().unwrap();
        let mut prev = Frame::capture(sim, s);
        for _ in 0..100 {
            let s = sim.step(1).unwrap();
            let curr = Frame::capture(sim, s);
            if lock(&jumps.0).iter().any(|j| j.tick == curr.snap.tick) {
                return Some((prev, curr));
            }
            prev = curr;
        }
        None
    }

    #[test]
    fn the_car_comes_out_of_the_other_portal_and_drives_on() {
        let (mut sim, jumps) = PortalSim::new(Box::new(Fake::start()), portals(), Arc::default());
        let (_, after) = run(&mut sim, &jumps).expect("jumped");
        let p = after.snap.car.position;
        assert!(p[0] > 501.0 && p[0] < 504.0, "{p:?}");
        assert!((Vec3::from_array(after.snap.car.linear_velocity) - Vec3::X * 60.0).length() < 1e-2);
        let next = sim.step(1).unwrap();
        assert!((next.car.position[0] - p[0] - 0.6).abs() < 1e-3, "the physics goes on from there");
        assert_eq!(lock(&jumps.0).len(), 1);
    }

    #[test]
    fn nothing_between_two_frames_is_drawn_between_the_portals() {
        let (mut sim, jumps) = PortalSim::new(Box::new(Fake::start()), portals(), Arc::default());
        let (before, after) = run(&mut sim, &jumps).expect("jumped");
        let j = lock(&jumps.0)[0];
        let before = moved_frame(&before, &j.motion);
        let mut out = InterpolatedCar::default();
        let mut last = f32::NEG_INFINITY;
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            interpolate(&before, &after, t, &mut out);
            assert!(out.car.position[0] > 495.0 && out.car.position[0] > last, "{:?}", out.car.position);
            last = out.car.position[0];
            let cam = out.cams[0].unwrap();
            let d = Vec3::from_array(cam.position).distance(Vec3::from_array(out.car.position));
            assert!((d - 58f32.sqrt()).abs() < 0.05, "the camera keeps its distance: {d}");
            assert!(cam.forward[0] > 0.99);
        }
        assert!((after.snap.car.position[0] - before.snap.car.position[0] - 0.6).abs() < 1e-2, "one tick of driving");
    }

    #[test]
    fn the_camera_never_leaps_after_the_portal() {
        let (mut sim, jumps) = PortalSim::new(Box::new(Fake::start()), portals(), Arc::default());
        let (_, after) = run(&mut sim, &jumps).expect("jumped");
        let mut last = Vec3::from_array(after.cams[0].unwrap().position);
        for _ in 0..CAMERA_BLEND + 5 {
            sim.step(1).unwrap();
            let p = Vec3::from_array(sim.race_camera(RaceCamera::Close).unwrap().position);
            assert!(p.distance(last) < 1.0, "{}", p.distance(last));
            last = p;
        }
        assert!(sim.carried.is_none());
    }

    #[test]
    fn one_portal_alone_or_a_fixed_car_changes_nothing() {
        let a = Portal::new(Vec3::new(0.0, 2.5, 30.0), Vec3::NEG_Z, Vec3::Y);
        let b = Portal::new(Vec3::new(500.0, 2.5, 0.0), Vec3::X, Vec3::Y);
        // The portals of two players lead nowhere together.
        let one = board(&[(0, 0, a), (1, 1, b)]);
        let (mut sim, jumps) = PortalSim::new(Box::new(Fake::start()), one, Arc::default());
        assert!(run(&mut sim, &jumps).is_none());
        let fixed = Fake { movable: false, ..Fake::start() };
        let (mut sim, jumps) = PortalSim::new(Box::new(fixed), portals(), Arc::default());
        assert!(run(&mut sim, &jumps).is_none() && sim.refused);
    }

    #[test]
    fn a_pair_of_the_track_takes_the_car_like_a_placed_one() {
        let [a, b] = lock(&portals()).pairs().next().unwrap();
        let far = Portal::new(Vec3::new(0.0, 2.5, -900.0), Vec3::Z, Vec3::Y).gate();
        let set = Arc::new(Mutex::new(Board::new(vec![[far, far], [b, a]])));
        let (mut sim, jumps) = PortalSim::new(Box::new(Fake::start()), set, Arc::default());
        let (_, after) = run(&mut sim, &jumps).expect("jumped");
        assert!(after.snap.car.position[0] > 501.0);
    }

    #[test]
    fn with_own_portals_only_a_stranger_drives_past() {
        for (own_only, driver, through) in [(false, 1, true), (true, 0, true), (true, 1, false)] {
            let set = portals();
            let o = tmf_modes::options::PortalOptions { own_only, ..Default::default() };
            let b = lock(&set).clone().with_options(&o);
            *lock(&set) = b;
            let (mut sim, jumps) = PortalSim::new(Box::new(Fake::start()), set, Arc::new(AtomicU8::new(driver)));
            assert_eq!(run(&mut sim, &jumps).is_some(), through, "{own_only} {driver}");
        }
    }

    #[test]
    fn a_restart_forgets_the_jump_but_not_its_number() {
        let (mut sim, jumps) = PortalSim::new(Box::new(Fake::start()), portals(), Arc::default());
        run(&mut sim, &jumps).expect("jumped");
        sim.restart().unwrap();
        assert!(lock(&jumps.0).iter().all(|j| j.tick == u64::MAX));
        run(&mut sim, &jumps).expect("jumps again");
        assert_eq!(jumps.count(), 2);
    }
}
