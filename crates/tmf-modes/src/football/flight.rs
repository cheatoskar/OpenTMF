//! What a car can do on the pitch that no car of the game can: thrust, jumps, turning in the air and getting off its roof.
//! Runs beside the simulation of the own car, so it answers at once, also on a server. Only speeds are changed: ground,
//! walls and gravity stay the engine's, and a car on the ground that asks for nothing drives as ever. Who drives on a wall
//! or under the roof of a bowl weighs towards it instead of down.

use super::Pitch;
use super::feel::*;
use crate::math::{self, V3};
use crate::{Effect, TICK_S, drive, pull};
use tmf_scene::CarMotion;

/// What the driver does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stick {
    pub gas: bool,
    pub brake: bool,
    /// -1 left to 1 right.
    pub steer: f32,
    /// -1 nose down to 1 nose up; a stick, beside the pedals.
    pub tilt: f32,
    pub boost: bool,
    /// Held, and how often it went down so far.
    pub jump: bool,
    pub jumps: u32,
}

/// So long after a jump the wheels may still touch the ground.
const LEAVING: u32 = 15;
/// Wheels leave the ground on every bump.
const IN_THE_AIR: u32 = 5;
const RIGHTING_TICKS: u32 = 90;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flight {
    tank: u16,
    /// Ticks of thrust so far, for the rules, which keep the tank.
    burned: u32,
    thrust: bool,
    jumps: u32,
    /// Ticks since the wheels were on the ground, and since the first jump.
    air: u32,
    jumped: Option<u32>,
    second: bool,
    /// Where the car's roof pointed at the first jump.
    away: V3,
    /// Ticks under the roof since it last had ground or a wall below its wheels.
    under: u32,
    /// Pedals that were down when the car left the ground: they are for driving and leave the nose alone.
    old: [bool; 2],
    /// The turning is the driver's.
    turned: bool,
    lies: u32,
    /// Ticks left of being set upright.
    righting: u32,
    /// Ticks left of a spin-out.
    stunned: u32,
}

impl Flight {
    pub fn tank(&self) -> u16 {
        self.tank
    }

    /// Before a tick: decides whether it has thrust. Returns the ticks of thrust so far.
    pub fn burn(&mut self, s: &Stick) -> u32 {
        self.thrust = s.boost && self.tank > 0 && self.stunned == 0;
        if self.thrust {
            self.tank -= 1;
            self.burned += 1;
        }
        self.burned
    }

    /// What the rules did to the car before this tick.
    pub fn start(&mut self, e: &Effect) {
        match *e {
            Effect::Fuel { ticks, anew } => self.tank = if anew { ticks } else { self.tank.saturating_add(ticks) }.min(TANK),
            Effect::SpinOut { lift, .. } => self.stunned = drive::spin_ticks(lift),
            Effect::Place { .. } | Effect::Respawn => self.stop(),
            _ => {}
        }
    }

    /// The car was put somewhere else, or starts again.
    pub fn stop(&mut self) {
        *self = Flight { tank: self.tank, burned: self.burned, jumps: self.jumps, thrust: self.thrust, ..Flight::default() };
    }

    /// What a car on a wall or under the roof gets as speed for a tick, so that it weighs towards that face.
    fn held(&mut self, p: &Pitch, m: &CarMotion, ground: bool) -> V3 {
        const NOTHING: V3 = [0.0; 3];
        let face = p.face(p.spot.local(m.position));
        if ground && face.is_none_or(|(_, n)| n[1] > WALL_FROM) {
            self.under = 0;
        }
        if self.jumped.is_some() || self.air > HELD_ON {
            return NOTHING;
        }
        let Some((gap, n)) = face else { return NOTHING };
        let n = p.turned(n);
        if gap > HELD_NEAR || math::dot(math::up(m.rotation), n) < 0.6 {
            return NOTHING;
        }
        let mut left = 1.0;
        if n[1] < ROOF_FROM {
            self.under += 1;
            left = 1.0 - (self.under.saturating_sub(ROOF_HELD) as f32 / (ROOF_GONE - ROOF_HELD) as f32).min(1.0);
        }
        let along = |v: V3| math::sub(v, math::scale(n, math::dot(v, n)));
        let share = ((math::length(along(m.velocity)) - HELD_FROM) / (HELD_FULL - HELD_FROM)).clamp(0.0, 1.0);
        let usual = if ground { pull::GROUND } else { pull::AIR };
        let down = [0.0, -usual, 0.0];
        let wish = math::sub(math::scale(along(down), HELD_DOWN), math::scale(n, usual));
        math::scale(math::sub(wish, down), left * share * TICK_S)
    }

    /// The motion with which the car goes into its next tick; `None`: unchanged. `wheels`: on the ground. `pitch`: the one it
    /// is on.
    pub fn step(&mut self, m: &CarMotion, wheels: usize, s: &Stick, pitch: Option<&Pitch>) -> Option<CarMotion> {
        let pressed = std::mem::replace(&mut self.jumps, s.jumps) != s.jumps;
        if self.stunned > 0 {
            self.stunned -= 1;
            return None;
        }
        let (mut v, mut w) = (m.velocity, m.angular_velocity);
        let (up, ahead) = (math::up(m.rotation), math::forward(m.rotation));
        self.jumped = self.jumped.map(|t| t + 1);
        let ground = wheels >= 2 && self.jumped.is_none_or(|t| t > LEAVING);
        let pedals = [s.gas, s.brake];
        if ground {
            (self.air, self.jumped, self.second, self.turned, self.old) = (0, None, true, false, pedals);
        } else {
            self.air += 1;
            self.old = std::array::from_fn(|i| self.old[i] && pedals[i]);
        }
        if let Some(p) = pitch {
            v = math::add(v, self.held(p, m, wheels > 0));
        }

        if wheels < 2 && up[1] < 0.35 && math::length(v) < ROOF_SPEED && self.righting == 0 {
            self.lies += 1;
        } else {
            self.lies = 0;
        }
        if self.lies >= ROOF_TICKS || pressed && self.lies > LEAVING {
            (self.righting, self.lies, self.second) = (RIGHTING_TICKS, 0, false);
            v[1] = v[1].max(RIGHTING_HOP);
        } else if pressed && self.righting == 0 {
            if self.jumped.is_none() && (ground || self.air < IN_THE_AIR) {
                v = math::add(v, math::scale(up, JUMP));
                (self.jumped, self.away) = (Some(0), up);
                // Whoever jumps with the brake wants the nose up.
                self.old[1] = false;
            } else if self.second && self.jumped.is_none_or(|t| t <= SECOND_JUMP_WITHIN) {
                if self.jumped.is_some() && self.away[1] < 0.5 {
                    v = math::add(v, math::scale(self.away, SECOND_JUMP));
                } else {
                    v[1] = v[1].max(0.0) + SECOND_JUMP;
                }
                (self.second, self.jumped) = (false, self.jumped.or(Some(0)));
            }
        }

        if self.thrust {
            let was = math::length(v);
            v = math::add(v, math::scale(ahead, THRUST * TICK_S));
            let (now, most) = (math::length(v), was.max(THRUST_TOP));
            if now > most {
                v = math::scale(v, most / now);
            }
        }

        if self.righting > 0 {
            self.righting -= 1;
            // Exactly on the roof there is no nearest way: over the side.
            let axis = math::cross(up, [0.0, 1.0, 0.0]);
            let l = math::length(axis);
            let axis = if l > 0.05 { math::scale(axis, 1.0 / l) } else { ahead };
            w = math::scale(axis, if up[1] > 0.6 { RIGHTING_TURN * l } else { RIGHTING_TURN });
            if up[1] > 0.98 {
                (self.righting, w) = (0, [0.0; 3]);
            }
        } else if self.air >= IN_THE_AIR || self.jumped.is_some() {
            w = self.turn(m, w, s);
        }
        let now = CarMotion { velocity: v, angular_velocity: w, ..*m };
        (now != *m).then_some(now)
    }

    /// Pedals and stick lift and lower the nose, steering turns the car, with the jump key held it rolls it.
    fn turn(&mut self, m: &CarMotion, w: V3, s: &Stick) -> V3 {
        let pedal = |i: usize, down: bool| if down && !self.old[i] { 1.0 } else { 0.0 };
        let nose = (pedal(1, s.brake) - pedal(0, s.gas) + s.tilt).clamp(-1.0, 1.0);
        let steer = s.steer.clamp(-1.0, 1.0);
        let (yaw, roll) = if s.jump && !self.second { (0.0, steer) } else { (steer, 0.0) };
        // The car's own axes: X left, Y up, Z ahead.
        let wish = [-nose * PITCH, -yaw * YAW, roll * ROLL];
        if wish != [0.0; 3] {
            self.turned = true;
        } else if !self.turned {
            return w;
        }
        let mut own = math::rotate_back(m.rotation, w);
        for (w, wish) in own.iter_mut().zip(wish) {
            if wish != 0.0 {
                *w += (wish - *w).clamp(-TURN_GAIN * TICK_S, TURN_GAIN * TICK_S);
            } else {
                *w *= TURN_FADE;
            }
        }
        math::rotate(m.rotation, own)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAVITY: f32 = 25.0;

    /// Falls, turns and stands on a floor, nothing more.
    struct Body {
        m: CarMotion,
        f: Flight,
        s: Stick,
    }

    impl Body {
        fn new() -> Body {
            let mut f = Flight::default();
            f.start(&Effect::Fuel { ticks: TANK, anew: true });
            Body { m: CarMotion { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() }, f, s: Stick::default() }
        }

        fn high(&self) -> f32 {
            self.m.position[1]
        }

        fn tick(&mut self) {
            self.f.burn(&self.s);
            let wheels = if self.high() <= 0.01 && math::up_y(self.m.rotation) > 0.9 { 4 } else { 0 };
            self.m = self.f.step(&self.m, wheels, &self.s, None).unwrap_or(self.m);
            self.m.velocity[1] -= GRAVITY * TICK_S;
            self.m.position = math::add(self.m.position, math::scale(self.m.velocity, TICK_S));
            if self.high() < 0.0 {
                self.m.position[1] = 0.0;
                self.m.velocity[1] = self.m.velocity[1].max(0.0);
            }
            let ([x, y, z], [a, b, c, w]) = (math::scale(self.m.angular_velocity, 0.5 * TICK_S), self.m.rotation);
            let q = [a + x * w + y * c - z * b, b + y * w + z * a - x * c, c + z * w + x * b - y * a, w - x * a - y * b - z * c];
            let l = q.iter().map(|v| v * v).sum::<f32>().sqrt();
            self.m.rotation = q.map(|v| v / l);
        }

        fn run(&mut self, ticks: u32) -> f32 {
            (0..ticks).fold(self.high(), |h, _| { self.tick(); h.max(self.high()) })
        }

        fn jump(&mut self) {
            self.s.jumps += 1;
        }
    }

    #[test]
    fn who_asks_for_nothing_drives_as_ever() {
        let mut f = Flight::default();
        for i in 0..2000 {
            let m = CarMotion { position: [0.0, 5.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [1.0, -3.0, 40.0], angular_velocity: [1.0, 2.0, 0.5] };
            f.burn(&Stick { gas: true, ..Stick::default() });
            assert_eq!(f.step(&m, if i % 300 < 100 { 4 } else { 0 }, &Stick { gas: true, ..Stick::default() }, None), None);
        }
    }

    #[test]
    fn a_second_jump_goes_higher_and_there_is_no_third() {
        let mut b = Body::new();
        b.run(5);
        b.jump();
        let one = b.run(200);
        assert!((2.7..3.4).contains(&one), "{one}");
        b.jump();
        b.run(30);
        b.jump();
        let two = b.run(20);
        b.jump();
        let two = two.max(b.run(300));
        assert!((5.0..7.5).contains(&two), "{two}");
        b.jump();
        assert!((b.run(200) - one).abs() < 0.1, "on the ground both are back");
    }

    #[test]
    fn thrust_lifts_a_car_with_its_nose_up_and_ends_with_the_tank() {
        let mut b = Body::new();
        b.run(5);
        b.jump();
        b.s.brake = true;
        b.run(35);
        (b.s.brake, b.s.boost) = (false, true);
        let nose = math::forward(b.m.rotation)[1];
        assert!((0.6..1.0).contains(&nose), "nose {nose}");
        let high = b.run(130);
        assert!(high > 8.0, "{high} m high with {} left", b.f.tank());
        b.run(200);
        assert_eq!(b.f.tank(), 0);
        assert_eq!(b.f.burn(&b.s), u32::from(TANK), "an empty tank burns nothing");
        let v = b.m.velocity;
        b.s.boost = false;
        assert!(b.f.step(&b.m, 0, &b.s, None).is_none_or(|m| m.velocity == v), "falls as ever");
        assert!(math::length(b.m.angular_velocity) < 0.1, "and turns no more");
    }

    #[test]
    fn thrust_has_an_end_and_never_slows() {
        let mut f = Flight { tank: TANK, ..Flight::default() };
        let mut m = CarMotion { rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, 100.0], ..Default::default() };
        let s = Stick { boost: true, ..Stick::default() };
        f.burn(&s);
        assert!(f.step(&m, 4, &s, None).is_none_or(|n| (math::length(n.velocity) - 100.0).abs() < 1e-3));
        m.velocity[2] = THRUST_TOP - 0.1;
        assert!((math::length(f.step(&m, 4, &s, None).unwrap().velocity) - THRUST_TOP).abs() < 1e-3);
    }

    #[test]
    fn gas_held_over_the_edge_does_not_push_the_nose_down() {
        let mut b = Body::new();
        b.s.gas = true;
        b.run(5);
        b.jump();
        b.run(25);
        assert!(math::forward(b.m.rotation)[1].abs() < 0.01);
        b.s.gas = false;
        b.tick();
        b.s.gas = true;
        b.run(15);
        assert!(math::forward(b.m.rotation)[1] < -0.1, "pressed again it does");
    }

    #[test]
    fn steering_turns_and_rolls() {
        let fly = |hold: bool| {
            let mut b = Body::new();
            b.m.position[1] = 50.0;
            b.jump();
            b.run(3);
            if hold {
                b.jump();
                b.s.jump = true;
            }
            b.s.steer = 1.0;
            b.run(30);
            (math::forward(b.m.rotation), math::up(b.m.rotation))
        };
        let (ahead, up) = fly(false);
        assert!(ahead[0] < -0.3 && up[1] > 0.99, "to the right: {ahead:?}");
        let (ahead, up) = fly(true);
        assert!(ahead[2] > 0.99 && up[0] < -0.5, "over the right side: {up:?}");
    }

    /// Letting go for a moment does not start the time under the roof again; a wall or the ground does.
    #[test]
    fn hops_do_not_keep_a_car_under_the_roof() {
        let p = Pitch { spot: crate::objects::Spot { ground: [0.0; 3], heading: 0.0 }, width: 160.0, length: 240.0, bowl: 8.0 };
        let mut f = Flight::default();
        let roof = CarMotion { position: [0.0, p.ceiling() - 0.4, 0.0], rotation: [0.0, 0.0, 1.0, 0.0], velocity: [0.0, 0.0, 40.0], ..Default::default() };
        let ground = CarMotion { position: [0.0, 0.4, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], ..roof };
        let s = Stick::default();
        let pulled = |f: &mut Flight| f.step(&roof, 4, &s, Some(&p)).map_or(0.0, |m| m.velocity[1]);
        for _ in 0..2 {
            assert!(pulled(&mut f) > 0.5, "twice its weight up to the roof");
            for t in 0..ROOF_GONE {
                pulled(&mut f);
                if t % 5 == 0 {
                    (0..20).for_each(|_| drop(f.step(&roof, 0, &s, Some(&p))));
                }
            }
            assert_eq!(pulled(&mut f), 0.0);
            assert_eq!(f.step(&ground, 4, &s, Some(&p)), None);
        }
    }

    #[test]
    fn no_car_stays_on_its_roof() {
        for q in [[0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.8, 0.6], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, -0.707, 0.707]] {
            for help in [false, true] {
                let mut b = Body::new();
                b.m.rotation = q;
                b.run(20);
                if help {
                    b.jump();
                }
                b.run(if help { 90 } else { ROOF_TICKS + 90 });
                assert!(math::up_y(b.m.rotation) > 0.9, "{q:?}, key {help}: {:?}", b.m.rotation);
            }
        }
    }

    #[test]
    fn a_hit_takes_thrust_and_jumps_for_a_while() {
        let mut b = Body::new();
        b.s.boost = true;
        b.f.start(&Effect::SpinOut { lift: true, left: false });
        b.jump();
        b.run(drive::spin_ticks(true) - 1);
        assert_eq!((b.f.tank(), b.high()), (TANK, 0.0));
        b.run(5);
        assert!(b.f.tank() < TANK);
    }
}
