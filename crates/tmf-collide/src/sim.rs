//! A simulation that takes part in the collisions; everything else is passed through.

use std::sync::Arc;

use tmf_scene::*;

use crate::arena::{Arena, Entry};
use crate::blocks::Blocks;
use crate::clock;
use crate::math::{add, len, matrix, mul_transposed, narrow, quat_mul, scale, sub, unit_quat, wide};
use crate::net::Outline;
use crate::solver::{Car, Shape, Tuning, solve_with_blocks};

/// A car that moved farther than it drove in a tick by this much was put there (respawn, portal), not driven.
const PLACED_DISTANCE: f64 = 2.0;
/// Wheels on the ground from which on a car counts as driving.
const DRIVING_WHEELS: usize = 3;
/// For simulations that do not know their body: a solid box of the Stadium car's size.
const DEFAULT_BODY: CarBody =
    CarBody { mass: 800.0, inverse_inertia: [0.0009, 0.0008, 0.003], center_of_mass: [0.0; 3], max_angular_speed: 0.0 };

struct Colliding {
    inner: Box<dyn Simulation>,
    /// `None`: the cars drive through each other and only the blocks count.
    arena: Option<Arc<Arena>>,
    blocks: Arc<Blocks>,
    shape: Shape,
    tuning: Tuning,
    seat: usize,
    grounded: bool,
    respawns: u32,
    /// Finished: no obstacle any more, but blocks still stop it.
    out: bool,
    /// The simulation cannot be moved.
    refused: bool,
}

/// Puts the cars of these simulations on one track, in the same order: with `cars` they hit each other, and each is
/// stopped by the blocks that are solid for its seat. Without a readable start state they stay as they are, each alone
/// on the track.
pub fn share_track(sims: Vec<Box<dyn Simulation>>, cars: bool, blocks: Arc<Blocks>, tuning: Tuning) -> Vec<Box<dyn Simulation>> {
    share_with(sims, blocks, tuning, |shapes, blocks| cars.then(|| Arena::new(shapes, blocks, tuning)))
}

fn share_with(
    sims: Vec<Box<dyn Simulation>>, blocks: Arc<Blocks>, tuning: Tuning, arena: impl FnOnce(Vec<Shape>, Arc<Blocks>) -> Option<Arena>,
) -> Vec<Box<dyn Simulation>> {
    let shapes = match sims.iter().map(|s| shape_of(&**s)).collect::<SimResult<Vec<_>>>() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("No collisions: {e}");
            return sims;
        }
    };
    let arena = arena(shapes.clone(), blocks.clone()).map(Arc::new);
    let join = |(seat, (inner, shape)): (usize, (Box<dyn Simulation>, Shape))| {
        let (arena, blocks) = (arena.clone(), blocks.clone());
        Box::new(Colliding { inner, arena, blocks, shape, tuning, seat, grounded: false, respawns: 0, out: false, refused: false }) as Box<dyn Simulation>
    };
    sims.into_iter().zip(shapes).enumerate().map(join).collect()
}

fn shape_of(sim: &dyn Simulation) -> SimResult<Shape> {
    let o = outline(sim)?;
    Ok(Shape::new(o.ellipsoids, o.body))
}

/// The car's collision body. The snapshot has the ellipsoids in the world; this takes them back into the car.
pub fn outline(sim: &dyn Simulation) -> SimResult<Outline> {
    let snap = sim.snapshot()?;
    let q = unit_quat(snap.car.rotation.map(f64::from));
    let back = [-q[0], -q[1], -q[2], q[3]];
    let axes = matrix(q);
    let local = |e: &Ellipsoid| Ellipsoid {
        center: narrow(mul_transposed(&axes, sub(wide(e.center), wide(snap.car.position)))),
        radii: e.radii,
        rotation: quat_mul(back, e.rotation.map(f64::from)).map(|x| x as f32),
    };
    Ok(Outline { ellipsoids: snap.car_ellipsoids.iter().map(local).collect(), body: sim.car_body().unwrap_or(DEFAULT_BODY) })
}

impl Colliding {
    /// Right before a tick: takes the pushes of the other cars and stops at the blocks.
    fn meet(&mut self) {
        let tick = clock::take();
        let Some(motion) = self.inner.motion().filter(|_| !self.refused) else { return };
        let (grounded, solid, moving) = (self.grounded, self.blocks.solid(self.seat), self.blocks.moving(self.seat));
        let met = self.arena.as_ref().filter(|_| !self.out).and_then(|a| a.meet(self.seat, tick, Entry { motion, grounded, solid, moving: moving.clone() }));
        let pushed = match met {
            Some(m) => m,
            None if solid == 0 && moving.is_empty() && !self.blocks.has_walls() => return,
            // Nobody to meet, or too late for it: the blocks are there all the same.
            None => {
                let list: Vec<_> = self.blocks.bits(solid).map(|b| self.blocks.list()[b]).chain(moving).collect();
                let walls: Vec<_> = (0..list.len()).map(|b| (0, b)).collect();
                let car = Car { shape: &self.shape, motion, grounded };
                solve_with_blocks(&[car], &[], &list, &walls, TICK_MS as f32 / 1000.0, &self.tuning)[0]
            }
        };
        if pushed != motion
            && let Err(e) = self.inner.set_motion(&pushed)
        {
            eprintln!("Collisions off for player {}: {e}", self.seat + 1);
            self.refused = true;
            self.leave();
        }
    }

    fn leave(&mut self) {
        self.out = true;
        if let Some(a) = &self.arena {
            a.leave(self.seat);
        }
    }

    fn ghost(&self) {
        if let Some(a) = &self.arena {
            a.ghost(self.seat);
        }
    }

    fn observe(&mut self, before: Option<CarMotion>, s: &SimSnapshot) {
        self.grounded = s.car.wheel_contact.iter().filter(|c| **c).count() >= DRIVING_WHEELS;
        let placed = before.is_some_and(|b| {
            let driven = scale(wide(b.velocity), f64::from(TICK_MS) / 1000.0);
            len(sub(wide(s.car.position), add(wide(b.position), driven))) > PLACED_DISTANCE
        });
        if placed || s.respawn_count != self.respawns {
            self.ghost();
        }
        self.respawns = s.respawn_count;
        if s.race_completed && !self.out {
            self.leave();
        }
    }
}

impl Drop for Colliding {
    fn drop(&mut self) {
        self.leave();
    }
}

impl Simulation for Colliding {
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        for _ in 1..ticks {
            self.step(1)?;
        }
        if ticks == 0 {
            return self.inner.step(0);
        }
        self.meet();
        let before = self.inner.motion();
        let s = self.inner.step(1)?;
        self.observe(before, &s);
        Ok(s)
    }
    fn restart(&mut self) -> SimResult<SimSnapshot> {
        self.leave();
        let s = self.inner.restart()?;
        (self.out, self.refused, self.grounded, self.respawns) = (false, false, false, s.respawn_count);
        Ok(s)
    }
    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        if self.inner.motion().is_some_and(|m| len(sub(wide(m.position), wide(motion.position))) > PLACED_DISTANCE) {
            self.ghost();
        }
        self.inner.set_motion(motion)
    }
    fn motion(&self) -> Option<CarMotion> {
        self.inner.motion()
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
    fn render_scene(&self) -> SimResult<RenderScene> {
        self.inner.render_scene()
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn snapshot(&self) -> SimResult<SimSnapshot> {
        self.inner.snapshot()
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        self.inner.push_input(input)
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
    fn turbo_type(&self) -> Option<u8> {
        self.inner.turbo_type()
    }
    fn body_tilt(&self) -> Option<BodyTilt> {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solver::Block;
    use std::time::Duration;

    /// Slides along with constant speed; turns nothing.
    struct Sled {
        motion: CarMotion,
        start: CarMotion,
        tick: u64,
        respawns: u32,
        finish_at: u64,
    }

    impl Sled {
        fn boxed(x: f32, vx: f32) -> Box<dyn Simulation> {
            let start = CarMotion { position: [x, 0.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [vx, 0.0, 0.0], ..Default::default() };
            Box::new(Sled { motion: start, start, tick: 0, respawns: 0, finish_at: u64::MAX })
        }
    }

    impl Simulation for Sled {
        fn render_scene(&self) -> SimResult<RenderScene> {
            Err(SimError("no scene".into()))
        }
        fn mode(&self) -> Mode {
            Mode::Live
        }
        fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
            for _ in 0..ticks {
                self.motion.position = std::array::from_fn(|i| self.motion.position[i] + self.motion.velocity[i] * 0.01);
                self.tick += 1;
            }
            self.snapshot()
        }
        fn snapshot(&self) -> SimResult<SimSnapshot> {
            let car = CarState {
                position: self.motion.position,
                rotation: self.motion.rotation,
                linear_velocity: self.motion.velocity,
                wheel_contact: [true; 4],
                ..Default::default()
            };
            let ball = Ellipsoid { center: self.motion.position, radii: [1.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] };
            Ok(SimSnapshot {
                tick: self.tick,
                car,
                car_ellipsoids: vec![ball],
                respawn_count: self.respawns,
                race_completed: self.tick >= self.finish_at,
                ..Default::default()
            })
        }
        fn push_input(&mut self, input: Input) -> SimResult<()> {
            if matches!(input, Input::Switch { action: InputAction::Respawn, pressed: true }) {
                (self.motion, self.respawns) = (self.start, self.respawns + 1);
            }
            Ok(())
        }
        fn restart(&mut self) -> SimResult<SimSnapshot> {
            (self.motion, self.tick, self.respawns) = (self.start, 0, 0);
            self.snapshot()
        }
        fn motion(&self) -> Option<CarMotion> {
            Some(self.motion)
        }
        fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
            self.motion = *motion;
            Ok(())
        }
    }

    fn patient(shapes: Vec<Shape>, blocks: Arc<Blocks>) -> Option<Arena> {
        Some(Arena::with_wait(shapes, blocks, Tuning::default(), Duration::from_secs(20)))
    }

    fn shared(sims: Vec<Box<dyn Simulation>>) -> Vec<Box<dyn Simulation>> {
        share_with(sims, Arc::default(), Tuning::default(), patient)
    }

    fn wall(x: f32) -> Arc<Blocks> {
        Arc::new(Blocks::new(vec![Block { center: [x, 0.0, 0.0], forward: [1.0, 0.0, 0.0], up: [0.0, 1.0, 0.0], half: [8.0, 4.0, 0.5] }], 2))
    }

    #[test]
    fn a_block_stops_only_the_seats_it_is_solid_for() {
        for cars in [false, true] {
            let blocks = wall(20.0);
            blocks.set(0, 1);
            let sims = share_with(vec![Sled::boxed(0.0, 70.0), Sled::boxed(-9.0, 70.0)], blocks.clone(), Tuning::default(), |s, b| patient(s, b).filter(|_| cars));
            let sims = run(run(sims, 1, 1), 2, 30);
            let at = |k: usize, sims: &[Box<dyn Simulation>]| sims[k].motion().unwrap().position[0];
            assert!(at(0, &sims) < 18.6, "stopped at {}", at(0, &sims));
            blocks.set(0, 0);
            let sims = run(sims, 32, 45);
            assert!(at(1, &sims) > if cars { 5.0 } else { 25.0 }, "never solid for the other: {}", at(1, &sims));
        }
    }

    #[test]
    fn a_moving_block_stops_where_it_is_now() {
        for cars in [false, true] {
            let blocks = wall(-500.0);
            let at = |x: f32| Block { center: [x, 0.0, 0.0], ..blocks.list()[0] };
            blocks.set_moving(0, vec![at(20.0)]);
            let sims = share_with(vec![Sled::boxed(0.0, 70.0), Sled::boxed(-9.0, 0.0)], blocks.clone(), Tuning::default(), |s, b| patient(s, b).filter(|_| cars));
            let mut sims = run(run(sims, 1, 1), 2, 30);
            let x = sims[0].motion().unwrap().position[0];
            assert!((17.0..18.6).contains(&x), "stopped at {x}");
            blocks.set_moving(0, vec![at(60.0)]);
            let on = CarMotion { velocity: [70.0, 0.0, 0.0], ..sims[0].motion().unwrap() };
            sims[0].set_motion(&on).unwrap();
            let x = run(sims, 32, 40)[0].motion().unwrap().position[0];
            assert!((40.0..48.0).contains(&x), "gone on to {x}");
        }
    }

    #[test]
    fn a_finished_car_is_still_stopped() {
        let blocks = wall(20.0);
        blocks.set(0, 1);
        let start = CarMotion { velocity: [70.0, 0.0, 0.0], ..sled(0.0).motion };
        let done = Sled { finish_at: 1, motion: start, ..sled(0.0) };
        let out = drive(share_with(vec![Box::new(done)], blocks, Tuning::default(), patient), 60);
        assert!(out[0].position[0] < 18.6, "{out:?}");
    }

    /// Runs each simulation on an own thread. They all live until the last one is done: a dropped one leaves the track.
    fn run(sims: Vec<Box<dyn Simulation>>, first_tick: u64, ticks: u32) -> Vec<Box<dyn Simulation>> {
        let start = |mut s: Box<dyn Simulation>| {
            std::thread::spawn(move || {
                clock::announce(first_tick);
                for _ in 0..ticks {
                    s.step(1).unwrap();
                }
                s
            })
        };
        let threads: Vec<_> = sims.into_iter().map(start).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    }

    /// All enter the track in tick 1, from tick 2 on they meet.
    fn drive(sims: Vec<Box<dyn Simulation>>, ticks: u32) -> Vec<CarMotion> {
        run(run(sims, 1, 1), 2, ticks).iter().map(|s| s.motion().unwrap()).collect()
    }

    #[test]
    fn threads_meet_every_tick_and_agree() {
        let run = |swap: bool| {
            let mut sims = vec![Sled::boxed(0.0, 30.0), Sled::boxed(6.0, 0.0), Sled::boxed(12.0, 0.0)];
            if swap {
                sims.reverse();
            }
            let mut out = drive(shared(sims), 100);
            if swap {
                out.reverse();
            }
            out
        };
        let first = run(false);
        let total: f32 = first.iter().map(|m| m.velocity[0]).sum();
        assert!((total - 30.0).abs() < 1e-3, "{first:?}");
        assert!(first[1].velocity[0] > 1.0 && first[2].velocity[0] > first[0].velocity[0], "{first:?}");
        for swap in [false, true, true] {
            assert_eq!(run(swap), first);
        }
    }

    #[test]
    fn cars_on_the_same_start_do_not_touch_until_they_were_apart() {
        let out = drive(shared(vec![Sled::boxed(0.0, 10.0), Sled::boxed(0.0, 0.0)]), 50);
        assert_eq!((out[0].velocity[0], out[1].velocity[0]), (10.0, 0.0));
        assert_eq!(out[1].position[0], 0.0);
    }

    #[test]
    fn a_respawned_or_finished_car_is_no_obstacle() {
        let sims = shared(vec![Sled::boxed(0.0, 10.0), Sled::boxed(9.0, 0.0)]);
        let mut sims = run(run(sims, 1, 1), 2, 3);
        // Clear of each other until here, now put onto the other car.
        let onto = CarMotion { position: [0.6, 0.0, 0.0], ..sims[1].motion().unwrap() };
        sims[1].set_motion(&onto).unwrap();
        let out = run(sims, 5, 10);
        assert_eq!(out[1].motion().unwrap(), onto);

        let done = Sled { finish_at: 1, ..sled(3.0) };
        let out = drive(shared(vec![Sled::boxed(0.0, 10.0), Box::new(done)]), 60);
        assert_eq!((out[0].velocity[0], out[1].velocity[0]), (10.0, 0.0));
    }

    fn sled(x: f32) -> Sled {
        let start = CarMotion { position: [x, 0.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        Sled { motion: start, start, tick: 0, respawns: 0, finish_at: u64::MAX }
    }

    #[test]
    fn a_restarted_player_is_not_waited_for() {
        let mut sims = shared(vec![Sled::boxed(0.0, 0.0), Sled::boxed(9.0, 0.0)]);
        for tick in 1..4 {
            // One thread: only possible because nobody is waited for.
            clock::announce(tick);
            sims[0].step(1).unwrap();
            clock::announce(tick);
            sims[1].restart().unwrap();
            sims[1].step(1).unwrap();
            sims[1].restart().unwrap();
        }
    }

    #[test]
    fn the_shape_is_taken_back_into_the_car() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let mut s = sled(5.0);
        s.motion.rotation = [0.0, half, 0.0, half];
        let snap = s.snapshot().unwrap();
        assert_eq!(snap.car_ellipsoids[0].center, [5.0, 0.0, 0.0]);
        assert!(shape_of(&s).is_ok());
    }
}
