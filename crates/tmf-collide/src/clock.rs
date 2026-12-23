//! The common 10 ms raster of the simulation threads. Each thread keeps its own clock; started on the raster they all
//! compute a tick at the same moment, and [`announce`] tells the collision step which one it is.

use std::cell::Cell;
use std::time::{Duration, Instant};

use tmf_scene::TICK_MS;

const TICK_NS: u128 = TICK_MS as u128 * 1_000_000;

#[derive(Clone, Copy, Debug)]
pub struct Raster {
    epoch: Instant,
}

impl Raster {
    pub fn new(epoch: Instant) -> Raster {
        Raster { epoch }
    }

    /// The last raster point up to `t`: a clock started there has its first tick at the next point.
    pub fn start(&self, t: Instant) -> Instant {
        let past = t.saturating_duration_since(self.epoch).as_nanos() % TICK_NS;
        t.checked_sub(Duration::from_nanos(past as u64)).unwrap_or(t)
    }

    /// Number of the raster point nearest to `due`.
    pub fn number(&self, due: Instant) -> u64 {
        ((due.saturating_duration_since(self.epoch).as_nanos() + TICK_NS / 2) / TICK_NS) as u64
    }
}

thread_local! {
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

/// The next tick computed on this thread has this number, the ones after it count up.
pub fn announce(first: u64) {
    NEXT.set(first);
}

pub(crate) fn take() -> u64 {
    let n = NEXT.get();
    NEXT.set(n + 1);
    n
}
