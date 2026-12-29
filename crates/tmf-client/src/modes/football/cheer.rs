//! After a goal: a burst of light and smoke in the colour of the team that scored, and a look at the ball in the goal. It
//! follows from the event of the goal alone, so everybody has it, in split screen, on a server and alone, until the ball
//! hangs over the middle again.

use std::time::{Duration, Instant};

use glam::Vec3;
use tmf_modes::View;
use tmf_modes::football::Pitch;

use super::super::items::fx::Puffs;

/// If the next kickoff never comes.
const MOST: Duration = Duration::from_millis(3500);
/// The camera is at the goal after so long (s).
const THERE: f32 = 0.45;

pub struct Cheer {
    pub team: usize,
    since: Instant,
    /// Where the ball went in, and where it is.
    burst: Vec3,
    ball: Vec3,
}

impl Cheer {
    pub fn new(team: usize, ball: Vec3, now: Instant) -> Cheer {
        Cheer { team, since: now, burst: ball, ball }
    }

    /// `false`: it is over.
    pub fn look(&mut self, v: &View, now: Instant) -> bool {
        let Some(b) = v.ball.filter(|b| b.kickoff_ms == 0 && v.over.is_none() && now < self.since + MOST) else { return false };
        self.ball = Vec3::from_array(b.at);
        true
    }

    fn age(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.since).as_secs_f32()
    }

    /// Eye, what it looks at, and how much of the picture is its (0 to 1).
    pub fn camera(&self, p: &Pitch, now: Instant) -> (Vec3, Vec3, f32) {
        let [x, _, z] = p.spot.local(self.burst.to_array());
        let (end, side) = (if z < 0.0 { -1.0 } else { 1.0 }, if x < 0.0 { 1.0 } else { -1.0 });
        let age = self.age(now);
        let eye = [x * 0.3 + side * 9.0, 6.0, end * (p.length * 0.5 - 23.0 + 1.2 * age)];
        let t = (age / THERE).min(1.0);
        (Vec3::from_array(p.world(eye)), self.ball, t * t * (3.0 - 2.0 * t))
    }

    pub fn draw(&self, p: &Pitch, color: [f32; 3], now: Instant, puffs: &mut Puffs) {
        let age = self.age(now);
        let floor = p.spot.ground[1];
        puffs.cheer(self.burst, color, age, floor, 0);
        // Two smaller ones at the posts.
        let [_, _, z] = p.spot.local(self.burst.to_array());
        let line = if z < 0.0 { -0.5 } else { 0.5 } * p.length;
        for (i, x) in [-0.5, 0.5].into_iter().enumerate() {
            let at = Vec3::from_array(p.world([x * p.goal_width(), p.goal_height(), line]));
            puffs.cheer(at, color, age - 0.35 - 0.3 * i as f32, floor, 1 + i as u32);
        }
    }
}
