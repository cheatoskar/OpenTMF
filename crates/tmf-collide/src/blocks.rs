//! Boxes on the track that stop cars, each solid or not for every car on its own. Whoever decides that sets the bits of a
//! seat on the thread of its simulation, right before the tick, so the threads never decide a race.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::solver::Block;

/// That can be solid or not: bits of a word.
pub const MAX_BLOCKS: usize = 64;

#[derive(Debug, Default)]
pub struct Blocks {
    list: Vec<Block>,
    solid: Vec<AtomicU64>,
    /// Further ones that move from tick to tick, for each seat on its own.
    moving: Vec<Mutex<Vec<Block>>>,
    /// The same from somebody else, who does not know what the first one sets.
    cubes: Vec<Mutex<Vec<Block>>>,
    /// From here on they are solid for everybody at any time and have no bit.
    walls: usize,
}

impl Blocks {
    /// Nothing is solid yet. What is beyond [`MAX_BLOCKS`] is left out.
    pub fn new(mut list: Vec<Block>, seats: usize) -> Blocks {
        list.truncate(MAX_BLOCKS);
        Blocks { walls: list.len(), list, solid: (0..seats).map(|_| AtomicU64::new(0)).collect(), moving: (0..seats).map(|_| Mutex::default()).collect(), cubes: (0..seats).map(|_| Mutex::default()).collect() }
    }

    /// The same, and `walls` behind the others that nobody has to set.
    pub fn with_walls(list: Vec<Block>, walls: Vec<Block>, seats: usize) -> Blocks {
        let mut b = Blocks::new(list, seats);
        b.list.extend(walls);
        b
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

    /// Where the moving ones near the car are in the coming tick.
    pub fn set_moving(&self, seat: usize, blocks: Vec<Block>) {
        if let Some(m) = self.moving.get(seat) {
            *m.lock().unwrap_or_else(|e| e.into_inner()) = blocks;
        }
    }

    /// Cubes that are pushed; beside [`Blocks::set_moving`].
    pub fn set_cubes(&self, seat: usize, blocks: Vec<Block>) {
        if let Some(m) = self.cubes.get(seat) {
            *m.lock().unwrap_or_else(|e| e.into_inner()) = blocks;
        }
    }

    pub fn moving(&self, seat: usize) -> Vec<Block> {
        let of = |all: &[Mutex<Vec<Block>>]| all.get(seat).map(|m| m.lock().unwrap_or_else(|e| e.into_inner()).clone()).unwrap_or_default();
        let mut both = of(&self.moving);
        both.extend(of(&self.cubes));
        both
    }

    /// The blocks of a set of bits, and the walls.
    pub(crate) fn bits(&self, solid: u64) -> impl Iterator<Item = usize> + use<> {
        (0..self.walls).filter(move |b| solid & 1 << b != 0).chain(self.walls..self.list.len())
    }

    pub(crate) fn has_walls(&self) -> bool {
        self.walls < self.list.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walls_stand_however_many_gates_there_are() {
        let at = |x: usize| Block { center: [x as f32, 0.0, 0.0], forward: [1.0, 0.0, 0.0], up: [0.0, 1.0, 0.0], half: [1.0; 3] };
        for gates in [0, 3, MAX_BLOCKS] {
            let b = Blocks::with_walls((0..gates).map(at).collect(), (100..114).map(at).collect(), 1);
            let shut = |bits| b.bits(bits).map(|i| b.list()[i].center[0] as usize).collect::<Vec<_>>();
            assert_eq!(shut(b.solid(0)), (100..114).collect::<Vec<_>>(), "{gates} open gates");
            assert_eq!(shut(u64::MAX), (0..gates).chain(100..114).collect::<Vec<_>>());
        }
    }
}
