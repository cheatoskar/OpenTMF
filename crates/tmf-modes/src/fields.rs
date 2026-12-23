//! The fields of fire and water, laid over the blocks a track already has.
//!
//! Surface materials alone do not carry the mode: in a sample of 631 Stadium tracks dirt is on 23 %, water on 28 % and
//! both on 9 %, and where they are they usually fill the whole road, so one of the two cars could never pass. What
//! nearly every track has are straight, flat road blocks. Each field takes one or two of them and splits the road
//! lengthwise: one half is fire, the other water. Both cars always have a way through, on any track.
//!
//! Coverage in that sample: 87 % of the tracks have at least one field, 61 % three or more (campaign: 93 % and 73 %).

use std::collections::{BTreeMap, BTreeSet};

use crate::firewater::Element;
use crate::math::V3;
use crate::rng;

/// Stadium cell in metres.
pub const CELL: V3 = [32.0, 8.0, 32.0];

/// Shape variant of a road block that is a straight along its local z. Measured, not documented: of 3340 blocks
/// with this variant nearly all have road neighbours at both local z sides and 8 % at an x side.
const STRAIGHT: u32 = 3;
/// Low bits of the block flags that hold the shape; the bits above choose the hill under a ground block.
const SHAPE_MASK: u32 = 0x3F;

const ROADS: [&str; 2] = ["StadiumRoadMain", "StadiumRoadDirt"];
/// Straight in every variant.
const STRAIGHT_BLOCKS: [&str; 1] = ["StadiumRoadMainTurbo"];
/// Open floors: they count where the track is one block wide.
const FLOORS: [&str; 2] = ["StadiumCircuitBase", "StadiumPlatformRoad"];
const FLOOR_NEIGHBOURS: [&str; 3] = ["StadiumCircuit", "StadiumPlatform", "StadiumRoad"];

/// A long straight alternates: this many blocks with a field, then as many free ones to change sides.
const FIELD_BLOCKS: usize = 2;

/// A placed block of the challenge file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackBlock {
    pub name: String,
    pub cell: [u8; 3],
    pub dir: u8,
    pub flags: u32,
}

/// One block of a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub field: usize,
    pub cell: [u8; 3],
    /// The road runs along world x, else along z.
    pub along_x: bool,
    /// Element of the half with the smaller coordinate across the road.
    pub low: Element,
}

impl Tile {
    /// World position of the point `along` (0..32) and `across` (-16..16, 0 = centre line) at the floor of the cell.
    pub fn point(&self, along: f32, across: f32) -> V3 {
        let base: V3 = std::array::from_fn(|i| f32::from(self.cell[i]) * CELL[i]);
        let (x, z) = if self.along_x { (along, 16.0 + across) } else { (16.0 + across, along) };
        [base[0] + x, base[1], base[2] + z]
    }

    /// Element at `across`.
    pub fn element(&self, across: f32) -> Element {
        if across < 0.0 { self.low } else { self.low.other() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fields {
    tiles: BTreeMap<[u8; 3], Tile>,
    count: usize,
}

impl Fields {
    /// `environment` as in the challenge file; other environments than Stadium have no fields yet.
    pub fn from_blocks(environment: &str, blocks: &[TrackBlock]) -> Fields {
        if environment != "Stadium" {
            return Fields::default();
        }
        let floors: BTreeSet<[u8; 3]> =
            blocks.iter().filter(|b| FLOOR_NEIGHBOURS.iter().any(|n| b.name.starts_with(n))).map(|b| b.cell).collect();
        let mut straights = BTreeSet::new();
        for b in blocks {
            let name = b.name.as_str();
            let road = ROADS.contains(&name) && b.flags & SHAPE_MASK == STRAIGHT || STRAIGHT_BLOCKS.contains(&name);
            if road {
                straights.insert((b.cell, b.dir & 1 == 1));
            } else if FLOORS.contains(&name)
                && let Some(along_x) = corridor(&floors, b.cell)
            {
                straights.insert((b.cell, along_x));
            }
        }
        let mut out = Fields::default();
        for &(cell, along_x) in &straights {
            if step(cell, along_x, -1).is_some_and(|c| straights.contains(&(c, along_x))) {
                continue;
            }
            let mut next = Some(cell);
            let mut low = Element::Fire;
            let mut n = 0;
            while let Some(c) = next.filter(|c| straights.contains(&(*c, along_x))) {
                if n % (2 * FIELD_BLOCKS) == 0 {
                    // The first side is drawn from the place, so a track always gets the same fields.
                    low = if n > 0 { low.other() } else { first_side(c) };
                    out.count += 1;
                }
                if n % (2 * FIELD_BLOCKS) < FIELD_BLOCKS {
                    // Two straights that cross in one cell: the first keeps it.
                    out.tiles.entry(c).or_insert(Tile { field: out.count - 1, cell: c, along_x, low });
                }
                n += 1;
                next = step(c, along_x, 1);
            }
        }
        out
    }

    /// Number of fields.
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    pub fn tiles(&self) -> impl Iterator<Item = &Tile> {
        self.tiles.values()
    }

    /// Keeps the tiles `keep` accepts (those the picture could draw: an invisible field must not count).
    pub fn retain(&mut self, mut keep: impl FnMut(&Tile) -> bool) {
        self.tiles.retain(|_, t| keep(t));
    }

    /// Tile under a position and the distance across the road from its centre line.
    pub fn at(&self, p: V3) -> Option<(&Tile, f32)> {
        let mut cell = [0u8; 3];
        for i in 0..3 {
            let c = (p[i] / CELL[i]).floor();
            if !(0.0..256.0).contains(&c) {
                return None;
            }
            cell[i] = c as u8;
        }
        let t = self.tiles.get(&cell)?;
        let axis = if t.along_x { 2 } else { 0 };
        Some((t, p[axis] - f32::from(cell[axis]) * CELL[axis] - 0.5 * CELL[axis]))
    }
}

fn step(c: [u8; 3], along_x: bool, by: i8) -> Option<[u8; 3]> {
    let axis = if along_x { 0 } else { 2 };
    let mut out = c;
    out[axis] = c[axis].checked_add_signed(by)?;
    Some(out)
}

/// Direction of a floor that is one block wide: neighbours at both ends and none beside it.
fn corridor(floors: &BTreeSet<[u8; 3]>, cell: [u8; 3]) -> Option<bool> {
    let ends = |along_x| [-1, 1].map(|by| step(cell, along_x, by).is_some_and(|c| floors.contains(&c)));
    match (ends(true), ends(false)) {
        ([true, true], [false, false]) => Some(true),
        ([false, false], [true, true]) => Some(false),
        _ => None,
    }
}

fn first_side(c: [u8; 3]) -> Element {
    let place = u64::from(c[0]) << 16 | u64::from(c[1]) << 8 | u64::from(c[2]);
    if rng::mix(place, 0) & 1 == 0 { Element::Fire } else { Element::Water }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str, cell: [u8; 3], dir: u8, flags: u32) -> TrackBlock {
        TrackBlock { name: name.into(), cell, dir, flags }
    }

    #[test]
    fn a_long_straight_alternates_fields_and_free_blocks() {
        let blocks: Vec<_> = (0..7).map(|i| block("StadiumRoadMain", [5, 1, 4 + i], if i % 2 == 0 { 0 } else { 2 }, 0x1000 | 3 | 64 * u32::from(i % 4))).collect();
        let f = Fields::from_blocks("Stadium", &blocks);
        assert_eq!(f.len(), 2);
        let cells: Vec<u8> = f.tiles().map(|t| t.cell[2]).collect();
        assert_eq!(cells, [4, 5, 8, 9]);
        let sides: Vec<_> = f.tiles().map(|t| (t.field, t.low)).collect();
        assert_eq!(sides[0], sides[1]);
        assert_eq!(sides[2].1, sides[0].1.other(), "the sides change");
        assert_eq!(Fields::from_blocks("Stadium", &blocks), f, "the same track, the same fields");
        assert!(Fields::from_blocks("Bay", &blocks).is_empty());
    }

    #[test]
    fn curves_and_crossings_stay_free() {
        let f = Fields::from_blocks("Stadium", &[block("StadiumRoadMain", [5, 1, 4], 0, 2), block("StadiumRoadMain", [6, 1, 4], 0, 5), block("StadiumRoadMainCheckpoint", [7, 1, 4], 0, 0)]);
        assert!(f.is_empty());
        assert_eq!(f.len(), 0);
    }

    #[test]
    fn floors_count_only_one_block_wide() {
        let row: Vec<_> = (0..4).map(|i| block("StadiumCircuitBase", [3 + i, 2, 9], 0, 0)).collect();
        let f = Fields::from_blocks("Stadium", &row);
        assert_eq!(f.tiles().map(|t| (t.cell[0], t.along_x)).collect::<Vec<_>>(), [(4, true), (5, true)], "the two inner blocks");
        let mut wide = row.clone();
        wide.extend((0..4).map(|i| block("StadiumCircuitBase", [3 + i, 2, 10], 0, 0)));
        assert!(Fields::from_blocks("Stadium", &wide).is_empty());
    }

    #[test]
    fn positions_find_their_half() {
        let f = Fields::from_blocks("Stadium", &[block("StadiumRoadMain", [5, 1, 4], 1, 3)]);
        let t = *f.tiles().next().unwrap();
        assert!(t.along_x);
        for across in [-10.0, 6.0] {
            let mut p = t.point(12.0, across);
            p[1] += 1.7;
            let (hit, a) = f.at(p).unwrap();
            assert_eq!((hit.cell, a), ([5, 1, 4], across));
        }
        assert_ne!(t.element(-1.0), t.element(1.0));
        let above = [t.point(12.0, 0.0)[0], 17.0, t.point(12.0, 0.0)[2]];
        assert_eq!(f.at(above), None, "the block above");
        assert_eq!(f.at([-5.0, 9.0, 130.0]), None);
    }
}
