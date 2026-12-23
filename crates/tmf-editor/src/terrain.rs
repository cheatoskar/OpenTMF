//! Terrain painted over the plain ground: which flat and border blocks a set of cells takes.
//!
//! The rule is read from the game's own tracks (`tests/clips.rs`, `borders_follow_from_the_neighbours`): a cell of a
//! terrain keeps the flat block only if all eight cells around it belong to the same terrain, else it takes the
//! border block (`CGameCtnBlockInfoFrontier`) of the variant and direction its neighbours ask for. The map's edge
//! counts as outside. A border block belongs to the terrain it encloses, so one painted cell is one border block.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::catalog::{BlockCatalog, BlockKind, Zone};
use crate::challenge::{Block, Dir, flags};
use crate::map::Map;

/// Around a cell, one direction step apart every second: +Z, -X, -Z, +X are the even ones.
pub const AROUND: [(i32, i32); 8] = [(0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1), (1, 0), (1, 1)];

/// The variant that border neighbours (bit per [`AROUND`] entry, block frame) ask for, if direction North fits them;
/// `None` for a cell enclosed by its own terrain too.
pub fn variant_of(outside: u8) -> Option<u32> {
    let o = |i: u32| outside >> (i % 8) & 1 != 0;
    // A corner shows only between two sides that belong to the terrain.
    let corner = |i: u32| o(i) && !o(i + 7) && !o(i + 1);
    let sides = [o(0), o(2), o(4), o(6)];
    let corners = [corner(1), corner(3), corner(5), corner(7)];
    Some(match (sides, corners) {
        ([false, false, false, false], c) => match c {
            [false, false, false, true] => 0,
            [true, false, false, true] => 1,
            [false, true, false, true] => 2,
            [true, true, false, true] => 3,
            [true, true, true, true] => 4,
            _ => return None,
        },
        ([true, false, false, false], [_, a, b, _]) => 5 + u32::from(a) + 2 * u32::from(b),
        ([true, true, false, false], [_, _, b, _]) => 9 + u32::from(b),
        ([true, false, true, false], _) => 11,
        ([true, true, true, false], _) => 12,
        ([true, true, true, true], _) => 13,
        _ => return None,
    })
}

/// `outside` (world frame) as a block turned by `dir` sees it.
pub fn seen_from(outside: u8, dir: Dir) -> u8 {
    outside.rotate_right(2 * dir as u32)
}

/// Variant and direction of the border block; `None` if the cell is enclosed.
pub fn border(outside: u8) -> Option<(u32, Dir)> {
    (0..4).map(Dir::from_u8).find_map(|d| Some((variant_of(seen_from(outside, d))?, d)))
}

/// One terrain a cell lies in: index into the catalog's zones (a frontier) and the height of its blocks.
pub type Level = (usize, i32);

pub struct Terrain<'a> {
    cat: &'a BlockCatalog,
    /// The zone without blocks, i.e. the plain ground.
    root: &'a str,
    /// Height of the plain ground's (missing) blocks.
    base_y: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    OutsideMap,
    /// The terrain does not border the plain ground directly.
    NotOnGround,
    /// Hills in the way: raising and lowering is not built.
    Raised([i32; 2]),
    /// A block stands where the border would be.
    Occupied([i32; 2]),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::OutsideMap => write!(f, "outside the map"),
            Refusal::NotOnGround => write!(f, "this terrain cannot lie on the plain ground"),
            Refusal::Raised([x, z]) => write!(f, "raised terrain at {x}, {z}"),
            Refusal::Occupied([x, z]) => write!(f, "a block stands on the edge of this terrain at {x}, {z}"),
        }
    }
}

impl<'a> Terrain<'a> {
    pub fn new(cat: &'a BlockCatalog, base_y: i32) -> Option<Self> {
        let child = |n: &str| cat.zones.iter().any(|z| z.between.as_ref().is_some_and(|(p, c)| p != c && c == n));
        let parent = |n: &str| cat.zones.iter().any(|z| z.between.as_ref().is_some_and(|(p, _)| p == n));
        let root = cat.zones.iter().find(|z| z.between.is_none() && parent(&z.name) && !child(&z.name))?;
        Some(Terrain { cat, root: &root.name, base_y })
    }

    pub fn root_block(&self) -> &str {
        self.cat.zones.iter().find(|z| z.name == self.root && z.between.is_none()).map_or("", |z| &z.block)
    }

    fn above(&self, zone: &str, y: i32) -> Vec<Vec<Level>> {
        if zone == self.root && y == self.base_y {
            return vec![Vec::new()];
        }
        if y < 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (i, z) in self.cat.zones.iter().enumerate() {
            let Some((p, c)) = &z.between else { continue };
            // A frontier within one zone at no height would never end.
            if c != zone || p == c && z.height <= 0 {
                continue;
            }
            out.extend(self.above(p, y - z.height).into_iter().map(|mut l| {
                l.push((i, y));
                l
            }));
        }
        out
    }

    /// The terrains a terrain block can lie in, from the ground up. Alpine reaches some heights in several ways (three
    /// steps of snow and a hill, or four hills); empty if the zones do not lead down to the ground.
    pub fn levels(&self, b: &Block) -> Vec<Vec<Level>> {
        let y = i32::from(b.pos[1]);
        let mut out = Vec::new();
        for (i, z) in self.cat.zones.iter().enumerate().filter(|(_, z)| z.block == b.name) {
            match &z.between {
                Some((p, _)) => out.extend(self.above(p, y - z.height).into_iter().map(|mut l| {
                    l.push((i, y));
                    l
                })),
                None => out.extend(self.above(&z.name, y)),
            }
        }
        out
    }

    /// Terrains per column, those of every way down.
    pub fn columns(&self, map: &Map) -> HashMap<[i32; 2], Vec<Level>> {
        let mut out: HashMap<[i32; 2], Vec<Level>> = HashMap::new();
        for b in map.blocks().iter().filter(|b| self.is_terrain(b)) {
            let mut l: Vec<Level> = Vec::new();
            for v in self.levels(b).into_iter().flatten() {
                if !l.contains(&v) {
                    l.push(v);
                }
            }
            let e = out.entry(column(b)).or_default();
            if l.len() > e.len() {
                *e = l;
            }
        }
        out
    }

    fn is_terrain(&self, b: &Block) -> bool {
        !b.is_free() && self.cat.get(&b.name).is_some_and(|i| i.is_terrain())
    }

    /// Which cells around `at` lie outside the terrain `level`, world frame.
    pub fn outside(&self, cols: &HashMap<[i32; 2], Vec<Level>>, at: [i32; 2], level: Level) -> u8 {
        AROUND.iter().enumerate().fold(0, |m, (i, d)| {
            let inside = cols.get(&[at[0] + d.0, at[1] + d.1]).is_some_and(|l| l.contains(&level));
            m | u8::from(!inside) << i
        })
    }

    fn flat_of(&self, level: Level) -> Option<&'a Zone> {
        let (_, child) = self.cat.zones[level.0].between.as_ref()?;
        self.cat.zones.iter().find(|z| z.between.is_none() && z.name == *child)
    }

    /// The terrain that painting the flat block `name` makes; `Ok(None)` is the plain ground.
    pub fn level_of_flat(&self, name: &str) -> Result<Option<Level>, Refusal> {
        let zone = self.cat.zones.iter().find(|z| z.between.is_none() && z.block == name).ok_or(Refusal::NotOnGround)?;
        if zone.name == self.root {
            return Ok(None);
        }
        let f = |z: &Zone| z.between.as_ref().is_some_and(|(p, c)| p == self.root && *c == zone.name);
        let i = self.cat.zones.iter().position(f).ok_or(Refusal::NotOnGround)?;
        Ok(Some((i, self.base_y + self.cat.zones[i].height)))
    }

    /// Paints `cells` with the flat block `name` and renews the borders around them. Returns the number of columns that
    /// changed; a refusal leaves the map as it was.
    pub fn paint(&self, map: &mut Map, cells: &[[i32; 2]], name: &str) -> Result<usize, Refusal> {
        let size = [map.grid.size[0] as i32, map.grid.size[2] as i32];
        let in_map = |c: &[i32; 2]| (0..2).all(|k| (0..size[k]).contains(&c[k]));
        if !cells.iter().all(in_map) {
            return Err(Refusal::OutsideMap);
        }
        let want = self.level_of_flat(name)?;
        let mut cols = self.columns(map);
        let around = |c: &[i32; 2]| AROUND.map(|d| [c[0] + d.0, c[1] + d.1]);
        let mut touched = BTreeSet::new();
        for c in cells {
            let now = cols.get(c).map_or(&[][..], Vec::as_slice);
            if now.first().copied() == want {
                continue;
            }
            if let Some(r) = std::iter::once(*c).chain(around(c)).find(|c| cols.get(c).is_some_and(|l| l.len() > 1)) {
                return Err(Refusal::Raised(r));
            }
            match want {
                Some(l) => cols.insert(*c, vec![l]),
                None => cols.remove(c),
            };
            touched.insert(*c);
            touched.extend(around(c).into_iter().filter(in_map));
        }
        let mut stored: HashMap<[i32; 2], Vec<usize>> = HashMap::new();
        for (i, b) in map.blocks().iter().enumerate().filter(|(_, b)| self.is_terrain(b)) {
            stored.entry(column(b)).or_default().push(i);
        }
        let mut new: BTreeMap<[i32; 2], Option<Block>> = BTreeMap::new();
        for c in touched {
            let block = match cols.get(&c).map(Vec::as_slice) {
                Some(&[level]) => self.block(c, level, self.outside(&cols, c, level)),
                // Hills keep their blocks: only cells beside them change, and those lie in the terrain below.
                Some([_, _, ..]) => continue,
                _ => None,
            };
            let old = stored.get(&c).map_or(&[][..], Vec::as_slice);
            let same = match (&block, old) {
                (None, []) => true,
                (Some(b), &[i]) => {
                    let o = &map.blocks()[i];
                    let outside = cols[&c].first().map_or(0, |&l| self.outside(&cols, c, l));
                    o.name == b.name && o.pos == b.pos && self.fits(o, outside)
                }
                _ => false,
            };
            if !same {
                new.insert(c, block);
            }
        }
        // As the game refuses a ground block on a border (analysis of the original executable), no border goes under one.
        let carried: BTreeSet<[i32; 2]> = map
            .occupancy(self.cat)
            .into_iter()
            .filter(|(c, v)| {
                let on = new.get(&[c[0], c[2]]).and_then(Option::as_ref);
                on.is_some_and(|b| i32::from(b.pos[1]) + 1 == c[1]) && v.iter().any(|&i| map.blocks()[i].is_ground())
            })
            .map(|(c, _)| [c[0], c[2]])
            .collect();
        let border = |b: &Block| self.cat.get(&b.name).is_some_and(|i| i.kind == BlockKind::Frontier);
        if let Some(c) = carried.into_iter().find(|c| new[c].as_ref().is_some_and(border)) {
            return Err(Refusal::Occupied(c));
        }
        let mut gone: Vec<usize> = new.keys().filter_map(|c| stored.get(c)).flatten().copied().collect();
        gone.sort_unstable();
        for i in gone.into_iter().rev() {
            map.remove(i);
        }
        let n = new.len();
        map.challenge.blocks.extend(new.into_values().flatten());
        Ok(n)
    }

    fn block(&self, at: [i32; 2], level: Level, outside: u8) -> Option<Block> {
        let pos = [at[0] as u8, level.1 as u8, at[1] as u8];
        let (name, variant, dir) = match border(outside) {
            Some((v, d)) => (&self.cat.zones[level.0].block, v, d),
            None => (&self.flat_of(level)?.block, 0, Dir::North),
        };
        // The game's tracks use the interchangeable models of a variant equally often; ours follow from the cell.
        let models = self.cat.get(name).and_then(|i| i.ground_models.get(variant as usize)).map_or(1, |&n| n.clamp(1, 64)) as u32;
        let pick = (at[0] as u32).wrapping_mul(0x9E37_79B1) ^ (at[1] as u32).wrapping_mul(0x85EB_CA77);
        let model = (pick ^ pick >> 15).wrapping_mul(0x2C1B_3C6D) >> 16;
        Some(Block::new(name, pos, dir, variant | (model % models) << 6 | flags::GROUND))
    }

    /// Whether a terrain block's variant and direction suit what lies around it. Several directions can.
    pub fn fits(&self, b: &Block, outside: u8) -> bool {
        match self.cat.get(&b.name).map(|i| i.kind) {
            Some(BlockKind::Frontier) => variant_of(seen_from(outside, b.dir)) == Some(b.flags & 0x3f),
            _ => border(outside).is_none(),
        }
    }
}

fn column(b: &Block) -> [i32; 2] {
    [i32::from(b.pos[0]), i32::from(b.pos[2])]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{BlockInfo, UnitInfo, WaypointType};

    fn catalog() -> BlockCatalog {
        let unit = UnitInfo { offset: [0; 3], clips: Default::default(), head: [0; 3], accept_pylons: 0, surface: None, terrain_modifier: None };
        let info = |name: &str, kind| BlockInfo {
            name: name.into(),
            collection: "Stadium".into(),
            author: "Nadeo".into(),
            folder: String::new(),
            catalog_position: 0,
            collector_words: [0; 6],
            kind,
            ground: vec![unit.clone()],
            air: Vec::new(),
            ground_variants: 1,
            air_variants: 0,
            ground_models: vec![1, 1, 1, 1, 1, 6],
            waypoint: WaypointType::None,
            spawn_ground: None,
            spawn_air: None,
            asym_clip: None,
            pack_path: String::new(),
        };
        let zone = |name: &str, height, block: &str, between: Option<(&str, &str)>| Zone {
            name: name.into(),
            height,
            block: block.into(),
            clip: None,
            between: between.map(|(a, b)| (a.into(), b.into())),
        };
        use BlockKind::*;
        let blocks = [("Grass", Flat), ("Dirt", Flat), ("Water", Flat), ("DirtBorder", Frontier), ("DirtHill", Frontier), ("Pool", Frontier), ("Road", Classic)];
        BlockCatalog {
            blocks: blocks.into_iter().map(|(n, k)| (n.to_string(), info(n, k))).collect(),
            zones: vec![
                zone("DirtHill", 2, "DirtHill", Some(("Dirt", "Dirt"))),
                zone("Dirt", 0, "Dirt", None),
                zone("Grass", 0, "Grass", None),
                zone("DirtBorder", 0, "DirtBorder", Some(("Grass", "Dirt"))),
                zone("Water", 0, "Water", None),
                zone("Pool", 0, "Pool", Some(("Grass", "Water"))),
            ],
            failed: Vec::new(),
        }
    }

    fn at(m: &Map, x: u8, z: u8) -> Option<(String, u32, Dir)> {
        m.blocks().iter().find(|b| b.pos == [x, 0, z]).map(|b| (b.name.clone(), b.flags & 0x3f, b.dir))
    }

    #[test]
    fn every_neighbourhood_has_a_block() {
        for m in 0..=255u8 {
            let any = (0..4).any(|d| variant_of(seen_from(m, Dir::from_u8(d))).is_some());
            assert_eq!(any, m != 0, "{m:08b}");
        }
    }

    #[test]
    fn a_painted_cell_takes_its_border_and_gives_it_back() {
        let cat = catalog();
        let t = Terrain::new(&cat, 0).unwrap();
        assert_eq!(t.root_block(), "Grass");
        let mut m = Map::new("Stadium", "Day", "t", "a");
        t.paint(&mut m, &[[5, 5]], "Water").unwrap();
        assert_eq!(at(&m, 5, 5), Some(("Pool".into(), 13, Dir::North)));
        t.paint(&mut m, &[[5, 6]], "Water").unwrap();
        // Joined at +Z: the closed end faces the other three ways.
        assert_eq!(at(&m, 5, 5).unwrap().1, 12);
        assert_eq!(m.blocks().len(), 2);
        t.paint(&mut m, &[[5, 5], [5, 6]], "Grass").unwrap();
        assert!(m.blocks().is_empty());
    }

    #[test]
    fn a_field_has_corners_edges_and_a_flat_middle() {
        let cat = catalog();
        let t = Terrain::new(&cat, 0).unwrap();
        let mut m = Map::new("Stadium", "Day", "t", "a");
        let field: Vec<[i32; 2]> = (4..7).flat_map(|x| (4..7).map(move |z| [x, z])).collect();
        assert_eq!(t.paint(&mut m, &field, "Dirt"), Ok(9));
        assert_eq!(at(&m, 5, 5), Some(("Dirt".into(), 0, Dir::North)));
        assert_eq!(at(&m, 5, 6), Some(("DirtBorder".into(), 5, Dir::North)));
        for (x, z) in [(4, 4), (4, 6), (6, 4), (6, 6)] {
            assert_eq!(at(&m, x, z).unwrap().1, 9);
        }
        assert_eq!(t.paint(&mut m, &field, "Dirt"), Ok(0), "nothing to renew");
        // Another terrain beside it is outside, too.
        t.paint(&mut m, &[[5, 7]], "Water").unwrap();
        assert_eq!(at(&m, 5, 6).unwrap().1, 5);
        t.paint(&mut m, &[[4, 4]], "Grass").unwrap();
        assert_eq!(at(&m, 5, 5).unwrap(), ("DirtBorder".into(), 0, border(1 << 3).unwrap().1));
    }

    #[test]
    fn hills_and_blocks_on_the_edge_refuse() {
        let cat = catalog();
        let t = Terrain::new(&cat, 0).unwrap();
        let mut m = Map::new("Stadium", "Day", "t", "a");
        assert_eq!(t.paint(&mut m, &[[32, 0]], "Dirt"), Err(Refusal::OutsideMap));
        m.challenge.blocks.push(Block::new("DirtHill", [9, 2, 9], Dir::North, 13 | flags::GROUND));
        assert_eq!(t.levels(&m.blocks()[0]), vec![vec![(3, 0), (0, 2)]]);
        assert_eq!(t.paint(&mut m, &[[9, 10]], "Water"), Err(Refusal::Raised([9, 9])));
        m.challenge.blocks.push(Block::new("Road", [3, 1, 3], Dir::North, flags::GROUND));
        let before = m.blocks().to_vec();
        assert_eq!(t.paint(&mut m, &[[3, 3]], "Dirt"), Err(Refusal::Occupied([3, 3])));
        assert_eq!(m.blocks(), before);
    }
}
