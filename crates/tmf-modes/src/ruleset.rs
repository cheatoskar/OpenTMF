//! The rules of one mode, as [`crate::Game`] sees them.

use std::any::Any;

use crate::race::Race;
use crate::{End, Outcome, View};

/// Everything is computed from the common state of all cars at one tick ([`Race`]) and nothing else: no clock, no random
/// numbers but those of [`crate::rng`], no arithmetic but `+ - * /` and `sqrt`. So every computer gets the same bits.
pub trait ModeRules: Any + std::fmt::Debug + Send {
    /// One tick. What it does to the cars and what there is to tell goes into `out`.
    fn tick(&mut self, race: &Race, out: &mut Outcome);
    /// Adds what the picture needs; `v` has a car for each player.
    fn view(&self, _race: &Race, _v: &mut View) {}
    /// Player `k` starts again while the others go on.
    fn restart(&mut self, _k: usize) {}
    /// Player `k` is gone; somebody else may get the seat.
    fn vacate(&mut self, k: usize) {
        self.restart(k);
    }
    /// The same match again for everyone, with other random numbers.
    fn reset(&mut self, seed: u64);
    /// Ends the match before everybody has arrived.
    fn over(&self) -> Option<End> {
        None
    }
    /// Of a match of two teams that is over.
    fn winner(&self) -> Option<usize> {
        None
    }
    /// Only [`ModeRules::over`] ends the match, not who arrives or leaves.
    fn ends_itself(&self) -> bool {
        false
    }
    /// How many have to arrive for a result.
    fn least(&self, _players: usize) -> usize {
        1
    }
    /// All drive for one time, that of the last one.
    fn team(&self) -> bool {
        false
    }
    /// The effects of a tick depend on the order: lower ones go first, equal ones as they were added.
    fn turn(&self) -> u8 {
        10
    }
    fn copy(&self) -> Box<dyn ModeRules>;
}

impl Clone for Box<dyn ModeRules> {
    fn clone(&self) -> Self {
        (**self).copy()
    }
}
