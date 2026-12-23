//! Block catalog: every `CGameCtnBlockInfo*` of the packs, read with the generic archive reader of
//! `tmf-gbx`.
//!
//! What a block info holds (measured on the installed packs, see NOTIZEN.md):
//! - `0x0301A009` page name = editor toolbar folder (`RoadMain/Race/`), `0x0301A00B` name/collection,
//!   `0x0301A007` word 2 = position inside the folder.
//! - `0x0304E005` ground and air `CGameCtnBlockUnitInfo` lists (one unit per occupied cell) and the
//!   mobil variants; `0x0304E00C` spawn locations (ground, air: 3x3 rotation + position each);
//!   `0x0304E00E` word 0 = waypoint type.
//! - Unit `0x03036000`: `Pylons` slot mask, `AcceptPylons` as a bool, one more word, offset x/y/z in
//!   cells, then 4 clip references, one per side of the cell (see [`Side`]). `0x03036004` stores
//!   `AcceptPylons` as a full slot mask.

use std::collections::{BTreeMap, HashMap};

use tmf_gbx::archive::{Archive, NodeDump, NodeRef, Value, read_archive};
use tmf_pak::{FileRef, PackSet};

use crate::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WaypointType {
    Start,
    Finish,
    Checkpoint,
    None,
    StartFinish,
    Other(u32),
}

impl WaypointType {
    fn from_u32(v: u32) -> Self {
        match v {
            0 => WaypointType::Start,
            1 => WaypointType::Finish,
            2 => WaypointType::Checkpoint,
            3 => WaypointType::None,
            4 => WaypointType::StartFinish,
            o => WaypointType::Other(o),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BlockKind {
    Classic,
    Flat,
    Frontier,
    Road,
    Clip,
    Slope,
    Pylon,
    RectAsym,
    Other(u32),
}

impl BlockKind {
    fn from_class(c: u32) -> Self {
        match c {
            0x0305_1000 => BlockKind::Classic,
            0x0304_F000 => BlockKind::Flat,
            0x0305_0000 => BlockKind::Frontier,
            0x0305_2000 => BlockKind::Road,
            0x0305_3000 => BlockKind::Clip,
            0x0305_4000 => BlockKind::Slope,
            0x0305_5000 => BlockKind::Pylon,
            0x0305_6000 => BlockKind::RectAsym,
            o => BlockKind::Other(o),
        }
    }
}

/// Side of a cell in the block's own frame, in the order of the clip list of a unit.
///
/// Derived from the data: the start line's only clip is on side 0, the direction its car spawn
/// faces (+Z); `StadiumRoadMainGTCurve3` enters on side 1 at cell (0,0,0) and leaves on side 0 at
/// (2,0,2), which only fits side 1 = -X.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    PosZ = 0,
    NegX = 1,
    NegZ = 2,
    PosX = 3,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::PosZ, Side::NegX, Side::NegZ, Side::PosX];

    pub fn from_index(i: usize) -> Side {
        Side::ALL[i & 3]
    }
    /// Cell step (dx, dz) towards this side.
    pub fn step(self) -> (i32, i32) {
        match self {
            Side::PosZ => (0, 1),
            Side::NegX => (-1, 0),
            Side::NegZ => (0, -1),
            Side::PosX => (1, 0),
        }
    }
    pub fn opposite(self) -> Side {
        Side::from_index(self as usize + 2)
    }
}

/// One occupied cell of a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitInfo {
    /// Cell offset from the block origin, block frame.
    pub offset: [i32; 3],
    /// Clip block name per side ([`Side`] order).
    pub clips: [Option<String>; 4],
    /// First three words of chunk 0x03036000: `Pylons` (mask of the 8 pylon slots, block frame),
    /// `AcceptPylons` (bool), and a word of unknown meaning.
    pub head: [u32; 3],
    /// Slots in which pylons of units above may pass this cell: chunk 0x03036004 if present,
    /// else all or none after `head[1]`.
    pub accept_pylons: u32,
    pub surface: Option<String>,
    pub terrain_modifier: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockInfo {
    pub name: String,
    pub collection: String,
    pub author: String,
    /// Editor toolbar folder, `/`-separated, e.g. `RoadMain/Race/`.
    pub folder: String,
    /// Position inside the folder.
    pub catalog_position: u32,
    /// Raw words of chunk 0x0301A007.
    pub collector_words: [u32; 6],
    pub kind: BlockKind,
    pub ground: Vec<UnitInfo>,
    pub air: Vec<UnitInfo>,
    /// Number of mobil variants (shape variants selected by the block flags).
    pub ground_variants: usize,
    pub air_variants: usize,
    /// Interchangeable models per ground variant; flag bits 6 to 11 choose one.
    pub ground_models: Vec<usize>,
    pub waypoint: WaypointType,
    /// Car spawn in the block frame: rotation (3x3, row major) then position in metres.
    pub spawn_ground: Option<[f32; 12]>,
    pub spawn_air: Option<[f32; 12]>,
    /// Clip blocks: name of the clip this one connects to (asymmetric clips, chunk 0x03053002).
    pub asym_clip: Option<String>,
    pub pack_path: String,
}

impl BlockInfo {
    pub fn units(&self, ground: bool) -> &[UnitInfo] {
        if ground && !self.ground.is_empty() { &self.ground } else { &self.air }
    }
    /// Size of the footprint in cells (x, y, z), block frame.
    pub fn size(&self, ground: bool) -> [i32; 3] {
        let mut s = [0; 3];
        for u in self.units(ground) {
            for (k, v) in s.iter_mut().enumerate() {
                *v = (*v).max(u.offset[k] + 1);
            }
        }
        s
    }
    pub fn is_clip(&self) -> bool {
        self.kind == BlockKind::Clip
    }
    /// Terrain blocks (zones) are painted on the ground layer, not placed as track pieces.
    pub fn is_terrain(&self) -> bool {
        matches!(self.kind, BlockKind::Flat | BlockKind::Frontier)
    }
    pub fn has_ground(&self) -> bool {
        !self.ground.is_empty()
    }
    pub fn has_air(&self) -> bool {
        !self.air.is_empty()
    }
}

/// Grid of an environment (cell size in metres and map size in cells).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub square_size: f32,
    pub square_height: f32,
    pub size: [u32; 3],
}

impl Grid {
    /// Cell size per environment and the largest map size of its decorations (`decoration_sizes`).
    /// Stadium cell size confirmed in FV (start block at cell (16, 1, 4) spawns the car at
    /// (528, 10.21, 139.2) = cell * (32, 8, 32) + spawn offset); the cell sizes of all environments match the
    /// FV instance positions of the stock campaigns. The map sizes are not verified.
    pub fn for_environment(env: &str) -> Grid {
        let (square_size, square_height, size) = match env {
            "Stadium" => (32.0, 8.0, [32, 32, 32]),
            "Island" => (64.0, 8.0, [45, 36, 45]),
            "Coast" => (16.0, 4.0, [45, 36, 45]),
            "Bay" => (32.0, 8.0, [45, 36, 45]),
            "Rally" => (32.0, 8.0, [45, 18, 45]),
            "Alpine" | "Snow" => (32.0, 16.0, [45, 18, 45]),
            "Speed" | "Desert" => (32.0, 16.0, [45, 18, 45]),
            _ => (32.0, 8.0, [32, 32, 32]),
        };
        Grid { square_size, square_height, size }
    }
}

/// Map sizes offered by an environment (`CGameCtnDecorationSize`, chunk 0x0303B001), in cells.
pub fn decoration_sizes(set: &PackSet, environment: &str) -> Result<Vec<(String, [u32; 3])>> {
    let mut out = Vec::new();
    for e in set.list() {
        if e.class_id != 0x0303_B000 || !e.pack.eq_ignore_ascii_case(environment) {
            continue;
        }
        let a = read_archive(set.open_stream_ref(e.file_ref)?);
        let Some(c) = a.root().and_then(|r| r.chunk(0x0303_B001)) else { continue };
        let v = |f: &str| c.field(f).and_then(Value::as_u32).unwrap_or(0);
        let name = tmf_gbx::PathCatalog::build(set).plain_path(e.file_ref).unwrap_or(e.path).to_string();
        out.push((name, [v("size_x"), v("size_y"), v("size_z")]));
    }
    Ok(out)
}

/// A terrain zone of the environment (`CGameCtnZoneFlat`, `CGameCtnZoneFrontier`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    pub name: String,
    /// Cells a frontier lies above its parent zone.
    pub height: i32,
    /// The flat or frontier block of the zone.
    pub block: String,
    /// Clip block of a flat zone: its end pieces close open block sides.
    pub clip: Option<String>,
    /// Frontiers: the zones outside and inside.
    pub between: Option<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct BlockCatalog {
    pub blocks: BTreeMap<String, BlockInfo>,
    pub zones: Vec<Zone>,
    /// Pack files that could not be read completely: (path, reason).
    pub failed: Vec<(String, String)>,
}

pub fn is_block_info_class(c: u32) -> bool {
    c & 0xFFF == 0 && (0x0304_E000..=0x0305_6000).contains(&c)
}

impl BlockCatalog {
    /// All block infos of all packs, or only those whose collection is `environment`.
    pub fn load(set: &PackSet, environment: Option<&str>) -> Result<Self> {
        let mut cat = BlockCatalog::default();
        let mut names: HashMap<FileRef, String> = HashMap::new();
        // Zones name the files of their blocks, whose names can differ from the blocks' (`Grass` is `IslandGrass`).
        let mut files: Vec<[Option<FileRef>; 2]> = Vec::new();
        // Units name the files of their clips; one is misspelt inside (`AlpineRoadChaletClipPillar`).
        let mut clip_files: HashMap<String, String> = HashMap::new();
        for e in set.list() {
            if matches!(e.class_id, 0x0305_D000 | 0x0305_E000) && environment.is_some_and(|env| e.pack.eq_ignore_ascii_case(env)) {
                let a = read_archive(set.open_stream_ref(e.file_ref)?);
                match zone(&a) {
                    Some(z) => {
                        cat.zones.push(z);
                        files.push(zone_files(&a).map(|r| set.resolve(&format!("{}:{}\\{}", e.pack, e.pack, a.refs.declared_path(a.refs.by_node(r?)?)?))));
                    }
                    None => cat.failed.push((format!("{}:{}", e.pack, e.path), a.stop.map(|s| s.message).unwrap_or_default())),
                }
                continue;
            }
            if !is_block_info_class(e.class_id) {
                continue;
            }
            if let Some(env) = environment
                && !e.pack.eq_ignore_ascii_case(env)
            {
                continue;
            }
            let label = format!("{}:{}", e.pack, e.path);
            let a = read_archive(set.open_stream_ref(e.file_ref)?);
            match block_info(&a, &label) {
                Some(b) if environment.is_none_or(|env| b.collection == env) => {
                    if !a.complete {
                        cat.failed.push((label, a.stop.map(|s| s.message).unwrap_or_default()));
                    }
                    names.insert(e.file_ref, b.name.clone());
                    for p in a.refs.refs.iter().filter_map(|r| a.refs.declared_path(r)) {
                        let stem = p.rsplit(['\\', '/']).next().and_then(|f| f.split('.').next()).unwrap_or_default();
                        if b.units(true).iter().chain(b.units(false)).any(|u| u.clips.iter().flatten().any(|c| c == stem)) {
                            clip_files.entry(stem.to_string()).or_insert_with(|| format!("{}:{}\\{p}", e.pack, e.pack));
                        }
                    }
                    cat.blocks.insert(b.name.clone(), b);
                }
                Some(_) => {}
                None => cat.failed.push((label, a.stop.map(|s| s.message).unwrap_or_else(|| "no block info".into()))),
            }
        }
        let known: HashMap<String, String> = clip_files
            .iter()
            .filter(|(stem, _)| !cat.blocks.contains_key(*stem))
            .filter_map(|(stem, p)| Some((stem.clone(), names.get(&set.resolve(p)?)?.clone())))
            .collect();
        for u in cat.blocks.values_mut().flat_map(|b| b.ground.iter_mut().chain(&mut b.air)) {
            for c in u.clips.iter_mut().flatten() {
                if let Some(n) = known.get(c) {
                    c.clone_from(n);
                }
            }
        }
        for (z, [block, clip]) in cat.zones.iter_mut().zip(files) {
            if let Some(n) = block.and_then(|f| names.get(&f)) {
                z.block.clone_from(n);
            }
            if let Some(n) = clip.and_then(|f| names.get(&f)) {
                z.clip = Some(n.clone());
            }
        }
        Ok(cat)
    }

    pub fn get(&self, name: &str) -> Option<&BlockInfo> {
        self.blocks.get(name)
    }

    /// Folder tree of the editor toolbar: folder -> block names sorted by catalog position.
    pub fn folders(&self) -> BTreeMap<String, Vec<&BlockInfo>> {
        let mut m: BTreeMap<String, Vec<&BlockInfo>> = BTreeMap::new();
        for b in self.blocks.values() {
            m.entry(b.folder.clone()).or_default().push(b);
        }
        for v in m.values_mut() {
            v.sort_by_key(|b| (b.catalog_position, b.name.clone()));
        }
        m
    }
}

fn str_field(n: &NodeDump, chunk: u32, field: &str) -> Option<String> {
    n.chunk(chunk)?.field(field)?.as_str().map(str::to_string)
}

fn words(a: &Archive, n: &NodeDump, chunk: u32, count: usize) -> Option<Vec<u32>> {
    let c = n.chunk(chunk)?;
    let bytes = a.bytes.as_ref().or(a.unverified_bytes.as_ref())?;
    let start = c.offset + 4 + if c.skippable.is_some() { 8 } else { 0 };
    let raw = bytes.get(start..start + 4 * count)?;
    Some(raw.chunks(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect())
}

fn ref_name(a: &Archive, v: &Value) -> Option<String> {
    let r = v.as_node()?;
    match r {
        NodeRef::Null | NodeRef::Deferred => None,
        NodeRef::External(i) => {
            let p = a.external_path(i)?;
            let file = p.rsplit(['\\', '/']).next()?.to_string();
            Some(file.split('.').next().unwrap_or(&file).to_string())
        }
        _ => {
            let n = a.nodes.get(&r.index()?)?;
            str_field(n, 0x0301_A00B, "name").or_else(|| Some(format!("#node{}", r.index()?)))
        }
    }
}

fn units(a: &Archive, list: Option<&Value>) -> Vec<UnitInfo> {
    let Some(items) = list.and_then(Value::as_list) else { return Vec::new() };
    items
        .iter()
        .filter_map(|v| {
            let idx = v.as_node()?.index()?;
            let n = a.nodes.get(&idx)?;
            let w = words(a, n, 0x0303_6000, 6)?;
            let mut clips: [Option<String>; 4] = Default::default();
            if let Some(src) = n.chunk(0x0303_6000).and_then(|c| c.field("sources")).and_then(Value::as_list) {
                for (k, s) in src.iter().take(4).enumerate() {
                    clips[k] = ref_name(a, s);
                }
            }
            Some(UnitInfo {
                offset: [w[3] as i32, w[4] as i32, w[5] as i32],
                clips,
                head: [w[0], w[1], w[2]],
                accept_pylons: n
                    .chunk(0x0303_6004)
                    .and_then(|c| c.field("helper_mask"))
                    .and_then(Value::as_u32)
                    .unwrap_or(if w[1] != 0 { 0xff } else { 0 }),
                surface: str_field(n, 0x0303_6001, "surface"),
                terrain_modifier: str_field(n, 0x0303_6005, "terrain_modifier"),
            })
        })
        .collect()
}

fn spawn(v: &[f32]) -> Option<[f32; 12]> {
    v.try_into().ok()
}

const ZONE_OWN: [u32; 4] = [0x0305_D001, 0x0305_D000, 0x0305_E001, 0x0305_E000];

/// External references of a zone's block and clip.
fn zone_files(a: &Archive) -> [Option<u32>; 2] {
    ["block", "clip"].map(|f| {
        let root = a.root()?;
        match ZONE_OWN.iter().find_map(|&c| root.chunk(c)?.field(f))?.as_node()? {
            NodeRef::External(i) => Some(i),
            _ => None,
        }
    })
}

fn zone(a: &Archive) -> Option<Zone> {
    let root = a.root()?;
    let field = |ids: &[u32], f: &str| ids.iter().find_map(|&c| root.chunk(c)?.field(f));
    const COMMON: [u32; 3] = [0x0305_C003, 0x0305_C002, 0x0305_C001];
    let text = |f: &str| field(&ZONE_OWN, f).and_then(Value::as_str).map(str::to_string);
    Some(Zone {
        name: field(&COMMON, "name")?.as_str()?.to_string(),
        height: field(&COMMON, "height").and_then(Value::as_u32).unwrap_or(0) as i32,
        block: ref_name(a, field(&ZONE_OWN, "block")?)?,
        clip: field(&ZONE_OWN, "clip").and_then(|v| ref_name(a, v)),
        between: text("parent").zip(text("child")),
    })
}

fn block_info(a: &Archive, label: &str) -> Option<BlockInfo> {
    let root = a.root()?;
    let name = str_field(root, 0x0301_A00B, "name").or_else(|| str_field(root, 0x0304_E005, "name"))?;
    let info = root
        .chunks
        .iter()
        .find(|c| matches!(c.id, 0x0304_E000 | 0x0304_E001 | 0x0304_E004 | 0x0304_E005 | 0x0304_E008))?;
    let kind = BlockKind::from_class(a.class_id());
    let mobils = |v: &Value| v.as_struct().and_then(|s| s.iter().find(|f| f.name == "mobils")?.value.as_list().map(<[Value]>::to_vec)).unwrap_or_default();
    // A clip's list can hold an empty first model: it has none then.
    let empty = |v: &Value| kind == BlockKind::Clip && !mobils(v).first().and_then(Value::as_node).is_some_and(|r| !matches!(r, NodeRef::Null));
    let variants = |f: &str| info.field(f).and_then(Value::as_list).filter(|l| !l.first().is_some_and(empty)).map_or(0, <[Value]>::len);
    let isos = root.chunk(0x0304_E00C).and_then(|c| c.field("isos")).and_then(Value::as_floats);
    let collector_words: [u32; 6] = words(a, root, 0x0301_A007, 6).and_then(|v| v.try_into().ok()).unwrap_or_default();
    Some(BlockInfo {
        collection: str_field(root, 0x0301_A00B, "collection").unwrap_or_default(),
        author: str_field(root, 0x0301_A00B, "author").unwrap_or_default(),
        folder: str_field(root, 0x0301_A009, "page_name").unwrap_or_default().replace('\\', "/"),
        catalog_position: collector_words[2],
        collector_words,
        kind,
        ground: units(a, info.field("ground_units")),
        air: units(a, info.field("air_units")),
        ground_variants: variants("ground_mobils"),
        air_variants: variants("air_mobils"),
        ground_models: info
            .field("ground_mobils")
            .and_then(Value::as_list)
            .map(|l| l.iter().map(|v| v.as_struct().and_then(|s| s.iter().find(|f| f.name == "mobils")?.value.as_list()).map_or(0, <[Value]>::len)).collect())
            .unwrap_or_default(),
        waypoint: root
            .chunk(0x0304_E00E)
            .and_then(|c| c.field("value"))
            .and_then(Value::as_u32)
            .map_or(WaypointType::None, WaypointType::from_u32),
        spawn_ground: isos.and_then(|f| spawn(&f[..12])),
        spawn_air: isos.and_then(|f| spawn(&f[12..24])),
        asym_clip: str_field(root, 0x0305_3002, "clip_id"),
        pack_path: label.to_string(),
        name,
    })
}
