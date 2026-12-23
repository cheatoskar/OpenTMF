//! Checkpoints, laps and finish as boxes. The physics only knows the game's blocks and triggers, so these tracks
//! are timed here, from the way of the car origin between two ticks.
//!
//! Like in the game: all checkpoints of a lap in any order, then the finish line; the line does not count before.
//! Unlike the game, which tests the car body against the trigger, only the car origin counts.

use crate::settings::{Gate, Place, Settings};

/// A longer way within one tick is a respawn or a portal, not driving (the game's speed limit is 2.8 m per tick).
const MAX_STEP_M: f32 = 20.0;
/// How far below its ground point a gate still counts.
const BELOW_GROUND_M: f32 = 1.0;
/// Without `fall_below`: this far under the lowest triangle.
const FALL_MARGIN_M: f32 = 50.0;

impl Place {
    pub fn forward(&self) -> [f32; 3] {
        let (s, c) = self.heading_deg.to_radians().sin_cos();
        [s, 0.0, c]
    }

    /// Car axes in the world: left, up, forward.
    pub fn axes(&self) -> [[f32; 3]; 3] {
        let [s, _, c] = self.forward();
        [[c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]]
    }

    pub fn rotation(&self) -> [f32; 4] {
        let (s, c) = (self.heading_deg.to_radians() * 0.5).sin_cos();
        [0.0, s, 0.0, c]
    }

    pub fn above(&self, height: f32) -> [f32; 3] {
        [self.ground[0], self.ground[1] + height, self.ground[2]]
    }
}

impl Gate {
    /// Share of the way from `a` to `b` at which it enters the box; 0 when `a` is inside.
    pub fn crossing(&self, a: [f32; 3], b: [f32; 3]) -> Option<f32> {
        if !a.iter().chain(&b).all(|v| v.is_finite()) {
            return None;
        }
        let [left, _, forward] = self.place.axes();
        let local = |p: [f32; 3]| {
            let d = [p[0] - self.place.ground[0], p[1] - self.place.ground[1], p[2] - self.place.ground[2]];
            [d[0] * left[0] + d[2] * left[2], d[1], d[0] * forward[0] + d[2] * forward[2]]
        };
        let (a, b) = (local(a), local(b));
        let lo = [-self.width * 0.5, -BELOW_GROUND_M, -self.depth * 0.5];
        let hi = [self.width * 0.5, self.height, self.depth * 0.5];
        let (mut enter, mut leave) = (0.0f32, 1.0f32);
        for i in 0..3 {
            let d = b[i] - a[i];
            if d.abs() < 1e-9 {
                if a[i] < lo[i] || a[i] > hi[i] {
                    return None;
                }
                continue;
            }
            let (t0, t1) = ((lo[i] - a[i]) / d, (hi[i] - a[i]) / d);
            enter = enter.max(t0.min(t1));
            leave = leave.min(t0.max(t1));
        }
        (enter <= leave).then_some(enter)
    }
}

#[derive(Clone, Debug)]
pub struct Course {
    pub laps: u32,
    pub start: Place,
    /// As set; a respawn goes to their places.
    pub checkpoints: Vec<Gate>,
    /// The same, as wide as they count.
    pub reach: Vec<Gate>,
    pub finish: Gate,
    pub fall_below: f32,
}

impl Course {
    pub fn new(s: &Settings, lowest: f32) -> Result<Course, String> {
        let c = Course {
            laps: s.laps,
            start: s.start,
            checkpoints: s.checkpoints.clone(),
            reach: s.checkpoints.clone(),
            finish: s.finish,
            fall_below: s.fall_below.unwrap_or(lowest - FALL_MARGIN_M),
        };
        if c.checkpoints.is_empty() {
            if c.laps > 1 {
                return Err("several laps need at least one checkpoint".into());
            }
            let p = c.start.above(0.5);
            if c.finish.crossing(p, p).is_some() {
                return Err("the start lies in the finish and there is no checkpoint".into());
            }
        }
        if c.start.ground[1] <= c.fall_below {
            return Err("the start lies below `fall_below`".into());
        }
        Ok(c)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passed {
    Checkpoint(usize),
    /// Finish line of a lap that is not the last one.
    Lap(u32),
    Finish,
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    taken: Vec<bool>,
    /// Over all laps, without the lap lines.
    pub checkpoints: u32,
    pub laps: u32,
    pub finished: bool,
    /// The last checkpoint of this lap; `None`: the start.
    pub respawn: Option<Place>,
}

impl Progress {
    pub fn advance(&mut self, course: &Course, from: [f32; 3], to: [f32; 3]) -> Vec<Passed> {
        self.taken.resize(course.checkpoints.len(), false);
        let step = (0..3).map(|i| (to[i] - from[i]).powi(2)).sum::<f32>().sqrt();
        let mut out = Vec::new();
        if self.finished || step.is_nan() || step > MAX_STEP_M {
            return out;
        }
        let mut hits: Vec<(f32, usize)> = course
            .reach
            .iter()
            .enumerate()
            .filter(|&(i, _)| !self.taken[i])
            .filter_map(|(i, g)| g.crossing(from, to).map(|t| (t, i)))
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let last = hits.last().map(|h| h.0);
        for (_, i) in hits {
            self.taken[i] = true;
            self.checkpoints += 1;
            self.respawn = Some(course.checkpoints[i].place);
            out.push(Passed::Checkpoint(i));
        }
        // A line entered before the last checkpoint of the same tick only counts if the car is still on it next tick.
        let line = course.finish.crossing(from, to).filter(|&l| last.is_none_or(|t| l >= t));
        if line.is_some() && self.taken.iter().all(|&x| x) {
            self.laps += 1;
            self.taken.fill(false);
            // To the start, as on the start-and-finish blocks of the game.
            self.respawn = None;
            if self.laps >= course.laps {
                self.finished = true;
                out.push(Passed::Finish);
            } else {
                out.push(Passed::Lap(self.laps));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(x: f32, heading_deg: f32) -> Gate {
        Gate { place: Place { ground: [x, 0.0, 0.0], heading_deg }, width: 10.0, height: 5.0, depth: 0.2 }
    }

    /// Along +X: checkpoints at 20 and 40, finish at 60.
    fn course(laps: u32) -> Course {
        Course {
            laps,
            start: Place { ground: [0.0; 3], heading_deg: 90.0 },
            checkpoints: vec![gate(20.0, 90.0), gate(40.0, 90.0)],
            reach: vec![gate(20.0, 90.0), gate(40.0, 90.0)],
            finish: gate(60.0, 90.0),
            fall_below: -10.0,
        }
    }

    fn drive(p: &mut Progress, c: &Course, xs: &[f32]) -> Vec<Passed> {
        xs.windows(2).flat_map(|w| p.advance(c, [w[0], 0.5, 0.0], [w[1], 0.5, 0.0])).collect()
    }

    #[test]
    fn axes_and_rotation_agree() {
        for h in [0.0, 30.0, 90.0, 200.0, -75.0] {
            let p = Place { ground: [0.0; 3], heading_deg: h };
            let q = glam::Quat::from_array(p.rotation());
            for (axis, want) in [glam::Vec3::X, glam::Vec3::Y, glam::Vec3::Z].into_iter().zip(p.axes()) {
                assert!((q * axis - glam::Vec3::from_array(want)).length() < 1e-5, "{h}");
            }
        }
        assert!((Place { ground: [0.0; 3], heading_deg: 90.0 }.forward()[0] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_thin_box_between_two_ticks_is_crossed() {
        let g = gate(20.0, 90.0);
        // 2.8 m in one tick over a box 0.2 m deep.
        let t = g.crossing([18.6, 0.5, 0.0], [21.4, 0.5, 0.0]).unwrap();
        assert!((t - 1.3 / 2.8).abs() < 1e-4, "{t}");
        assert_eq!(g.crossing([20.0, 0.5, 0.0], [23.0, 0.5, 0.0]), Some(0.0), "starts inside");
        assert!(g.crossing([18.0, 0.5, 0.0], [19.8, 0.5, 0.0]).is_none(), "stops short");
        assert!(g.crossing([18.0, 0.5, 5.2], [22.0, 0.5, 5.2]).is_none(), "beside");
        assert!(g.crossing([18.0, 5.2, 0.0], [22.0, 5.2, 0.0]).is_none(), "above");
        assert!(g.crossing([18.0, -0.5, 0.0], [22.0, -0.5, 0.0]).is_some(), "wheels in a dip");
        assert!(g.crossing([20.0, 9.0, 0.0], [20.0, 1.0, 0.0]).is_some(), "falls in from above");
        assert!(g.crossing([20.0, 0.5, 0.0], [20.0, 0.5, 0.0]).is_some(), "stands in it");
        assert!(g.crossing([f32::NAN; 3], [22.0, 0.5, 0.0]).is_none());
    }

    #[test]
    fn a_turned_box_is_crossed_along_its_heading() {
        let g = gate(20.0, 45.0);
        assert!(g.crossing([19.0, 0.5, -1.0], [21.0, 0.5, 1.0]).is_some());
        assert!(g.crossing([20.0 + 5.0, 0.5, 1.0], [20.0 + 6.0, 0.5, 0.0]).is_none());
    }

    #[test]
    fn a_lap_needs_every_checkpoint_in_any_order() {
        let c = course(2);
        let mut p = Progress::default();
        assert_eq!(drive(&mut p, &c, &[59.0, 61.0]), [], "the line does not count before the checkpoints");
        assert_eq!(drive(&mut p, &c, &[41.0, 39.0]), [Passed::Checkpoint(1)]);
        assert_eq!(drive(&mut p, &c, &[39.0, 41.0, 59.0, 61.0]), [], "one is missing");
        assert_eq!(drive(&mut p, &c, &[19.0, 21.0, 19.0]), [Passed::Checkpoint(0)], "counts once");
        assert_eq!(drive(&mut p, &c, &[59.0, 60.0, 61.0]), [Passed::Lap(1)]);
        assert_eq!((p.laps, p.checkpoints, p.finished), (1, 2, false));
        assert_eq!(p.respawn, None, "a new lap respawns at the start");
        assert_eq!(drive(&mut p, &c, &[61.0, 59.0]), [], "back over the line");
        assert_eq!(drive(&mut p, &c, &[19.0, 21.0]), [Passed::Checkpoint(0)]);
        assert_eq!(drive(&mut p, &c, &[39.0, 41.0, 59.0, 61.0]), [Passed::Checkpoint(1), Passed::Finish]);
        assert!(p.finished);
        assert_eq!(drive(&mut p, &c, &[19.0, 21.0]), [], "nothing after the finish");
    }

    #[test]
    fn checkpoint_and_line_within_one_tick_follow_the_way() {
        let mut c = course(1);
        c.checkpoints = vec![gate(20.0, 90.0)];
        c.reach = c.checkpoints.clone();
        c.finish = gate(21.0, 90.0);
        let mut p = Progress::default();
        assert_eq!(drive(&mut p, &c, &[19.0, 22.0]), [Passed::Checkpoint(0), Passed::Finish]);
        let mut p = Progress::default();
        assert_eq!(drive(&mut p, &c, &[22.0, 19.0]), [Passed::Checkpoint(0)], "the line came first");
        assert_eq!(drive(&mut p, &c, &[19.0, 22.0]), [Passed::Finish]);
    }

    #[test]
    fn a_jump_is_no_crossing() {
        let c = course(1);
        let mut p = Progress::default();
        assert_eq!(drive(&mut p, &c, &[0.0, 50.0]), []);
        assert_eq!(p.checkpoints, 0);
    }

    #[test]
    fn unusable_courses_are_refused() {
        let base = "start = 0 0 0 90\nfinish = 60 0 0 90\n";
        let of = |more: &str| Course::new(&Settings::parse(&format!("{base}{more}")).unwrap(), 0.0);
        assert_eq!(of("").unwrap().fall_below, -50.0);
        assert!(of("laps = 2").is_err());
        assert!(of("laps = 2\ncheckpoint = 20 0 0 90").is_ok());
        assert!(of("finish = 0 0 0 90").is_err());
        assert!(of("fall_below = 1").is_err());
    }
}
