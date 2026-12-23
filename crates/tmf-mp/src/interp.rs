//! Another player's car as it is shown: a little in the past, between two received states. The delay follows the
//! measured lateness of the states, so a good line shows the car closer to where it is.

use crate::state::{CarPose, Stamped};
use std::collections::VecDeque;

const KEPT: usize = 40;
const LATENESS: usize = 64;
const MIN_DELAY_MS: f64 = 40.0;
const MAX_DELAY_MS: f64 = 400.0;
/// Continues along the last velocity when the next state is missing.
const EXTRAPOLATE_MS: f64 = 120.0;
/// Without news the car goes.
const HIDE_AFTER_MS: f64 = 2000.0;
/// Two states further apart than this are not joined.
const MAX_GAP_MS: u64 = 1000;

#[derive(Debug)]
pub struct RemoteCar {
    states: VecDeque<Stamped>,
    lateness: VecDeque<f64>,
    interval_ms: f64,
    delay_ms: f64,
    last_ms: Option<f64>,
}

impl RemoteCar {
    /// `state_hz`: how often the server passes states on.
    pub fn new(state_hz: u8) -> RemoteCar {
        let interval_ms = 1000.0 / f64::from(state_hz.max(1));
        RemoteCar { states: VecDeque::new(), lateness: VecDeque::new(), interval_ms, delay_ms: 100.0, last_ms: None }
    }

    /// `now_ms`: session time of the arrival.
    pub fn push(&mut self, s: Stamped, now_ms: f64) {
        let at = self.states.iter().rposition(|o| o.at_ms <= s.at_ms);
        if at.is_some_and(|i| self.states[i].at_ms == s.at_ms) || at.is_none() && self.states.len() >= KEPT {
            return;
        }
        self.states.insert(at.map_or(0, |i| i + 1), s);
        if self.states.len() > KEPT {
            self.states.pop_front();
        }
        if self.lateness.len() >= LATENESS {
            self.lateness.pop_front();
        }
        self.lateness.push_back((now_ms - s.at_ms as f64).clamp(-MAX_DELAY_MS, MAX_DELAY_MS));
    }

    /// Covers 19 of 20 states plus the wait for the next one.
    fn wanted_delay(&self) -> f64 {
        let mut l: Vec<f64> = self.lateness.iter().copied().collect();
        l.sort_by(f64::total_cmp);
        let p95 = l.get(l.len() * 95 / 100).copied().unwrap_or(100.0);
        (p95 + self.interval_ms).clamp(MIN_DELAY_MS, MAX_DELAY_MS)
    }

    pub fn delay_ms(&self) -> f64 {
        self.delay_ms
    }

    /// The pose to draw at session time `now_ms`; `None` while nothing (recent) is known.
    pub fn sample(&mut self, now_ms: f64) -> Option<CarPose> {
        let newest = self.states.back()?.at_ms as f64;
        let wanted = self.wanted_delay();
        // The shown time runs at most a tenth faster or slower while the delay changes.
        let step = self.last_ms.map_or(f64::MAX, |l| (now_ms - l).max(0.0) * 0.1);
        self.last_ms = Some(now_ms);
        self.delay_ms += (wanted - self.delay_ms).clamp(-step, step);
        let t = now_ms - self.delay_ms;
        if t - newest > HIDE_AFTER_MS {
            return None;
        }
        let next = self.states.iter().position(|s| s.at_ms as f64 > t);
        let pose = match next {
            Some(0) => self.states[0].pose,
            Some(i) => between(&self.states[i - 1], &self.states[i], t),
            None => ahead(&self.states[self.states.len() - 1], t),
        };
        if let Some(i) = next.filter(|i| *i > 1) {
            self.states.drain(..i - 1);
        }
        Some(pose)
    }
}

fn ahead(s: &Stamped, t: f64) -> CarPose {
    let dt = ((t - s.at_ms as f64).clamp(0.0, EXTRAPOLATE_MS) / 1000.0) as f32;
    let mut p = s.pose;
    for (x, v) in p.position.iter_mut().zip(p.velocity) {
        *x += v * dt;
    }
    p
}

fn between(a: &Stamped, b: &Stamped, t: f64) -> CarPose {
    let span = b.at_ms - a.at_ms;
    let (pa, pb) = (&a.pose, &b.pose);
    let dt = span as f32 / 1000.0;
    let distance = dist(pa.position, pb.position);
    let speed = dist(pa.velocity, [0.0; 3]).max(dist(pb.velocity, [0.0; 3]));
    if (a.run, a.life) != (b.run, b.life) || span > MAX_GAP_MS || distance > 5.0 + speed * dt * 1.5 {
        return ahead(a, t);
    }
    let u = ((t - a.at_ms as f64) / span as f64).clamp(0.0, 1.0) as f32;
    let (u2, u3) = (u * u, u * u * u);
    let (h00, h10, h01, h11) = (2.0 * u3 - 3.0 * u2 + 1.0, u3 - 2.0 * u2 + u, 3.0 * u2 - 2.0 * u3, u3 - u2);
    let mix = |x: f32, y: f32| x + (y - x) * u;
    CarPose {
        position: std::array::from_fn(|i| h00 * pa.position[i] + h10 * dt * pa.velocity[i] + h01 * pb.position[i] + h11 * dt * pb.velocity[i]),
        rotation: nlerp(pa.rotation, pb.rotation, u),
        velocity: std::array::from_fn(|i| mix(pa.velocity[i], pb.velocity[i])),
        steer: mix(pa.steer, pb.steer),
        ..*pb
    }
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt()
}

/// States are 33 to 50 ms apart: the normalised blend differs from slerp by far less than the eye sees.
fn nlerp(a: [f32; 4], b: [f32; 4], u: f32) -> [f32; 4] {
    let dot: f32 = a.iter().zip(b).map(|(a, b)| a * b).sum();
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    let q: [f32; 4] = std::array::from_fn(|i| a[i] * (1.0 - u) + b[i] * sign * u);
    let len = q.iter().map(|c| c * c).sum::<f32>().sqrt();
    if len > 1e-6 { q.map(|c| c / len) } else { b }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 50 m/s along x, from session time 0.
    fn at(ms: u64, run: u8) -> Stamped {
        let pose = CarPose { position: [ms as f32 * 0.05, 0.0, 0.0], velocity: [50.0, 0.0, 0.0], ..Default::default() };
        Stamped { at_ms: ms, run, pose, ..Default::default() }
    }

    /// Largest difference to the true position at the shown time over a drive with that lateness per packet.
    fn drive(late: impl Fn(u64) -> Option<u64>) -> (f64, f64) {
        let mut car = RemoteCar::new(30);
        let mut arrivals: Vec<(u64, Stamped)> = (0..300).filter_map(|i| Some((i * 33 + late(i)?, at(i * 33, 1)))).collect();
        arrivals.sort_by_key(|(t, _)| *t);
        let mut next = 0;
        let mut worst = 0.0f64;
        for now in (0..9000).step_by(7) {
            while next < arrivals.len() && arrivals[next].0 <= now {
                car.push(arrivals[next].1, arrivals[next].0 as f64);
                next += 1;
            }
            let Some(p) = car.sample(now as f64) else { continue };
            if now > 3000 {
                worst = worst.max((f64::from(p.position[0]) - (now as f64 - car.delay_ms()) * 0.05).abs());
            }
        }
        (worst, car.delay_ms())
    }

    #[test]
    fn a_steady_line_is_shown_exactly_with_a_small_delay() {
        let (worst, delay) = drive(|_| Some(20));
        assert!(worst < 0.02, "{worst}");
        assert!((50.0..60.0).contains(&delay), "{delay}");
    }

    #[test]
    fn jitter_reordering_and_loss_stay_smooth() {
        let (worst, delay) = drive(|i| (i % 9 != 4).then_some(20 + i * 7919 % 60));
        assert!(worst < 0.05, "{worst}");
        assert!(delay < 130.0, "{delay}");
    }

    #[test]
    fn a_restart_is_not_blended() {
        let mut car = RemoteCar::new(30);
        car.push(at(1000, 1), 1000.0);
        let mut b = at(1033, 2);
        b.pose.position = [900.0, 0.0, 0.0];
        car.push(b, 1033.0);
        car.delay_ms = 0.0;
        car.last_ms = Some(1016.0);
        let x = car.sample(1016.0).unwrap().position[0];
        assert!((50.0..52.0).contains(&x), "{x}");
    }

    #[test]
    fn a_silent_car_stops_and_goes() {
        let mut car = RemoteCar::new(30);
        for i in 0..10 {
            car.push(at(i * 33, 1), (i * 33) as f64);
        }
        let last = 9.0 * 33.0;
        let x = car.sample(last + 1000.0).unwrap().position[0];
        assert!((x - (last as f32 + 120.0) * 0.05).abs() < 0.01, "{x}");
        assert!(car.sample(last + 3000.0).is_none());
    }

    #[test]
    fn repeated_and_endless_states_stay_bounded() {
        let mut car = RemoteCar::new(30);
        for i in 0..10_000 {
            car.push(at(i, 1), 0.0);
            car.push(at(i, 1), 0.0);
        }
        assert!(car.states.len() <= KEPT && car.lateness.len() <= LATENESS);
    }
}
