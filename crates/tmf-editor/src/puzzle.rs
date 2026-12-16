//! Puzzle mode: the block stock of a Puzzle challenge and its counters.
//!
//! Source: the 21 United puzzle maps (`Campaigns/United/Puzzle`). A puzzle map
//! has play mode 2 (header chunk 0x03043002 and body chunk 0x0304301C) and stores its stock in the
//! `CGameCtnCollectorList` node of body chunk 0x03043011 (chunk 0x0301B000: block ident + count).
//! Everything already in the block list (start, finish, checkpoints, scenery) ships with the map;
//! the stock lists only what the player may add.

use crate::catalog::BlockCatalog;
use crate::challenge::{Block, Challenge};
use crate::ids::collection_name;
use crate::map::{Issue, Map};

/// Play mode value of Puzzle maps.
pub const PLAY_MODE_PUZZLE: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StockEntry {
    pub block: String,
    pub total: u32,
    pub placed: u32,
}

impl StockEntry {
    /// First number of the slot label ("20/20" before anything is placed, reference image 52).
    pub fn remaining(&self) -> u32 {
        self.total - self.placed
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PuzzleError {
    /// The block is not part of the stock.
    NotInStock(String),
    /// All pieces of this block are placed.
    Exhausted(String),
    /// Put back more pieces than were taken.
    NothingPlaced(String),
    /// The block came with the map, the stock does not account for it.
    FixedBlock(usize),
    /// The map rejected the placement.
    Placement(Vec<Issue>),
}

impl std::fmt::Display for PuzzleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PuzzleError::NotInStock(b) => write!(f, "{b} is not in the puzzle stock"),
            PuzzleError::Exhausted(b) => write!(f, "no {b} left"),
            PuzzleError::NothingPlaced(b) => write!(f, "no placed {b} to put back"),
            PuzzleError::FixedBlock(i) => write!(f, "block {i} belongs to the map"),
            PuzzleError::Placement(issues) => write!(f, "placement rejected: {issues:?}"),
        }
    }
}

impl std::error::Error for PuzzleError {}

/// Stock in file order (the order of the editor slots).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inventory {
    pub entries: Vec<StockEntry>,
}

impl Inventory {
    /// The collector list of the challenge; entries of another collection are skipped (none of the
    /// puzzle maps has one).
    pub fn from_challenge(ch: &Challenge) -> Inventory {
        let env = ch.environment();
        let entries = ch
            .collector_list
            .iter()
            .filter(|(ident, _)| {
                let c = collection_name(&ident.collection);
                c.is_empty() || c == env
            })
            .map(|(ident, n)| StockEntry {
                block: ident.id.as_str().to_string(),
                total: *n,
                placed: 0,
            })
            .collect();
        Inventory { entries }
    }

    pub fn get(&self, block: &str) -> Option<&StockEntry> {
        self.entries.iter().find(|e| e.block == block)
    }

    fn entry_mut(&mut self, block: &str) -> Result<&mut StockEntry, PuzzleError> {
        self.entries
            .iter_mut()
            .find(|e| e.block == block)
            .ok_or_else(|| PuzzleError::NotInStock(block.to_string()))
    }

    pub fn take(&mut self, block: &str) -> Result<(), PuzzleError> {
        let e = self.entry_mut(block)?;
        if e.remaining() == 0 {
            return Err(PuzzleError::Exhausted(block.to_string()));
        }
        e.placed += 1;
        Ok(())
    }

    pub fn put_back(&mut self, block: &str) -> Result<(), PuzzleError> {
        let e = self.entry_mut(block)?;
        if e.placed == 0 {
            return Err(PuzzleError::NothingPlaced(block.to_string()));
        }
        e.placed -= 1;
        Ok(())
    }

    pub fn total(&self) -> u32 {
        self.entries.iter().map(|e| e.total).sum()
    }

    pub fn remaining(&self) -> u32 {
        self.entries.iter().map(StockEntry::remaining).sum()
    }
}

/// A puzzle being built: stock counters plus the boundary between the map's own blocks and the
/// player's. [`Map::place`] appends, so the player's blocks are the tail of the block list as long
/// as blocks are only added and removed through this type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Puzzle {
    pub inventory: Inventory,
    fixed: usize,
}

impl Puzzle {
    /// `None` unless the map is a Puzzle map.
    pub fn from_challenge(ch: &Challenge) -> Option<Puzzle> {
        is_puzzle(ch).then(|| Puzzle {
            inventory: Inventory::from_challenge(ch),
            fixed: ch.blocks.len(),
        })
    }

    /// Number of blocks that came with the map (indices `0..fixed_blocks()`).
    pub fn fixed_blocks(&self) -> usize {
        self.fixed
    }

    pub fn is_fixed(&self, index: usize) -> bool {
        index < self.fixed
    }

    /// Places one piece from the stock; the map's placement rules apply first.
    pub fn place(
        &mut self,
        map: &mut Map,
        cat: &BlockCatalog,
        b: Block,
    ) -> Result<usize, PuzzleError> {
        let entry = self
            .inventory
            .get(&b.name)
            .ok_or_else(|| PuzzleError::NotInStock(b.name.clone()))?;
        if entry.remaining() == 0 {
            return Err(PuzzleError::Exhausted(b.name.clone()));
        }
        let name = b.name.clone();
        let index = map.place(cat, b).map_err(PuzzleError::Placement)?;
        self.inventory.take(&name)?;
        Ok(index)
    }

    /// Recomputes the counters from the player's blocks (the tail after the map's own blocks), for block lists
    /// restored or edited outside [`Puzzle::place`] and [`Puzzle::remove`].
    pub fn recount(&mut self, blocks: &[Block]) {
        let player = blocks.get(self.fixed..).unwrap_or(&[]);
        for e in &mut self.inventory.entries {
            e.placed = (player.iter().filter(|b| b.name == e.block).count() as u32).min(e.total);
        }
    }

    /// Removes a block the player placed and returns it to the stock.
    pub fn remove(&mut self, map: &mut Map, index: usize) -> Result<Block, PuzzleError> {
        if self.is_fixed(index) {
            return Err(PuzzleError::FixedBlock(index));
        }
        let name = map.blocks()[index].name.clone();
        self.inventory.put_back(&name)?;
        Ok(map.remove(index))
    }
}

pub fn is_puzzle(ch: &Challenge) -> bool {
    ch.info.play_mode == PLAY_MODE_PUZZLE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::challenge::Dir;
    use crate::ids::Ident;

    fn puzzle_map() -> Challenge {
        let mut ch = Challenge::empty("Stadium", "Day", [32, 32, 32]);
        ch.info.play_mode = PLAY_MODE_PUZZLE;
        ch.blocks.push(Block::new(
            "StadiumRoadMainStartLine",
            [10, 1, 10],
            Dir::North,
            0x1000,
        ));
        ch.collector_list = vec![
            (Ident::named("StadiumRoadMain", "Stadium", "Nadeo"), 2),
            (Ident::named("StadiumRampLow", "Stadium", "Nadeo"), 1),
        ];
        ch
    }

    #[test]
    fn stock_counts_down_and_back() {
        let ch = puzzle_map();
        let mut p = Puzzle::from_challenge(&ch).unwrap();
        assert_eq!(p.fixed_blocks(), 1);
        assert_eq!((p.inventory.total(), p.inventory.remaining()), (3, 3));
        let inv = &mut p.inventory;
        inv.take("StadiumRoadMain").unwrap();
        inv.take("StadiumRoadMain").unwrap();
        assert_eq!(
            inv.take("StadiumRoadMain"),
            Err(PuzzleError::Exhausted("StadiumRoadMain".into()))
        );
        assert_eq!(inv.get("StadiumRoadMain").unwrap().remaining(), 0);
        assert_eq!(
            inv.take("StadiumRoadMainFinishLine"),
            Err(PuzzleError::NotInStock("StadiumRoadMainFinishLine".into()))
        );
        inv.put_back("StadiumRoadMain").unwrap();
        assert_eq!(inv.get("StadiumRoadMain").unwrap().remaining(), 1);
        assert_eq!(
            inv.put_back("StadiumRampLow"),
            Err(PuzzleError::NothingPlaced("StadiumRampLow".into()))
        );
        assert_eq!(inv.remaining(), 2);
    }

    #[test]
    fn only_puzzle_maps_have_a_puzzle() {
        let mut ch = puzzle_map();
        ch.info.play_mode = 0;
        assert!(Puzzle::from_challenge(&ch).is_none());
    }

    #[test]
    fn map_blocks_are_fixed() {
        let ch = puzzle_map();
        let mut p = Puzzle::from_challenge(&ch).unwrap();
        let mut map = Map::from_challenge(ch);
        assert!(p.is_fixed(0));
        assert_eq!(p.remove(&mut map, 0), Err(PuzzleError::FixedBlock(0)));
        assert_eq!(map.blocks().len(), 1);
    }

    #[test]
    fn recount_follows_the_block_list() {
        let ch = puzzle_map();
        let mut p = Puzzle::from_challenge(&ch).unwrap();
        let mut blocks = ch.blocks.clone();
        blocks.push(Block::new("StadiumRoadMain", [1, 1, 1], Dir::North, 0x1000));
        blocks.push(Block::new("StadiumRoadMain", [2, 1, 1], Dir::North, 0x1000));
        p.recount(&blocks);
        assert_eq!(p.inventory.get("StadiumRoadMain").unwrap().remaining(), 0);
        p.recount(&blocks[..2]);
        assert_eq!(p.inventory.get("StadiumRoadMain").unwrap().remaining(), 1);
        assert_eq!(p.inventory.get("StadiumRampLow").unwrap().remaining(), 1);
    }
}
