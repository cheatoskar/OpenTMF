//! Collisions in split screen. Mode `collision`: the cars of a race hit each other (`tmf-collide`). The gates of a track stop them with or without it. How a push feels is set by
//! `tmf_collide::Tuning`; `TMF_COLLISION=restitution=0.4,spin_yaw=0.2` overrides single values for a try.
//!
//! Each player keeps the own simulation thread. With the experiment on their clocks start on a common 10 ms raster, so
//! the threads compute a tick at the same moment and meet for its collisions.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use tmf_collide::clock::{Raster, announce};
use tmf_collide::{Blocks, Tuning, share_track};
use tmf_scene::Simulation;

use super::registry::ModeEntry;
use crate::timing::TICK_NS;

/// The pushes act around the simulations, not through common rules.
pub static MODE: ModeEntry = ModeEntry::named("collision");

pub fn on() -> bool {
    crate::experiment::on(MODE.name)
}

fn raster() -> Option<Raster> {
    static RASTER: OnceLock<Raster> = OnceLock::new();
    // Between computers the server's clock counts, not a raster of this one.
    (on() && !crate::net_sim::active()).then(|| *RASTER.get_or_init(|| Raster::new(Instant::now())))
}

/// Players 1..N of a split-screen race on one track with its gates; unchanged without gates and collisions.
pub fn join(first: Box<dyn Simulation>, others: Vec<Box<dyn Simulation>>, gates: &Arc<Blocks>) -> (Box<dyn Simulation>, Vec<Box<dyn Simulation>>) {
    if others.is_empty() {
        return (gates_only(first, gates), others);
    }
    let cars = raster().is_some();
    if !cars && gates.list().is_empty() {
        return (first, others);
    }
    let set = tmf_mp::modes::collision::tuning(&crate::experiment::options().collision);
    let tuning = set.with(&std::env::var("TMF_COLLISION").unwrap_or_default()).unwrap_or_else(|e| {
        eprintln!("TMF_COLLISION: {e}; left out");
        set
    });
    println!("Collisions: cars {}, {} gates, {tuning:?}", if cars { "on" } else { "off" }, gates.list().len());
    let mut sims = share_track(std::iter::once(first).chain(others).collect(), cars, gates.clone(), tuning);
    let first = sims.remove(0);
    (first, sims)
}

/// The gates of a track and the walls of a pitch for the only car of this computer.
pub fn gates_only(sim: Box<dyn Simulation>, gates: &Arc<Blocks>) -> Box<dyn Simulation> {
    if gates.list().is_empty() {
        return sim;
    }
    share_track(vec![sim], false, gates.clone(), Tuning::default()).remove(0)
}

/// Where a simulation clock starts that would start `now`.
pub fn clock_start(now: Instant) -> Instant {
    raster().map_or(now, |r| r.start(now))
}

/// New start for a clock that is about to drop ticks after a stall: that would take it off the raster.
pub fn clock_restart(last: Instant, now: Instant, max_lag_ns: u64) -> Option<Instant> {
    let most = Duration::from_nanos(max_lag_ns.saturating_sub(2 * TICK_NS));
    let r = raster().filter(|_| now.saturating_duration_since(last) > most)?;
    Some(r.start(now.checked_sub(most)?))
}

/// The simulation thread computes the next `n` ticks, the last one due `leftover_ns` before `now`.
pub fn announce_ticks(now: Instant, leftover_ns: u64, n: u32) {
    if let Some(r) = raster() {
        let due = now.checked_sub(Duration::from_nanos(leftover_ns)).unwrap_or(now);
        announce((r.number(due) + 1).saturating_sub(u64::from(n)));
    }
}
