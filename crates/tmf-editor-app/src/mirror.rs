//! The mirror image of a block: another block of the game, or the same one turned, whose model is the mirrored model.
//! Nothing says which blocks belong together, so the shapes are compared point by point.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use tmf_editor::catalog::{BlockCatalog, BlockKind, Grid};
use tmf_editor::challenge::{Block, Dir};

use crate::blockmesh::{self, BlockMeshes, BlockModel, Key, State};

/// Points this close (m) are the same; the models of a pair differ by rounding.
const NEAR: f32 = 0.2;
/// Share of the points that must agree. Signs and lamps on one side are few points.
const ALIKE: f32 = 0.97;
/// Dirt and the like has bumps of its own on each side: distance and share for the block itself and the one named as
/// its partner, when no exact image is there. The best direction wins.
const ROUGH: (f32, f32) = (1.2, 0.9);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Across {
    X,
    Z,
}

impl Across {
    /// The direction whose forward is the mirrored forward (North +Z, East -X, South -Z, West +X).
    fn dir(self, d: Dir) -> Dir {
        let d = d as u8;
        Dir::from_u8(match self {
            Across::X => (4 - d) % 4,
            Across::Z => (6 - d) % 4,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Partner {
    Is { name: String, variant: u32, dir: Dir },
    None,
    /// The model of the block is not loaded yet.
    Unknown,
}

/// Name, variant, on the ground, direction, axis.
type Asked = (Key, u8, Across);

#[derive(Default)]
pub struct Mirrors(HashMap<Asked, Partner>);

/// Points of the model in its box of `size` metres, turned to `dir`.
fn points(cat: &BlockCatalog, m: &BlockModel, k: &Key, dir: Dir, grid: &Grid) -> Option<(Vec<Vec3>, Vec3)> {
    let cells = cat.get(&k.name)?.size(k.ground);
    let turn = blockmesh::dir_transform(cells, dir, grid);
    let size = Vec3::new(cells[0] as f32 * grid.square_size, cells[1] as f32 * grid.square_height, cells[2] as f32 * grid.square_size);
    let size = if (dir as u8).is_multiple_of(2) { size } else { Vec3::new(size.z, size.y, size.x) };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in &m.parts {
        let at = turn * p.local;
        for v in &p.mesh.vertices {
            let v = at.transform_point3(Vec3::from_array(v.position));
            if seen.insert((v * 50.0).round().as_ivec3()) {
                out.push(v);
            }
        }
    }
    Some((out, size))
}

struct Near(HashMap<[i32; 3], Vec<Vec3>>, f32);

impl Near {
    fn of(all: &[Vec3], near: f32) -> Near {
        let mut m: HashMap<[i32; 3], Vec<Vec3>> = HashMap::new();
        all.iter().for_each(|p| m.entry((*p / near).floor().as_ivec3().to_array()).or_default().push(*p));
        Near(m, near)
    }

    fn has(&self, p: Vec3) -> bool {
        let c = (p / self.1).floor().as_ivec3();
        (-1..=1).any(|x| (-1..=1).any(|y| (-1..=1).any(|z| self.0.get(&[c.x + x, c.y + y, c.z + z]).is_some_and(|v| v.iter().any(|q| q.distance(p) < self.1)))))
    }
}

/// Smaller share of the points of one that the other has too.
fn alike(a: &[Vec3], b: &[Vec3], (near, least): (f32, f32)) -> f32 {
    let share = |a: &[Vec3], b: &Near| a.iter().filter(|p| b.has(**p)).count() as f32 / a.len().max(1) as f32;
    let first = share(a, &Near::of(b, near));
    if first < least { first } else { first.min(share(b, &Near::of(a, near))) }
}

impl Mirrors {
    pub fn partner(&mut self, cat: &BlockCatalog, meshes: &mut BlockMeshes, grid: &Grid, b: &Block, across: Across) -> Partner {
        let asked = (Key::of(b), b.dir as u8, across);
        if let Some(p) = self.0.get(&asked) {
            return p.clone();
        }
        let found = find(cat, meshes, grid, b, across);
        if found != Partner::Unknown {
            self.0.insert(asked, found.clone());
        }
        found
    }
}

/// The name with left and right swapped, or with and without "Mirror": the way the game names most pairs.
fn swapped(name: &str) -> String {
    if name.contains("Left") {
        name.replace("Left", "Right")
    } else if name.contains("Right") {
        name.replace("Right", "Left")
    } else {
        name.strip_suffix("Mirror").map_or_else(|| format!("{name}Mirror"), str::to_string)
    }
}

fn find(cat: &BlockCatalog, meshes: &mut BlockMeshes, grid: &Grid, b: &Block, across: Across) -> Partner {
    let own = Key::of(b);
    let Some(info) = cat.get(&b.name) else { return Partner::None };
    let ahead = across.dir(b.dir);
    // Roads take their shape from their neighbours.
    if info.kind == BlockKind::Road {
        return Partner::Is { name: b.name.clone(), variant: own.variant, dir: ahead };
    }
    let m = match meshes.get(&own) {
        State::Ready(m) => m,
        State::Failed => return Partner::None,
        State::Pending => {
            meshes.request(vec![own]);
            return Partner::Unknown;
        }
    };
    let Some((mut shape, size)) = points(cat, m, &own, b.dir, grid) else { return Partner::None };
    if shape.is_empty() {
        return Partner::None;
    }
    for p in &mut shape {
        match across {
            Across::X => p.x = size.x - p.x,
            Across::Z => p.z = size.z - p.z,
        }
    }
    // The low bits choose the shape; the block itself first, then its shapes, then the rest of its folder.
    let shapes = |name: &str| cat.get(name).map_or(1, |i| if own.ground { i.ground_variants } else { i.air_variants }).clamp(1, 64) as u32;
    let mut keys = vec![own.clone()];
    keys.extend((0..shapes(&own.name)).map(|v| Key { variant: own.variant & !63 | v, ..own.clone() }).filter(|k| *k != own));
    let near = cat.blocks.values().filter(|i| i.name != own.name && i.folder == info.folder && i.kind == info.kind && i.waypoint == info.waypoint && if own.ground { i.has_ground() } else { i.has_air() });
    let named = swapped(&own.name);
    // Blocks of the same shape can do different things (turbo and random turbo).
    let mut near: Vec<_> = near.collect();
    near.sort_by_key(|i| i.name != named);
    keys.extend(near.into_iter().flat_map(|i| (0..shapes(&i.name)).map(|v| Key { name: i.name.clone(), variant: v, ground: own.ground })));
    let mut waits = Vec::new();
    let mut rough: Option<(f32, Partner)> = None;
    for k in keys {
        let m = match meshes.get(&k) {
            State::Ready(m) => m,
            State::Pending => {
                waits.push(k);
                continue;
            }
            State::Failed => continue,
        };
        for turn in 0..4 {
            let dir = ahead.rotate(turn);
            let Some((other, box_)) = points(cat, m, &k, dir, grid) else { continue };
            let counts = other.len().abs_diff(shape.len()) as f32 <= (1.0 - ALIKE) * 2.0 * shape.len() as f32;
            if box_.distance(size) > 0.1 {
                continue;
            }
            if counts && alike(&shape, &other, (NEAR, ALIKE)) >= ALIKE {
                return Partner::Is { name: k.name, variant: k.variant, dir };
            }
            if (k.name == own.name || k.name == named) && k.variant == own.variant {
                // The block itself, unless the other one is clearly closer.
                let score = alike(&shape, &other, ROUGH) - if k.name == own.name { 0.0 } else { 0.02 };
                if score >= ROUGH.1 && rough.as_ref().is_none_or(|r| score > r.0) {
                    rough = Some((score, Partner::Is { name: k.name.clone(), variant: k.variant, dir }));
                }
            }
        }
    }
    if waits.is_empty() {
        return rough.map_or(Partner::None, |r| r.1);
    }
    meshes.request(waits);
    Partner::Unknown
}

#[cfg(all(test, feature = "fv"))]
mod tests {
    use super::*;

    /// Writes the pairs for other programs: `name;on the ground 0|1;partner;direction 0..3`, for the block facing north,
    /// mirrored across X, in its first shape. Roads and blocks without a partner are left out.
    #[test]
    #[ignore = "writes the file TMF_MIRROR_TABLE; needs the game packs and the ForeverValidator DLL"]
    fn table_of_the_mirror_images() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let mut out = String::new();
        for env in ["Stadium", "Island", "Coast", "Bay", "Rally", "Alpine", "Speed"] {
            let cat = std::sync::Arc::new(BlockCatalog::load(&set, Some(env)).unwrap());
            let mut meshes = BlockMeshes::start(cat.clone(), env, Some(packs.clone()));
            let settle = |meshes: &mut BlockMeshes| {
                while meshes.pending() > 0 {
                    meshes.pump();
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            };
            meshes.request(blockmesh::all_keys(&cat));
            settle(&mut meshes);
            let (grid, mut mirrors) = (Grid::for_environment(env), Mirrors::default());
            let (mut written, mut none, mut shapes, mut unread) = (0, 0, Vec::new(), Vec::new());
            for i in cat.blocks.values().filter(|i| !i.is_clip() && !i.is_terrain() && i.kind != BlockKind::Road) {
                for ground in [true, false].into_iter().filter(|g| if *g { i.has_ground() } else { i.has_air() }) {
                    let b = Block::new(&i.name, [0; 3], Dir::North, if ground { tmf_editor::challenge::flags::GROUND } else { 0 });
                    let mut p = Partner::Unknown;
                    for _ in 0..4 {
                        p = mirrors.partner(&cat, &mut meshes, &grid, &b, Across::X);
                        if p != Partner::Unknown {
                            break;
                        }
                        settle(&mut meshes);
                    }
                    match p {
                        Partner::Is { name, variant: 0, dir } => {
                            written += 1;
                            out += &format!("{};{};{name};{}\n", i.name, u8::from(ground), dir as u8);
                        }
                        Partner::Is { name, variant, .. } => shapes.push(format!("{} {ground} -> {name} {variant}", i.name)),
                        Partner::None => none += 1,
                        Partner::Unknown => unread.push(i.name.clone()),
                    }
                }
            }
            println!("{env}: {written} written, {none} without a partner, partner in another shape {shapes:?}, not read {unread:?}");
        }
        std::fs::write(std::env::var("TMF_MIRROR_TABLE").expect("TMF_MIRROR_TABLE"), out).unwrap();
    }

    /// Every Stadium block: its mirror image mirrored again is the block, and the well-known pairs are found.
    #[test]
    #[ignore = "needs the game packs and the ForeverValidator DLL"]
    fn mirror_images_of_the_stadium_blocks() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let cat = std::sync::Arc::new(BlockCatalog::load(&set, Some("Stadium")).unwrap());
        let mut meshes = BlockMeshes::start(cat.clone(), "Stadium", Some(packs));
        meshes.request(blockmesh::all_keys(&cat));
        while meshes.pending() > 0 {
            meshes.pump();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let grid = Grid::for_environment("Stadium");
        let mut mirrors = Mirrors::default();
        let (mut same, mut turned, mut other, mut none, mut odd) = (0, 0, Vec::new(), Vec::new(), Vec::new());
        let t = std::time::Instant::now();
        for i in cat.blocks.values().filter(|i| !i.is_clip() && !i.is_terrain() && (i.has_ground() || i.has_air())) {
            let ground = i.has_ground();
            let b = Block::new(&i.name, [0; 3], Dir::North, if ground { tmf_editor::challenge::flags::GROUND } else { 0 });
            match mirrors.partner(&cat, &mut meshes, &grid, &b, Across::X) {
                Partner::Is { name, variant, dir } => {
                    let back = Block::new(&name, [0; 3], dir, b.flags & !tmf_editor::challenge::flags::VARIANT_MASK | variant);
                    let again = mirrors.partner(&cat, &mut meshes, &grid, &back, Across::X);
                    if again != (Partner::Is { name: b.name.clone(), variant: 0, dir: Dir::North }) {
                        odd.push(format!("{} -> {name} {dir:?} -> {again:?}", b.name));
                    }
                    if b.name.contains("Roulette") {
                        assert!(name.contains("Roulette"), "{} -> {name}", b.name);
                    }
                    if name != b.name {
                        other.push(format!("{} -> {name} {dir:?}", b.name));
                    } else if dir == Dir::North {
                        same += 1;
                    } else {
                        turned += 1;
                    }
                }
                Partner::None => none.push(b.name.clone()),
                Partner::Unknown => panic!("{} not loaded", b.name),
            }
        }
        println!("same {same}, turned {turned}, other block {}, none {}, {:.1} s", other.len(), none.len(), t.elapsed().as_secs_f32());
        println!("other: {other:#?}\nnone: {none:#?}\nnot the same way back: {odd:#?}");
        assert!(same > 100 && turned > 30 && other.len() > 80 && odd.is_empty());
    }
}
