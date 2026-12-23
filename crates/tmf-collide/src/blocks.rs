//! Boxes on the track that stop cars, each solid or not for every car on its own. Whoever decides that sets the bits of a
//! seat on the thread of its simulation, right before the tick, so the threads never decide a race.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::solver::Block;

/// Bits of a word.
pub const MAX_BLOCKS: usize = 64;

#[derive(Debug, Default)]
pub struct Blocks {
    list: Vec<Block>,
    solid: Vec<AtomicU64>,
}

impl Blocks {
    /// Nothing is solid yet. What is beyond [`MAX_BLOCKS`] is left out.
    pub fn new(mut list: Vec<Block>, seats: usize) -> Blocks {
        list.truncate(MAX_BLOCKS);
        Blocks { list, solid: (0..seats).map(|_| AtomicU64::new(0)).collect() }
    }

    pub fn list(&self) -> &[Block] {
        &self.list
    }

    pub fn set(&self, seat: usize, solid: u64) {
        if let Some(s) = self.solid.get(seat) {
            s.store(solid, Ordering::Release);
        }
    }

    pub fn solid(&self, seat: usize) -> u64 {
        self.solid.get(seat).map_or(0, |s| s.load(Ordering::Acquire))
    }

    /// The blocks of a set of bits.
    pub(crate) fn bits(&self, solid: u64) -> impl Iterator<Item = usize> + use<> {
        (0..self.list.len()).filter(move |b| solid & 1 << b != 0)
    }
}
