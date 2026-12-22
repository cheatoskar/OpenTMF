//! Fixed 100 Hz tick clock with an accumulator. Pure integer arithmetic (nanoseconds), so the number of
//! ticks depends only on the total elapsed time and never on the distribution of frame times.

/// One tick in nanoseconds (from `tmf_scene::TICK_MS`).
pub const TICK_NS: u64 = tmf_scene::TICK_MS as u64 * 1_000_000;

#[derive(Debug, Clone)]
pub struct TickClock {
    acc_ns: u64,
    max_lag_ns: u64,
    ticks: u64,
    dropped_ns: u64,
}

impl TickClock {
    /// `max_lag_ns`: the backlog the clock catches up at most (protection against the "spiral of death"
    /// after a long stall, e.g. a debugger). The excess is discarded and counted.
    pub fn new(max_lag_ns: u64) -> Self {
        Self { acc_ns: 0, max_lag_ns: max_lag_ns.max(TICK_NS), ticks: 0, dropped_ns: 0 }
    }

    /// Credits `dt_ns` and returns the number of ticks now due.
    pub fn advance(&mut self, dt_ns: u64) -> u32 {
        self.acc_ns = self.acc_ns.saturating_add(dt_ns);
        if self.acc_ns > self.max_lag_ns {
            self.dropped_ns += self.acc_ns - self.max_lag_ns;
            self.acc_ns = self.max_lag_ns;
        }
        let n = self.acc_ns / TICK_NS;
        self.acc_ns -= n * TICK_NS;
        self.ticks += n;
        n as u32
    }

    /// Time until the next tick.
    pub fn until_next_ns(&self) -> u64 {
        TICK_NS - self.acc_ns
    }

    /// How far the clock is past the last due tick (0 .. TICK_NS).
    pub fn leftover_ns(&self) -> u64 {
        self.acc_ns
    }

    #[cfg(test)]
    pub fn total_ticks(&self) -> u64 {
        self.ticks
    }

    #[cfg(test)]
    pub fn dropped_ns(&self) -> u64 {
        self.dropped_ns
    }

    pub fn reset(&mut self) {
        self.acc_ns = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small deterministic random generator (xorshift), no dependency needed.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn exactly_100_ticks_per_simulated_second_with_jittery_frames() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut clock = TickClock::new(10_000_000_000); // catch-up limit far away
        let mut t_ns = 0u64;
        let mut next_second = 1_000_000_000u64;
        let mut secs = 0u64;
        while secs < 120 {
            // Frame times between 50 µs (20 000 FPS) and 40 ms (25 FPS), with outliers in between.
            let mut dt = 50_000 + rng.next() % 40_000_000;
            if rng.next().is_multiple_of(50) {
                dt += rng.next() % 90_000_000;
            }
            // Cut off exactly at second boundaries: the tick count must be round there.
            let hit_boundary = t_ns + dt >= next_second;
            if hit_boundary {
                dt = next_second - t_ns;
            }
            t_ns += dt;
            clock.advance(dt);
            if hit_boundary {
                secs += 1;
                assert_eq!(clock.total_ticks(), secs * 100, "after {secs} s");
                next_second += 1_000_000_000;
            }
            // Intermediate state: always floor(t / 10 ms)
            assert_eq!(clock.total_ticks(), t_ns / TICK_NS);
        }
        assert_eq!(clock.dropped_ns(), 0);
    }

    #[test]
    fn single_huge_step_yields_all_ticks_without_cap() {
        let mut c = TickClock::new(u64::MAX);
        assert_eq!(c.advance(1_000_000_000), 100);
        assert_eq!(c.leftover_ns(), 0);
    }

    #[test]
    fn small_steps_accumulate() {
        let mut c = TickClock::new(1_000_000_000);
        let mut n = 0;
        for _ in 0..1000 {
            n += c.advance(1_000_000); // 1000 x 1 ms
        }
        assert_eq!(n, 100);
    }

    #[test]
    fn lag_cap_drops_excess_instead_of_spiralling() {
        let mut c = TickClock::new(250_000_000);
        assert_eq!(c.advance(5_000_000_000), 25);
        assert_eq!(c.dropped_ns(), 4_750_000_000);
        assert!(c.until_next_ns() > 0 && c.until_next_ns() <= TICK_NS);
    }
}
