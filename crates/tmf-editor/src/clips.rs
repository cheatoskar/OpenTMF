//! End pieces of open block sides: which free cells hold a clip block and what each of its sides shows.
//!
//! Follows analysis of the original executable and `CreateMobilForClip` as ForeverValidator describes them
//! (`game_ctn_challenge.cpp`); `tests/clips.rs`, `clips_follow_from_the_neighbours`, compares with the game's tracks.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::catalog::{BlockCatalog, BlockKind, Side};
use crate::challenge::{Block, Dir, flags};
use crate::map::{Convention, Map, placed_units, world_side};
use crate::terrain::Terrain;

/// A free cell with a clip block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipCell {
    pub cell: [i32; 3],
    pub ground: bool,
    /// The block the track file stores: the clip of the terrain below.
    pub clip: String,
    /// The clip block whose model each world side ([`Side::ALL`]) shows.
    pub sides: [Option<String>; 4],
}

impl ClipCell {
    pub fn block(&self) -> Block {
        // The models' bits are all set in the game's files.
        let f = 0x2FC0 | if self.ground { flags::GROUND } else { 0 };
        Block::new(&self.clip, self.cell.map(|v| v as u8), Dir::North, f)
    }
}

struct Land {
    /// Clip of the terrain; frontiers take the one of the terrain they enclose.
    clip: Option<String>,
    height: i32,
    /// Height of the step, for frontiers.
    frontier: Option<i32>,
}

/// All clip cells of a map. `base_y` is the height of the plain ground's blocks.
pub fn clip_cells(map: &Map, cat: &BlockCatalog, base_y: i32) -> Vec<ClipCell> {
    let flat = |name: &str| cat.zones.iter().find(|z| z.between.is_none() && z.name == name);
    let Some(terrain) = Terrain::new(cat, base_y) else { return Vec::new() };
    let default = cat.zones.iter().find(|z| z.between.is_none() && z.block == terrain.root_block()).and_then(|z| z.clip.clone());
    let mut land: HashMap<[i32; 2], Land> = HashMap::new();
    // Clip and block of a cell's sides; road blocks end in a shape of their own and ask for no end piece.
    let mut taken: HashMap<[i32; 3], (bool, [Option<&str>; 4])> = HashMap::new();
    for b in map.blocks().iter().filter(|b| !b.is_free()) {
        let Some(info) = cat.get(&b.name) else { continue };
        if info.is_clip() {
            continue;
        }
        if info.is_terrain() {
            let y = i32::from(b.pos[1]);
            let Some(z) = cat.zones.iter().find(|z| z.block == b.name) else { continue };
            let (inner, frontier) = match &z.between {
                Some((_, child)) => (flat(child), Some(z.height)),
                None => (Some(z), None),
            };
            let l = Land { clip: inner.and_then(|z| z.clip.clone()), height: y, frontier };
            let at = [i32::from(b.pos[0]), i32::from(b.pos[2])];
            if land.get(&at).is_none_or(|o| o.height < y) {
                land.insert(at, l);
            }
            continue;
        }
        for pu in placed_units(info, b, Convention::GAME) {
            let mut sides = [None; 4];
            for (k, clip) in pu.unit.clips.iter().enumerate() {
                let step = world_side(k, b.dir, Convention::GAME);
                if let Some(s) = Side::ALL.iter().position(|s| s.step() == step) {
                    sides[s] = clip.as_deref();
                }
            }
            // Of blocks in one cell the last counts (analysis of the original executable replaces the earlier one).
            taken.insert(pu.cell, (info.kind == BlockKind::Road, sides));
        }
    }
    let size = map.grid.size.map(|v| v as i32);
    // The terrain itself takes the lowest cell of every column, whatever its height.
    let free = |c: &[i32; 3]| c[1] >= 1 && (0..3).all(|k| (0..size[k]).contains(&c[k])) && !taken.contains_key(c);
    let mut cells = BTreeSet::new();
    for (c, (road, sides)) in &taken {
        for (s, clip) in sides.iter().enumerate() {
            let step = Side::ALL[s].step();
            let n = [c[0] + step.0, c[1], c[2] + step.1];
            if clip.is_some() && !road && free(&n) {
                cells.insert(n);
            }
        }
    }
    let has_model = |clip: &str, ground: bool| cat.get(clip).is_some_and(|i| if ground { i.ground_variants > 0 } else { i.air_variants > 0 });
    let compatible = |junction: &str, clip: &str| match cat.get(junction).and_then(|i| i.asym_clip.as_deref()) {
        Some(other) => other == clip,
        None => junction == clip,
    };
    let mut out = Vec::new();
    for cell in cells {
        let l = land.get(&[cell[0], cell[2]]);
        let (height, frontier) = l.map_or((base_y, None), |l| (l.height, l.frontier));
        let Some(clip) = l.map_or(&default, |l| &l.clip).as_ref().or(default.as_ref()) else { continue };
        let ground = cell[1] == height + 1;
        let junctions: [Option<&str>; 4] = std::array::from_fn(|s| {
            let step = Side::ALL[s].step();
            let n = taken.get(&[cell[0] + step.0, cell[1], cell[2] + step.1])?;
            n.1[(s + 2) % 4].filter(|_| !n.0)
        });
        let open = junctions.iter().flatten().any(|j| !compatible(j, clip) && (has_model(clip, ground) || has_model(j, ground)));
        let buried = cell[1] <= height - frontier.unwrap_or(0);
        if !open || frontier.is_some() && !buried && cell[1] <= height + 1 {
            continue;
        }
        let own: &str = if buried { default.as_ref().unwrap_or(clip) } else { clip };
        let sides = junctions.map(|j| Some(j.unwrap_or(own)).filter(|c| has_model(c, ground)).map(str::to_string));
        out.push(ClipCell { cell, ground, clip: clip.clone(), sides });
    }
    out
}

impl Map {
    pub fn clip_cells(&self, cat: &BlockCatalog, base_y: i32) -> Vec<ClipCell> {
        clip_cells(self, cat, base_y)
    }
}

/// Stores the clip blocks the map asks for, as the game's files hold them. Returns how many came and went.
pub fn sync(map: &mut Map, cat: &BlockCatalog, base_y: i32) -> (usize, usize) {
    let mut want: BTreeMap<[u8; 3], Block> = clip_cells(map, cat, base_y).iter().map(|c| c.block()).map(|b| (b.pos, b)).collect();
    let before = map.blocks().len();
    map.challenge.blocks.retain(|b| {
        if b.is_free() || !cat.get(&b.name).is_some_and(|i| i.is_clip()) {
            return true;
        }
        let same = want.get(&b.pos).is_some_and(|w| w.name == b.name && w.is_ground() == b.is_ground());
        if same {
            want.remove(&b.pos);
        }
        same
    });
    let gone = before - map.blocks().len();
    let new = want.len();
    map.challenge.blocks.extend(want.into_values());
    (new, gone)
}
