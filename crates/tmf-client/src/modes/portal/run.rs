//! A whole run on a track with portals as a text: the inputs and the shots, each before a tick. The tracks of the campaign
//! are proven with them, and `TMF_DRIVE=run <file>;<file>...` drives them in the client, one after the other; in split
//! screen one for each player, and on a server for the one of this computer.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use glam::{Mat4, Vec3};
use tmf_modes::portals::{Answer, Change};
use tmf_scene::{Input, InputAction, SimResult, Simulation};

use super::sim::{Shared, lock};
use super::{World, shot};

/// Ticks the car has stood at the start before the first one of a run.
pub const BEFORE: u32 = 20;

/// An input or a shot, before the tick with this number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Deed {
    Switch(InputAction, bool),
    Steer(f32),
    /// Which of the two, from the driver's seat along a direction.
    Shot(u8, Vec3),
}

const SWITCHES: [(&str, InputAction); 3] = [("gas", InputAction::Accelerate), ("brake", InputAction::Brake), ("respawn", InputAction::Respawn)];

#[derive(Clone)]
pub struct Run(pub Vec<(u32, Deed)>);

impl Run {
    /// `<tick> gas|brake|respawn 0|1`, `<tick> steer <-1..1>`, `<tick> shot 0|1 <direction>`; `None` for anything else.
    pub fn parse(text: &str) -> Option<Run> {
        let line = |l: &str| {
            let w: Vec<&str> = l.split_whitespace().collect();
            let number = |i: usize| w.get(i)?.parse::<f32>().ok().filter(|v| v.is_finite());
            let deed = match *w.get(1)? {
                "steer" => Deed::Steer(number(2)?),
                "shot" => Deed::Shot(w.get(2)?.parse().ok().filter(|s| *s < 2)?, Vec3::new(number(3)?, number(4)?, number(5)?)),
                word => Deed::Switch(SWITCHES.iter().find(|(n, _)| *n == word)?.1, *w.get(2)? == "1"),
            };
            Some((w[0].parse().ok()?, deed))
        };
        text.lines().filter(|l| !l.trim().is_empty()).map(line).collect::<Option<_>>().map(Run)
    }
}

impl std::fmt::Display for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (tick, deed) in &self.0 {
            match deed {
                Deed::Steer(v) => writeln!(f, "{tick} steer {v}")?,
                Deed::Shot(slot, d) => writeln!(f, "{tick} shot {slot} {} {} {}", d.x, d.y, d.z)?,
                Deed::Switch(a, on) => writeln!(f, "{tick} {} {}", SWITCHES.iter().find(|(_, b)| a == b).map_or("?", |s| s.0), u8::from(*on))?,
            }
        }
        Ok(())
    }
}

/// Of `TMF_DRIVE`, those that no race has taken yet.
fn next() -> Option<Run> {
    static LEFT: OnceLock<Mutex<VecDeque<Run>>> = OnceLock::new();
    let read = || {
        let all = std::env::var("TMF_DRIVE").unwrap_or_default();
        let files = all.strip_prefix("run ").into_iter().flat_map(|f| f.split(';'));
        files.filter_map(|f| {
            let run = std::fs::read_to_string(f).ok().and_then(|t| Run::parse(&t));
            if run.is_none() {
                eprintln!("TMF_DRIVE: {f} is no run");
            }
            run
        }).collect()
    };
    LEFT.get_or_init(|| Mutex::new(read())).lock().unwrap_or_else(PoisonError::into_inner).pop_front()
}

/// Drives a car by a run.
pub struct Pilot {
    run: Run,
    /// Whose portals it places.
    driver: Arc<AtomicU8>,
    /// For the server, which has to pass them on.
    placed: Arc<Mutex<Vec<Change>>>,
    next: usize,
    /// Shots over all starts: the board takes only newer ones.
    shots: u32,
    world: Arc<OnceLock<World>>,
    seat: Vec3,
    reach: f32,
}

impl Pilot {
    /// The next one of `TMF_DRIVE=run ...`, if there is one.
    pub fn next(driver: Arc<AtomicU8>, placed: Arc<Mutex<Vec<Change>>>, world: &Arc<OnceLock<World>>, seat: Vec3, reach: f32) -> Option<Pilot> {
        let run = next()?;
        println!("TMF_DRIVE: a run of {} inputs and shots", run.0.len());
        Some(Pilot { run, driver, placed, next: 0, shots: 0, world: world.clone(), seat, reach })
    }

    pub fn restart(&mut self) {
        self.next = 0;
    }

    /// Does what is due before the next tick.
    pub fn act(&mut self, sim: &mut dyn Simulation, portals: &Shared) -> SimResult<()> {
        let now = sim.snapshot()?;
        while let Some((_, deed)) = self.run.0.get(self.next).filter(|(t, _)| u64::from(t + BEFORE) <= now.tick) {
            self.next += 1;
            match *deed {
                Deed::Switch(action, pressed) => sim.push_input(Input::Switch { action, pressed })?,
                Deed::Steer(v) => sim.push_input(Input::Steer(v))?,
                Deed::Shot(slot, dir) => {
                    let eye = crate::look::seat_pose(&now.car, self.seat, Mat4::IDENTITY).position.into();
                    let owner = self.driver.load(Ordering::Relaxed);
                    let ways: Vec<_> = lock(portals).pairs_for(owner).collect();
                    let Some(p) = shot(self.world.wait(), &ways, eye, dir, 0.0, self.reach).map(|s| s.portal) else {
                        eprintln!("TMF_DRIVE: no room for a portal from {eye} along {dir}");
                        continue;
                    };
                    self.shots += 1;
                    let c = Change { owner, slot, tick: self.shots, gate: Some(p.gate()) };
                    if let Answer::All(c) = lock(portals).ask(&c, now.car.position, now.tick * 10, |_| true) {
                        lock(&self.placed).push(c);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_reads_back_what_it_wrote() {
        let text = "0 gas 1
12 steer -0.25
30 shot 1 0 0.5 -1
44 respawn 1
";
        assert_eq!(Run::parse(text).unwrap().to_string(), text);
        for bad in ["0 gas", "x gas 1", "0 fly 1", "0 steer nan", "0 shot 2 0 0 1", "0 shot 1 0 0", "-1 gas 1", "5"] {
            assert!(Run::parse(bad).is_none(), "{bad}");
        }
    }
}
