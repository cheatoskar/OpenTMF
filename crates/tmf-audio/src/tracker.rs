//! Turns consecutive `SimSnapshot`s into mixer inputs and one-shot events.
//! The snapshot carries no pedal state, so throttle is estimated from acceleration unless the
//! caller supplies `Controls`.

use tmf_scene::{SimSnapshot, TICK_MS};

use crate::model::lateral_speed;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Checkpoint,
    Finish,
    /// 3, 2, 1, then 0 for "go".
    Countdown(u8),
    /// A lap of a multi-lap race is complete (not the last one).
    Lap,
    Respawn,
    Impact(f32),
    Landing(f32),
    Turbo,
    GearChange,
    /// The horn key was pressed (`AudioControl::horn`); never derived from the snapshots.
    Horn,
    /// A sound of the kart items: loudness, -1 left to 1 right, and its speed (1 = as made).
    Kart { sound: crate::kart::KartSound, gain: f32, pan: f32, pitch: f32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    pub throttle: f32,
    pub brake: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inputs {
    pub rpm: f32,
    pub load: f32,
    pub speed_ms: f32,
    pub lateral_ms: f32,
    pub contact: f32,
    pub brake: f32,
}

#[derive(Clone, Copy)]
struct Prev {
    tick: u64,
    position: [f32; 3],
    velocity: [f32; 3],
    signed_speed: f32,
    gear: i32,
    contacts: usize,
    checkpoints: u32,
    laps: u32,
    respawns: u32,
    finished: bool,
}

#[derive(Default)]
pub struct Tracker {
    prev: Option<Prev>,
    load: f32,
    last: Inputs,
    impact_cooldown_s: f32,
}

const IMPACT_MIN_DV: f32 = 3.0;
const IMPACT_FULL_DV: f32 = 15.0;
const LANDING_MIN_VY: f32 = 3.0;
const LANDING_FULL_VY: f32 = 16.0;
const RESPAWN_JUMP_M: f32 = 5.0;

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// Rotates local +X by quaternion `[x, y, z, w]`.
pub fn right(q: [f32; 4]) -> [f32; 3] {
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)]
}

/// Rotates local +Z by quaternion `[x, y, z, w]`.
pub fn forward(q: [f32; 4]) -> [f32; 3] {
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    [
        2.0 * (x * z + w * y),
        2.0 * (y * z - w * x),
        1.0 - 2.0 * (x * x + y * y),
    ]
}

impl Tracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn step(
        &mut self,
        s: &SimSnapshot,
        controls: Option<Controls>,
        events: &mut Vec<Event>,
    ) -> Inputs {
        let car = &s.car;
        let contacts = car.wheel_contact.iter().filter(|&&c| c).count();
        let finished = s.race_completed || s.finish_time_ms.is_some();
        let now = Prev {
            tick: s.tick,
            position: car.position,
            velocity: car.linear_velocity,
            signed_speed: car.signed_speed,
            gear: car.gear,
            contacts,
            checkpoints: s.checkpoints_collected,
            laps: s.laps_completed,
            respawns: s.respawn_count,
            finished,
        };
        let speed_ms = car.signed_speed.abs();
        // Gear -1 is the reverse gate; the engine then runs at negative rpm (Rev layers, `engine_component`).
        let reversing = car.gear < 0;
        let rpm = if reversing { -car.rpm } else { car.rpm };
        let lateral_ms = lateral_speed(car.linear_velocity, right(car.rotation));
        let contact = contacts as f32 / 4.0;

        let Some(prev) = self.prev else {
            self.prev = Some(now);
            self.last = Inputs {
                rpm,
                load: controls.map_or(0.0, |c| if reversing { c.brake } else { c.throttle }),
                speed_ms,
                lateral_ms,
                contact,
                brake: 0.0,
            };
            return self.last;
        };
        if s.tick == prev.tick {
            return self.last;
        }
        if s.tick < prev.tick {
            self.reset();
            events.push(Event::Respawn);
            return self.step(s, controls, events);
        }
        let dt = (s.tick - prev.tick) as f32 * TICK_MS as f32 * 0.001;
        self.impact_cooldown_s = (self.impact_cooldown_s - dt).max(0.0);

        let jumped = dist(car.position, prev.position) > RESPAWN_JUMP_M.max(speed_ms * dt * 3.0 + 2.0);
        if jumped || s.respawn_count > prev.respawns {
            events.push(Event::Respawn);
        }
        if !jumped {
            let dv = dist(car.linear_velocity, prev.velocity);
            let expected = 12.0 * dt + 9.81 * dt;
            let landed = contacts >= 3 && prev.contacts <= 1 && -prev.velocity[1] > LANDING_MIN_VY;
            if landed {
                let k = ((-prev.velocity[1] - LANDING_MIN_VY) / (LANDING_FULL_VY - LANDING_MIN_VY))
                    .clamp(0.0, 1.0);
                events.push(Event::Landing(k));
                self.impact_cooldown_s = 0.3;
            } else if dv - expected > IMPACT_MIN_DV && self.impact_cooldown_s == 0.0 {
                let k = ((dv - expected - IMPACT_MIN_DV) / (IMPACT_FULL_DV - IMPACT_MIN_DV))
                    .clamp(0.0, 1.0);
                events.push(Event::Impact(k));
                self.impact_cooldown_s = 0.25;
            }
        }

        if finished && !prev.finished {
            events.push(Event::Finish);
        } else if s.laps_completed > prev.laps && !finished {
            events.push(Event::Lap);
        } else if s.checkpoints_collected > prev.checkpoints && !finished {
            events.push(Event::Checkpoint);
        }

        let accel = (car.signed_speed - prev.signed_speed) / dt * if reversing { -1.0 } else { 1.0 };
        let (target, brake) = match controls {
            Some(c) if reversing => (c.brake.clamp(0.0, 1.0), 0.0),
            Some(c) => (c.throttle.clamp(0.0, 1.0), c.brake.clamp(0.0, 1.0)),
            None => {
                let braking = if accel < -8.0 && speed_ms > 3.0 && contacts > 0 {
                    ((-accel - 8.0) / 15.0).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                ((0.5 + accel / 4.0).clamp(0.0, 1.0), braking)
            }
        };
        let k = (dt / 0.12).min(1.0);
        self.load += (target - self.load) * k;
        if car.gear > prev.gear && self.load > 0.4 && !jumped {
            events.push(Event::GearChange);
        }

        self.prev = Some(now);
        self.last = Inputs {
            rpm,
            load: self.load,
            speed_ms,
            lateral_ms,
            contact,
            brake,
        };
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::CarState;

    fn snap(tick: u64, z: f32, vz: f32) -> SimSnapshot {
        SimSnapshot {
            tick,
            car: CarState {
                position: [0.0, 1.0, z],
                rotation: [0.0, 0.0, 0.0, 1.0],
                linear_velocity: [0.0, 0.0, vz],
                signed_speed: vz,
                gear: 2,
                rpm: 5000.0,
                wheel_contact: [true; 4],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn run(snaps: &[SimSnapshot]) -> Vec<(u64, Event)> {
        let mut t = Tracker::new();
        let mut out = Vec::new();
        for s in snaps {
            let mut ev = Vec::new();
            t.step(s, None, &mut ev);
            out.extend(ev.into_iter().map(|e| (s.tick, e)));
        }
        out
    }

    fn drive(ticks: u64) -> Vec<SimSnapshot> {
        (0..ticks).map(|i| snap(i, i as f32 * 0.5, 50.0)).collect()
    }

    #[test]
    fn engine_runs_at_negative_rpm_only_in_the_reverse_gear() {
        let mut t = Tracker::new();
        let mut ev = Vec::new();
        let mut fwd = snap(0, 0.0, 20.0);
        let mut back = snap(1, 0.0, -3.0);
        assert_eq!(t.step(&fwd, None, &mut ev).rpm, 5000.0);
        back.car.gear = -1;
        assert_eq!(t.step(&back, None, &mut ev).rpm, -5000.0);
        fwd.tick = 2;
        fwd.car.gear = 3;
        assert_eq!(t.step(&fwd, None, &mut ev).rpm, 5000.0);
    }

    #[test]
    fn steady_driving_makes_no_events() {
        assert!(run(&drive(200)).is_empty());
    }

    #[test]
    fn checkpoint_fires_once_per_increment() {
        let mut v = drive(30);
        for s in &mut v[10..20] {
            s.checkpoints_collected = 1;
        }
        for s in &mut v[20..] {
            s.checkpoints_collected = 2;
        }
        let ev = run(&v);
        assert_eq!(ev, vec![(10, Event::Checkpoint), (20, Event::Checkpoint)]);
    }

    #[test]
    fn finish_replaces_the_last_checkpoint() {
        let mut v = drive(20);
        for s in &mut v[10..] {
            s.checkpoints_collected = 3;
            s.finish_time_ms = Some(48690);
            s.race_completed = true;
        }
        assert_eq!(run(&v), vec![(10, Event::Finish)]);
    }

    #[test]
    fn position_jump_is_a_respawn() {
        let mut v = drive(20);
        for (i, s) in v[10..].iter_mut().enumerate() {
            s.car.position = [300.0, 1.0, 400.0 + i as f32 * 0.5];
        }
        assert_eq!(run(&v), vec![(10, Event::Respawn)]);
    }

    #[test]
    fn respawn_counter_is_a_respawn_even_without_a_jump() {
        let mut v = drive(20);
        for s in &mut v[10..] {
            s.respawn_count = 1;
        }
        assert_eq!(run(&v), vec![(10, Event::Respawn)]);
    }

    #[test]
    fn a_completed_lap_is_a_lap_not_a_checkpoint() {
        let mut v = drive(30);
        for s in &mut v[10..] {
            s.laps_completed = 1;
            s.checkpoints_collected = 3;
        }
        assert_eq!(run(&v), vec![(10, Event::Lap)]);
    }

    #[test]
    fn tick_going_backwards_is_a_respawn() {
        let mut v = drive(10);
        v.push(snap(0, 0.0, 0.0));
        let ev = run(&v);
        assert_eq!(ev, vec![(0, Event::Respawn)]);
    }

    #[test]
    fn sudden_velocity_loss_is_an_impact_with_cooldown() {
        let mut v = drive(30);
        for s in &mut v[15..] {
            s.car.linear_velocity = [0.0, 0.0, 20.0];
            s.car.signed_speed = 20.0;
        }
        let ev = run(&v);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].0, 15);
        match ev[0].1 {
            Event::Impact(k) => assert!(k > 0.9, "strength {k}"),
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn touchdown_after_a_fall_is_a_landing() {
        let mut v = drive(30);
        for s in &mut v[..10] {
            s.car.wheel_contact = [false; 4];
            s.car.linear_velocity = [0.0, -12.0, 50.0];
        }
        for s in &mut v[10..] {
            s.car.linear_velocity = [0.0, 0.0, 50.0];
        }
        let ev = run(&v);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert!(matches!(ev[0].1, Event::Landing(k) if k > 0.5));
    }

    #[test]
    fn gear_up_under_power_is_reported() {
        let mut v: Vec<SimSnapshot> = (0..30).map(|i| snap(i, i as f32, 20.0 + i as f32 * 0.4)).collect();
        for s in &mut v[20..] {
            s.car.gear = 3;
        }
        let ev = run(&v);
        assert_eq!(ev, vec![(20, Event::GearChange)]);
    }

    #[test]
    fn explicit_controls_override_the_estimate() {
        let mut t = Tracker::new();
        let mut ev = Vec::new();
        t.step(&snap(0, 0.0, 30.0), Some(Controls { throttle: 1.0, brake: 0.0 }), &mut ev);
        let mut last = Inputs::default();
        for i in 1..80 {
            last = t.step(&snap(i, i as f32 * 0.3, 30.0), Some(Controls { throttle: 1.0, brake: 0.0 }), &mut ev);
        }
        assert!(last.load > 0.95);
    }

    #[test]
    fn forward_of_identity_is_plus_z() {
        assert_eq!(forward([0.0, 0.0, 0.0, 1.0]), [0.0, 0.0, 1.0]);
    }
}
