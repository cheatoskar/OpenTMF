//! Editing model: a [`Challenge`] plus placement rules from the [`BlockCatalog`].
//!
//! Geometry (measured on real maps, see NOTIZEN.md): a block occupies one cell per unit of its
//! ground or air unit list (flag [`flags::GROUND`]); units are rotated by the block direction and
//! re-anchored so the smallest corner of the footprint is the stored block position. Clip sides
//! rotate with the block.

use std::collections::{BTreeMap, HashMap};

use crate::catalog::{BlockCatalog, BlockInfo, BlockKind, Grid, Side, UnitInfo, WaypointType};
use crate::challenge::{Block, Challenge, Dir, flags};
use crate::ids::{Ident, collection_name};
use crate::Result;
use tmf_scene::Ground;

/// How unit offsets and clip sides map into the world. Fixed to [`Convention::GAME`]; the other
/// variants exist to measure which one real maps follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Convention {
    /// Side order of the clip list: `true` = +Z, -X, -Z, +X; `false` = +Z, +X, -Z, -X.
    pub side_order_neg_x_first: bool,
    /// One direction step turns (x, z) into (-z, x) (`true`) or (z, -x) (`false`).
    pub turn_neg_z: bool,
}

impl Convention {
    pub const GAME: Convention = Convention { side_order_neg_x_first: true, turn_neg_z: true };

    pub fn all() -> [Convention; 4] {
        [
            Convention { side_order_neg_x_first: true, turn_neg_z: true },
            Convention { side_order_neg_x_first: true, turn_neg_z: false },
            Convention { side_order_neg_x_first: false, turn_neg_z: true },
            Convention { side_order_neg_x_first: false, turn_neg_z: false },
        ]
    }

    /// Unit step of clip side `i` in the block frame.
    pub fn side_vec(self, i: usize) -> (i32, i32) {
        let v = Side::from_index(i).step();
        if self.side_order_neg_x_first { v } else { (-v.0, v.1) }
    }

    pub fn turn(self, v: (i32, i32), dir: Dir) -> (i32, i32) {
        let mut v = v;
        for _ in 0..dir as u8 {
            v = if self.turn_neg_z { (-v.1, v.0) } else { (v.1, -v.0) };
        }
        v
    }
}

/// One occupied cell of a placed block.
#[derive(Clone, Debug)]
pub struct PlacedUnit<'a> {
    pub cell: [i32; 3],
    pub unit: &'a UnitInfo,
}

/// World cells and units of a block.
pub fn placed_units<'a>(info: &'a BlockInfo, b: &Block, conv: Convention) -> Vec<PlacedUnit<'a>> {
    let units = info.units(b.is_ground());
    let turned: Vec<(i32, i32)> = units.iter().map(|u| conv.turn((u.offset[0], u.offset[2]), b.dir)).collect();
    let min_x = turned.iter().map(|t| t.0).min().unwrap_or(0);
    let min_z = turned.iter().map(|t| t.1).min().unwrap_or(0);
    units
        .iter()
        .zip(&turned)
        .map(|(u, t)| PlacedUnit {
            cell: [b.pos[0] as i32 + t.0 - min_x, b.pos[1] as i32 + u.offset[1], b.pos[2] as i32 + t.1 - min_z],
            unit: u,
        })
        .collect()
}

/// World step of clip side `i` of a block turned by `dir`.
pub fn world_side(i: usize, dir: Dir, conv: Convention) -> (i32, i32) {
    conv.turn(conv.side_vec(i), dir)
}

/// Clip on the world side `step` of a placed unit, if any.
fn clip_towards<'a>(pu: &PlacedUnit<'a>, dir: Dir, step: (i32, i32), conv: Convention) -> Option<&'a str> {
    (0..4).find(|&i| world_side(i, dir, conv) == step).and_then(|i| pu.unit.clips[i].as_deref())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Issue {
    /// Name not in the catalog of the map's environment.
    UnknownBlock { index: usize, name: String },
    OutOfBounds { index: usize, cell: [i32; 3] },
    Overlap { a: usize, b: usize, cell: [i32; 3] },
    /// Ground block whose lowest cell is not on the terrain surface.
    GroundNotOnTerrain { index: usize, y: i32, terrain: i32 },
    /// Ground flag on a block without ground units.
    NoGroundVariant { index: usize },
    /// Clip side whose neighbour cell has no matching clip (open road end).
    OpenClip { index: usize, cell: [i32; 3], clip: String },
    NoStart,
    MultipleStarts(usize),
    NoFinish,
    /// Multilap map (start/finish block) without checkpoints.
    LapsWithoutCheckpoint,
}

impl Issue {
    /// Issues that keep the editor from placing a block (others are warnings or completeness).
    pub fn blocks_placement(&self) -> bool {
        matches!(
            self,
            Issue::UnknownBlock { .. } | Issue::OutOfBounds { .. } | Issue::Overlap { .. } | Issue::NoGroundVariant { .. }
        )
    }
}

/// Waypoints counted over the blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Waypoints {
    pub starts: usize,
    pub finishes: usize,
    pub start_finishes: usize,
    pub checkpoints: usize,
}

#[derive(Clone, Debug)]
pub struct Map {
    pub challenge: Challenge,
    pub grid: Grid,
}

/// Terrain surface height in cells: the ground level of the Stadium is y = 1 (y = 0 is the layer
/// of the terrain blocks); terrain blocks placed higher (dirt hills) lift it.
pub const BASE_GROUND_Y: i32 = 1;

/// What a track on open ground says without any game mode (`tmf_modes::objects::Course`).
pub const OPEN_GROUND_TEXT: &str = "opentmf-mode 1\nground open\n";

pub fn open_ground_text(ground: Ground) -> String {
    let line = format!("{} {}", OPEN_GROUND_TEXT.trim_end(), ground.name());
    format!("{}\n", line.trim_end())
}

/// Sizes the editor offers for open ground, in cells.
pub const OPEN_SIZES: [u32; 3] = [32, 64, 128];

impl Map {
    pub fn from_challenge(challenge: Challenge) -> Map {
        let mut grid = Grid::for_environment(&challenge.environment());
        // Coordinates in the file are bytes: nothing can stand beyond, whatever it says.
        grid.size = challenge.size.map(|v| v.clamp(1, 256));
        Map { challenge, grid }
    }

    /// New empty track. `author_login` becomes the map author (uid and login are stored as plain
    /// strings, like the game does).
    pub fn new(environment: &str, mood: &str, name: &str, author_login: &str) -> Map {
        let grid = Grid::for_environment(environment);
        let mut c = Challenge::empty(environment, mood, grid.size);
        let uid = new_uid(name, author_login);
        c.ident = Ident::named(&uid, environment, author_login);
        c.ident.plain = [true, false, author_login != "Nadeo"];
        c.name = name.to_string();
        Map { challenge: c, grid }
    }

    /// New track on open ground: `cells` x `cells`, and the track says that nothing stands around it.
    pub fn new_open(environment: &str, mood: &str, name: &str, author_login: &str, cells: u32, ground: Ground) -> Map {
        let mut m = Map::new(environment, mood, name, author_login);
        m.set_open_ground(cells, ground);
        m
    }

    /// Puts the track on open ground of this size. Block coordinates are bytes in the file.
    pub fn set_open_ground(&mut self, cells: u32, ground: Ground) {
        let cells = cells.clamp(1, 255);
        (self.grid.size[0], self.grid.size[2]) = (cells, cells);
        self.challenge.size = self.grid.size;
        self.challenge.set_mode_text(Some(&open_ground_text(ground))).expect("a valid text");
    }

    pub fn blocks(&self) -> &[Block] {
        &self.challenge.blocks
    }

    pub fn environment(&self) -> String {
        collection_name(&self.challenge.ident.collection)
    }

    /// Terrain height per column from the terrain blocks (`Flat`/`Frontier` kinds).
    pub fn terrain_heights(&self, cat: &BlockCatalog) -> HashMap<(i32, i32), i32> {
        let mut h = HashMap::new();
        for b in &self.challenge.blocks {
            if b.is_free() {
                continue;
            }
            let Some(info) = cat.get(&b.name) else { continue };
            if info.is_terrain() {
                let top = b.pos[1] as i32 + 1;
                let e = h.entry((b.pos[0] as i32, b.pos[2] as i32)).or_insert(BASE_GROUND_Y);
                *e = (*e).max(top);
            }
        }
        h
    }

    pub fn waypoints(&self, cat: &BlockCatalog) -> Waypoints {
        let mut w = Waypoints::default();
        for b in self.challenge.blocks.iter().filter(|b| !b.is_free()) {
            match cat.get(&b.name).map(|i| i.waypoint) {
                Some(WaypointType::Start) => w.starts += 1,
                Some(WaypointType::Finish) => w.finishes += 1,
                Some(WaypointType::StartFinish) => w.start_finishes += 1,
                Some(WaypointType::Checkpoint) => w.checkpoints += 1,
                _ => {}
            }
        }
        w
    }

    /// Completeness rule of the editor: exactly one start (a start/finish block counts as start for
    /// multilap maps) and at least one finish.
    pub fn completeness(&self, cat: &BlockCatalog) -> Vec<Issue> {
        let w = self.waypoints(cat);
        let mut out = Vec::new();
        let starts = w.starts + if w.starts == 0 { w.start_finishes.min(1) } else { 0 };
        match starts {
            0 => out.push(Issue::NoStart),
            1 => {}
            n => out.push(Issue::MultipleStarts(n)),
        }
        if w.starts > 1 || (w.starts == 1 && w.start_finishes > 0 && w.finishes == 0) {
            // A start plus a start/finish: the start/finish serves as finish.
        }
        if w.finishes == 0 && w.start_finishes == 0 {
            out.push(Issue::NoFinish);
        }
        if w.starts == 0 && w.start_finishes > 0 && w.checkpoints == 0 {
            out.push(Issue::LapsWithoutCheckpoint);
        }
        out
    }

    pub fn is_complete(&self, cat: &BlockCatalog) -> bool {
        self.completeness(cat).is_empty()
    }

    /// Placement problems of one block against the map (`skip` = its own index if already placed).
    pub fn check_block(&self, cat: &BlockCatalog, b: &Block, skip: Option<usize>) -> Vec<Issue> {
        let occ = self.occupancy(cat);
        let heights = self.terrain_heights(cat);
        self.check_block_in(cat, b, skip, &occ, &heights)
    }

    /// [`Self::check_block`] with the occupancy and the terrain heights at hand, for many blocks in a row.
    pub fn check_block_in(
        &self,
        cat: &BlockCatalog,
        b: &Block,
        skip: Option<usize>,
        occ: &HashMap<[i32; 3], Vec<usize>>,
        heights: &HashMap<(i32, i32), i32>,
    ) -> Vec<Issue> {
        let index = skip.unwrap_or(self.challenge.blocks.len());
        let Some(info) = cat.get(&b.name) else {
            return vec![Issue::UnknownBlock { index, name: b.name.clone() }];
        };
        let mut out = Vec::new();
        if b.is_ground() && !info.has_ground() {
            out.push(Issue::NoGroundVariant { index });
        }
        let units = placed_units(info, b, Convention::GAME);
        let size = self.grid.size.map(|v| v as i32);
        for pu in &units {
            if (0..3).any(|k| pu.cell[k] < 0 || pu.cell[k] >= size[k]) {
                out.push(Issue::OutOfBounds { index, cell: pu.cell });
            }
        }
        if !info.is_clip() && !info.is_terrain() {
            for pu in &units {
                if let Some(&other) = occ.get(&pu.cell).and_then(|v| v.iter().find(|&&o| Some(o) != skip)) {
                    out.push(Issue::Overlap { a: other, b: index, cell: pu.cell });
                }
            }
        }
        if b.is_ground() && !info.is_terrain() {
            let low = units.iter().map(|u| u.cell[1]).min().unwrap_or(b.pos[1] as i32);
            let terrain = units
                .iter()
                .map(|u| heights.get(&(u.cell[0], u.cell[2])).copied().unwrap_or(BASE_GROUND_Y))
                .min()
                .unwrap_or(BASE_GROUND_Y);
            if low != terrain {
                out.push(Issue::GroundNotOnTerrain { index, y: low, terrain });
            }
        }
        out
    }

    /// Cells taken by track blocks (not clips, not terrain) -> block indices, in the order of the file.
    pub fn occupancy(&self, cat: &BlockCatalog) -> HashMap<[i32; 3], Vec<usize>> {
        let mut occ: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
        for (i, b) in self.challenge.blocks.iter().enumerate() {
            if b.is_free() {
                continue;
            }
            let Some(info) = cat.get(&b.name) else { continue };
            if info.is_clip() || info.is_terrain() {
                continue;
            }
            for pu in placed_units(info, b, Convention::GAME) {
                let v = occ.entry(pu.cell).or_default();
                if !v.contains(&i) {
                    v.push(i);
                }
            }
        }
        occ
    }

    /// Adds a block if it passes the placement rules that the editor enforces.
    pub fn place(&mut self, cat: &BlockCatalog, b: Block) -> std::result::Result<usize, Vec<Issue>> {
        let issues: Vec<Issue> = self.check_block(cat, &b, None).into_iter().filter(Issue::blocks_placement).collect();
        if !issues.is_empty() {
            return Err(issues);
        }
        self.challenge.blocks.push(b);
        Ok(self.challenge.blocks.len() - 1)
    }

    /// Adds a block whatever stands there already.
    pub fn put(&mut self, b: Block) -> usize {
        self.challenge.blocks.push(b);
        self.challenge.blocks.len() - 1
    }

    pub fn remove(&mut self, index: usize) -> Block {
        self.challenge.blocks.remove(index)
    }

    /// All issues: per block placement, open clips, completeness.
    pub fn validate(&self, cat: &BlockCatalog) -> Vec<Issue> {
        let mut out = Vec::new();
        let occ = self.occupancy(cat);
        let heights = self.terrain_heights(cat);
        for (i, b) in self.challenge.blocks.iter().enumerate() {
            if b.is_free() {
                continue;
            }
            for issue in self.check_block_in(cat, b, Some(i), &occ, &heights) {
                // Report each overlapping pair once.
                if let Issue::Overlap { a, .. } = issue
                    && a > i
                {
                    continue;
                }
                out.push(issue);
            }
        }
        out.extend(self.open_clips(cat, Convention::GAME));
        out.extend(self.completeness(cat));
        out
    }

    /// Clip sides of track blocks whose neighbour cell offers no clip back.
    pub fn open_clips(&self, cat: &BlockCatalog, conv: Convention) -> Vec<Issue> {
        let stats = self.clip_stats(cat, conv);
        stats.open
    }

    pub fn clip_stats(&self, cat: &BlockCatalog, conv: Convention) -> ClipStats {
        // cell -> (block index, dir, unit)
        let mut cells: HashMap<[i32; 3], Vec<(usize, Dir, &UnitInfo)>> = HashMap::new();
        for (i, b) in self.challenge.blocks.iter().enumerate() {
            if b.is_free() {
                continue;
            }
            let Some(info) = cat.get(&b.name) else { continue };
            if info.is_clip() {
                continue;
            }
            for pu in placed_units(info, b, conv) {
                cells.entry(pu.cell).or_default().push((i, b.dir, pu.unit));
            }
        }
        let mut s = ClipStats::default();
        for (cell, list) in &cells {
            for &(i, dir, unit) in list {
                // Road blocks list clips on every side; their shape variant decides which are used.
                if cat.get(&self.challenge.blocks[i].name).is_some_and(|b| b.kind == BlockKind::Road) {
                    continue;
                }
                for (k, clip) in unit.clips.iter().enumerate() {
                    let Some(clip) = clip else { continue };
                    let step = world_side(k, dir, conv);
                    let n = [cell[0] + step.0, cell[1], cell[2] + step.1];
                    let back = (-step.0, -step.1);
                    let matched = cells.get(&n).is_some_and(|others| {
                        others.iter().any(|&(j, odir, ou)| {
                            j != i
                                && clip_towards(&PlacedUnit { cell: n, unit: ou }, odir, back, conv)
                                    .is_some_and(|c| clips_match(cat, clip, c))
                        })
                    });
                    if matched {
                        s.connected += 1;
                    } else if cells.contains_key(&n) {
                        s.blocked += 1;
                        s.open.push(Issue::OpenClip { index: i, cell: *cell, clip: clip.clone() });
                    } else {
                        s.open_air += 1;
                        s.open.push(Issue::OpenClip { index: i, cell: *cell, clip: clip.clone() });
                    }
                }
            }
        }
        s
    }

    /// Recomputes what the game derives from the blocks before saving: checkpoint list, header
    /// counts, lap flag, XML header.
    pub fn prepare_save(&mut self, cat: &BlockCatalog) {
        let c = &mut self.challenge;
        c.checkpoints = c
            .blocks
            .iter()
            .filter(|b| !b.is_free() && cat.get(&b.name).is_some_and(|i| i.waypoint == WaypointType::Checkpoint))
            .map(|b| b.pos.map(u32::from))
            .collect();
        let w = self.waypoints(cat);
        let c = &mut self.challenge;
        c.lap_race = w.start_finishes > 0 && w.starts == 0;
        c.info.is_lap_race = c.lap_race;
        if c.info.version >= 13 {
            c.info.checkpoints = c.checkpoints.len() as u32;
            c.info.laps = c.laps;
        }
        c.xml = header_xml(c);
    }

    /// World sides of a road block whose neighbour continues the road: a block of the same road
    /// or a block offering a matching clip back.
    pub fn road_connections(&self, cat: &BlockCatalog, index: usize, occ: &HashMap<[i32; 3], Vec<usize>>) -> u8 {
        let b = &self.challenge.blocks[index];
        let Some(info) = cat.get(&b.name) else { return 0 };
        let Some(pu) = placed_units(info, b, Convention::GAME).into_iter().next() else { return 0 };
        let mut mask = 0;
        for (k, side) in Side::ALL.iter().enumerate() {
            let step = side.step();
            let n = [pu.cell[0] + step.0, pu.cell[1], pu.cell[2] + step.1];
            let own_clip = (0..4)
                .find(|&i| world_side(i, b.dir, Convention::GAME) == step)
                .and_then(|i| pu.unit.clips[i].as_deref());
            let connected = occ.get(&n).is_some_and(|others| {
                others.iter().any(|&j| {
                    let o = &self.challenge.blocks[j];
                    if j == index {
                        return false;
                    }
                    if o.name == b.name {
                        return true;
                    }
                    let Some(oi) = cat.get(&o.name) else { return false };
                    placed_units(oi, o, Convention::GAME).iter().filter(|u| u.cell == n).any(|u| {
                        let back = clip_towards(u, o.dir, (-step.0, -step.1), Convention::GAME);
                        matches!((own_clip, back), (Some(a), Some(c)) if clips_match(cat, a, c))
                    })
                })
            });
            if connected {
                mask |= 1 << k;
            }
        }
        mask
    }

    /// Sets shape and direction of every road block from its neighbours, as the editor does after
    /// each placement.
    pub fn shape_roads(&mut self, cat: &BlockCatalog) {
        let occ = self.occupancy(cat);
        let updates: Vec<(usize, RoadShape, Dir)> = (0..self.challenge.blocks.len())
            .filter(|&i| {
                let b = &self.challenge.blocks[i];
                !b.is_free() && cat.get(&b.name).is_some_and(|info| info.kind == BlockKind::Road)
            })
            .map(|i| {
                let (shape, dir) = RoadShape::for_connections(self.road_connections(cat, i, &occ));
                (i, shape, dir)
            })
            .collect();
        for (i, shape, dir) in updates {
            let b = &mut self.challenge.blocks[i];
            b.flags = (b.flags & !ROAD_SHAPE_MASK) | shape as u32;
            b.dir = dir;
        }
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.challenge.write()
    }
}

/// Shape variant of road blocks ([`BlockKind::Road`]): the low 6 flag bits.
///
/// Measured on the campaign maps for `StadiumRoadMain`: neighbours on local sides 0 and 2 give 3,
/// sides 0 and 1 give 2, three sides give 4; 1 (one side) and 5 (all four) are inferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RoadShape {
    Base = 0,
    Deadend = 1,
    Corner = 2,
    Straight = 3,
    TShaped = 4,
    Cross = 5,
}

pub const ROAD_SHAPE_MASK: u32 = 0x3F;

impl RoadShape {
    pub const ALL: [RoadShape; 6] =
        [RoadShape::Base, RoadShape::Deadend, RoadShape::Corner, RoadShape::Straight, RoadShape::TShaped, RoadShape::Cross];

    /// Connected sides in the block frame (bit i = clip side i).
    pub fn local_mask(self) -> u8 {
        match self {
            RoadShape::Base => 0,
            RoadShape::Deadend => 0b0001,
            RoadShape::Corner => 0b0011,
            RoadShape::Straight => 0b0101,
            RoadShape::TShaped => 0b0111,
            RoadShape::Cross => 0b1111,
        }
    }

    /// Connected world sides (bit k = [`Side::from_index`]`(k)`) when turned by `dir`.
    pub fn world_mask(self, dir: Dir) -> u8 {
        let local = self.local_mask();
        (0..4)
            .filter(|i| local & (1 << i) != 0)
            .map(|i| {
                let v = world_side(i, dir, Convention::GAME);
                1u8 << Side::ALL.iter().position(|s| s.step() == v).unwrap_or(0)
            })
            .fold(0, |a, b| a | b)
    }

    /// Shape and direction connecting exactly the given world sides.
    pub fn for_connections(world: u8) -> (RoadShape, Dir) {
        for shape in RoadShape::ALL {
            for dir in [Dir::North, Dir::East, Dir::South, Dir::West] {
                if shape.world_mask(dir) == world {
                    return (shape, dir);
                }
            }
        }
        (RoadShape::Base, Dir::North)
    }
}

/// Clip compatibility: same clip block, or an asymmetric pair (`...ClipLeft` / `...ClipRight`).
pub fn clips_match(cat: &BlockCatalog, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let asym = |x: &str| cat.get(x).and_then(|i| i.asym_clip.clone());
    asym(a).as_deref() == Some(b) || asym(b).as_deref() == Some(a)
}

#[derive(Clone, Debug, Default)]
pub struct ClipStats {
    /// Clip sides with a matching clip on the neighbour.
    pub connected: usize,
    /// Clip sides facing an occupied cell without a matching clip.
    pub blocked: usize,
    /// Clip sides facing an empty cell.
    pub open_air: usize,
    pub open: Vec<Issue>,
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Header XML in the layout of TmForever 2.11.26.
pub fn header_xml(c: &Challenge) -> String {
    let p = &c.parameters;
    let mode = match c.info.play_mode {
        1 => "Platform",
        2 => "Puzzle",
        3 => "Crazy",
        4 => "Shortcut",
        5 => "Stunts",
        _ => "Race",
    };
    let nblaps = if c.lap_race { c.laps } else { 0 };
    let mut deps = String::new();
    let mut seen = Vec::new();
    for s in c.blocks.iter().filter_map(|b| b.skin.as_ref()) {
        for f in [&s.pack_desc, &s.parent_pack_desc].into_iter().flatten() {
            if !f.path.is_empty() && !seen.contains(&f.path) {
                seen.push(f.path.clone());
                deps.push_str(&format!(r#"<dep file="{}"/>"#, xml_escape(&f.path)));
            }
        }
    }
    // Sites and tools that only read the header see here that this is no track for the original game.
    let ground = if c.open_ground() { format!(r#" ground="open" size="{}x{}""#, c.size[0], c.size[2]) } else { String::new() };
    let own = if matches!(c.pieces(), Ok(None)) { "" } else { r#" blocks="own""# };
    let open = if ground.is_empty() && own.is_empty() { String::new() } else { format!("<opentmf{ground}{own}/>") };
    format!(
        r#"<header type="challenge" version="TMc.6" exever="2.11.26"><ident uid="{}" name="{}" author="{}"/><desc envir="{}" mood="{}" type="{mode}" nblaps="{nblaps}" price="{}" /><times bronze="{}" silver="{}" gold="{}" authortime="{}" authorscore="{}"/>{open}<deps>{deps}</deps></header>"#,
        xml_escape(c.uid()),
        xml_escape(&c.name),
        xml_escape(c.ident.author.as_str()),
        xml_escape(&c.environment()),
        xml_escape(c.mood()),
        c.info.cost,
        p.bronze,
        p.silver,
        p.gold,
        p.author_time,
        p.author_score,
    )
}

/// 27-character map uid (base64-like alphabet, as the game's).
pub fn new_uid(name: &str, author: &str) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-";
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes().chain(author.bytes()).chain(nanos.to_le_bytes()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    (0..27)
        .map(|_| {
            h ^= h << 13;
            h ^= h >> 7;
            h ^= h << 17;
            ALPHABET[(h % 64) as usize] as char
        })
        .collect()
}

/// Block names used in a map with counts (for statistics and UI).
pub fn block_histogram(c: &Challenge) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for b in c.blocks.iter().filter(|b| !b.is_free()) {
        *m.entry(b.name.clone()).or_insert(0) += 1;
    }
    m
}

/// Ground flag the game stores for a block at this height.
pub fn ground_flag(on_ground: bool) -> u32 {
    if on_ground { flags::GROUND } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stated_size_has_a_limit() {
        let mut c = Map::new("Stadium", "Day", "Huge", "ann").challenge;
        c.size = [u32::MAX, 0, 100_000];
        let m = Map::from_challenge(c);
        assert_eq!((m.grid.size, m.challenge.size), ([256, 1, 256], [u32::MAX, 0, 100_000]));
        assert_eq!(Map::from_challenge(Map::new_open("Stadium", "Day", "Field", "ann", 128, Ground::Grass).challenge).grid.size, [128, 32, 128]);
    }
}
