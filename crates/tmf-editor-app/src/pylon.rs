//! The game's generated pylons: columns under air blocks whose units ask for them.
//!
//! Placement follows the game's pylon update (clean-room description in
//! NOTIZEN.md): every cell column has eight pylon slots, two per side, shared with the
//! neighbour across that side. A slot gets a pylon from the highest unit that asks for it (its
//! own `Pylons` bit or the neighbour's mirrored bit) down to the ground, unless an occupied cell
//! in between does not accept pylons. Meshes are the pylon block info's `Ground{n}` solids, one
//! per height in cells.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::{Mat4, Vec3};
use tmf_editor::map::{Convention, placed_units, world_side};
use tmf_gbx::archive::{Archive, NodeDump, NodeRef, Options, Value, read_archive, read_archive_with};
use tmf_pak::PackSet;
use tmf_scene::{Material, Mesh, Vertex};

use crate::state::EditorState;

/// Distance of a slot from the cell corner along its side (CGameCtnApp field, 4.0 in the game).
const SLOT_INSET: f32 = 4.0;

/// One drawable part of a pylon solid, in solid space.
#[derive(Clone)]
pub struct Part {
    pub mesh: Arc<Mesh>,
    pub material: Arc<Material>,
    pub local: Mat4,
}

/// Pylon meshes of one environment; `heights[n - 1]` spans `n` cells.
#[derive(Clone, Default)]
pub struct Kit {
    pub env: String,
    pub heights: Vec<Vec<Part>>,
}

impl Kit {
    pub fn parts(&self) -> impl Iterator<Item = &Part> {
        self.heights.iter().flatten()
    }
}

/// A pylon to draw: `cells` tall, standing at `transform`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pylon {
    pub cells: u32,
    pub transform: Mat4,
}

/// Loads the pylon solids of `env` (none in environments without a pylon block info, and none
/// used in Stadium, whose units never ask for pylons).
pub fn load_kit(set: &PackSet, env: &str) -> Kit {
    let mut kit = Kit { env: env.to_string(), heights: Vec::new() };
    let Some(e) = set.list().iter().find(|e| e.class_id == 0x0305_5000 && e.pack.eq_ignore_ascii_case(env)).cloned() else {
        return kit;
    };
    let Ok(stream) = set.open_stream_ref(e.file_ref) else { return kit };
    let info = read_archive(stream);
    // Ground mobils in node order: MobilsGroundHeight1..15 (Stadium's Start/Straight/End
    // pieces are never used, see above).
    let mut refs: Vec<_> = info.refs.refs.iter().collect();
    refs.sort_by_key(|r| r.node_index);
    for r in refs {
        let Some(path) = info.refs.resolve(e.path, r) else { continue };
        if !path.contains("Ground") {
            continue;
        }
        kit.heights.push(load_solid(set, &path).unwrap_or_default());
    }
    kit
}

pub(crate) fn load_solid(set: &PackSet, path: &str) -> Option<Vec<Part>> {
    let r = set.resolve(path)?;
    let a = read_archive_with(set.open_stream_ref(r).ok()?, &Options { keep_skipped: true, ..Options::default() });
    let root = a.root()?;
    let tree = root.chunk(0x0900_5011)?.field("tree")?.as_node()?;
    let mut out = Vec::new();
    walk(&a, path, tree, Mat4::IDENTITY, &mut out, 0);
    Some(out)
}

fn node(a: &Archive, r: NodeRef) -> Option<&NodeDump> {
    a.nodes.get(&r.index()?)
}

/// Bit of a tree's state flags; collision trees lack it.
const VISIBLE: u32 = 8;

fn walk(a: &Archive, path: &str, r: NodeRef, parent: Mat4, out: &mut Vec<Part>, depth: u32) {
    let Some(n) = node(a, r).filter(|_| depth < 16) else { return };
    let state = n.chunks.iter().find(|c| matches!(c.id, 0x0904_f010 | 0x0904_f018 | 0x0904_f019 | 0x0904_f01a));
    if state.and_then(|c| c.field("flags")).and_then(Value::as_u32).is_some_and(|f| f & VISIBLE == 0) {
        return;
    }
    let loc = state.and_then(|c| c.field("location")).and_then(Value::as_floats);
    // The rows of the matrix, then the translation (`end_pieces_match_fv`: the turned grass of the end pieces).
    let local = match loc {
        Some(l) if l.len() == 12 => Mat4::from_cols_array(&[l[0], l[3], l[6], 0.0, l[1], l[4], l[7], 0.0, l[2], l[5], l[8], 0.0, l[9], l[10], l[11], 1.0]),
        _ => Mat4::IDENTITY,
    };
    let m = parent * local;
    if let Some(c) = [0x0904_f016, 0x0904_f014, 0x0904_f012, 0x0904_f00e].iter().find_map(|id| n.chunk(*id)) {
        let visual = c.field("visual").and_then(Value::as_node).and_then(|v| node(a, v));
        let shader = c.field("shader").and_then(Value::as_node);
        if let (Some(v), Some(NodeRef::External(s))) = (visual, shader)
            && let Some(mesh) = visual_mesh(v)
            && let Some(mat) = a.ref_path(path, s)
        {
            out.push(Part {
                mesh: Arc::new(mesh),
                material: Arc::new(Material { source_path: mat, ..Material::default() }),
                local: m,
            });
        }
    }
    let children = n.chunk(0x0904_f006).and_then(|c| c.field("children")).and_then(Value::as_list).unwrap_or(&[]);
    for ch in children {
        if let Some(cr) = ch.as_node() {
            walk(a, path, cr, m, out, depth + 1);
        }
    }
    // A tree with distance levels holds its trees there; the first is the closest.
    let levels = n.chunk(0x0901_5002).and_then(|c| c.field("levels")).and_then(Value::as_list).unwrap_or(&[]);
    let first = levels.first().and_then(Value::as_struct).and_then(|s| s.iter().find(|f| f.name == "tree"));
    if let Some(t) = first.and_then(|f| f.value.as_node()) {
        walk(a, path, t, m, out, depth + 1);
    }
}

fn bytes(v: &Value) -> Option<&[u8]> {
    match v {
        Value::Bytes { len, preview } if preview.len() == *len => Some(preview),
        Value::Array { count, stride, preview } if preview.len() == *count as usize * stride => Some(preview),
        _ => None,
    }
}

fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Indexed triangles of a `CPlugVisualIndexedTriangles` read with `keep_skipped`. Normals are
/// recomputed from the faces (the packed normal format is not verified).
pub(crate) fn visual_mesh(v: &NodeDump) -> Option<Mesh> {
    let geo = v.chunk(0x0900_600e)?;
    let flags = match geo.field("flags")? {
        Value::Hex(f) | Value::U32(f) => *f,
        _ => return None,
    };
    let count = match geo.field("vertex_count")? {
        Value::U32(c) => *c as usize,
        _ => return None,
    };
    let stride = tmf_gbx::archive::vertex_stride(flags) as usize;
    let raw = bytes(v.chunk(0x0902_c004)?.field("vertices")?)?;
    if raw.len() != count * stride {
        return None;
    }
    let uv = geo
        .field("tex_coords")
        .and_then(Value::as_list)
        .and_then(|l| l.first())
        .and_then(Value::as_struct)
        .and_then(|s| {
            let kind = s.iter().find(|f| f.name == "kind").map(|f| &f.value)?;
            let k = match kind {
                Value::Hex(k) | Value::U32(k) => *k & 0xff,
                _ => return None,
            };
            let data = bytes(&s.iter().find(|f| f.name == "data")?.value)?;
            let st = *[8, 12, 16].get(k as usize)?;
            (data.len() == count * st).then_some((data, st))
        });
    let has_color = flags & 0x40 != 0;
    let color_at = 12 + if flags & 0x20 != 0 { 4 } else { 0 };
    if stride < 12 || (has_color && color_at + 4 > stride) {
        return None;
    }
    let mut vertices: Vec<Vertex> = (0..count)
        .map(|i| {
            let o = i * stride;
            let color = if has_color {
                let c = &raw[o + color_at..o + color_at + 4];
                [c[2] as f32 / 255.0, c[1] as f32 / 255.0, c[0] as f32 / 255.0, c[3] as f32 / 255.0]
            } else {
                [1.0; 4]
            };
            Vertex {
                position: [f32_at(raw, o), f32_at(raw, o + 4), f32_at(raw, o + 8)],
                normal: [0.0; 3],
                color,
                uv0: uv.map_or([0.0; 2], |(d, st)| [f32_at(d, i * st), f32_at(d, i * st + 4)]),
            }
        })
        .collect();
    let ib = v.chunk(0x0906_a001)?.field("indices").and_then(bytes)?;
    let indices: Vec<u32> = ib.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c) as u32).collect();
    if !indices.len().is_multiple_of(3) || indices.iter().any(|&i| i as usize >= count) {
        return None;
    }
    for t in indices.as_chunks::<3>().0 {
        let p = |i: u32| Vec3::from_array(vertices[i as usize].position);
        let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
        for &i in t {
            let v = &mut vertices[i as usize].normal;
            *v = (Vec3::from_array(*v) + n).to_array();
        }
    }
    for v in &mut vertices {
        v.normal = Vec3::from_array(v.normal).try_normalize().unwrap_or(Vec3::Y).to_array();
    }
    Some(Mesh { vertices, indices })
}

/// Pylon and accept masks per occupied cell, in world slots.
fn cell_masks(st: &EditorState) -> HashMap<[i32; 3], (u8, u8)> {
    let conv = Convention::GAME;
    let mut out: HashMap<[i32; 3], (u8, u8)> = HashMap::new();
    for b in st.map.blocks() {
        let Some(info) = st.cat.get(&b.name) else { continue };
        let mut world = [0usize; 4];
        for (i, w) in world.iter_mut().enumerate() {
            *w = side_index(world_side(i, b.dir, conv)).unwrap_or(i);
        }
        let to_world = |local: u32| {
            (0..8).filter(|s| local & (1 << s) != 0).fold(0u8, |m, s| m | 1 << (2 * world[s / 2] + s % 2))
        };
        for pu in placed_units(info, b, conv) {
            let e = out.entry(pu.cell).or_default();
            e.0 |= to_world(pu.unit.head[0]);
            e.1 |= to_world(pu.unit.accept_pylons);
        }
    }
    out
}

/// Side index (0 +Z, 1 -X, 2 -Z, 3 +X: the game's North, East, South, West) of a cell step.
fn side_index(step: (i32, i32)) -> Option<usize> {
    match step {
        (0, 1) => Some(0),
        (-1, 0) => Some(1),
        (0, -1) => Some(2),
        (1, 0) => Some(3),
        _ => None,
    }
}

/// Slot on the neighbour's side that is the same spot (`GetNeighbourPylonIndex`).
fn neighbour_slot(i: usize) -> usize {
    [5, 4, 7, 6, 1, 0, 3, 2][i]
}

/// Slot position in the cell (metres from its low corner) and quarter turns about +Y.
fn slot_place(i: usize, size: f32) -> (f32, f32, i32) {
    let (a, b) = (SLOT_INSET, size - SLOT_INSET);
    match i {
        0 => (b, size, 2),
        1 => (a, size, 0),
        2 => (0.0, b, 1),
        3 => (0.0, a, 3),
        4 => (a, 0.0, 0),
        5 => (b, 0.0, 2),
        6 => (size, a, 3),
        _ => (size, b, 1),
    }
}

/// Pylons of the map, deduplicated (both columns of a shared slot generate the same pylon).
pub fn place(st: &EditorState, max_cells: usize) -> Vec<Pylon> {
    if max_cells == 0 {
        return Vec::new();
    }
    let grid = st.map.grid;
    let masks = cell_masks(st);
    let mut columns: HashSet<(i32, i32)> = HashSet::new();
    for (c, (p, _)) in &masks {
        if *p != 0 {
            columns.insert((c[0], c[2]));
            for d in 0..4 {
                let (dx, dz) = [(0, 1), (-1, 0), (0, -1), (1, 0)][d];
                columns.insert((c[0] + dx, c[2] + dz));
            }
        }
    }
    let size = [grid.size[0] as i32, grid.size[1] as i32, grid.size[2] as i32];
    let valid = |x: i32, z: i32| x >= 0 && z >= 0 && x < size[0] && z < size[2];
    let terrain = st.map.terrain_heights(&st.cat);
    let mut seen: HashSet<([i32; 3], i32, u32)> = HashSet::new();
    let mut out = Vec::new();
    let mut cols: Vec<_> = columns.into_iter().filter(|&(x, z)| valid(x, z)).collect();
    cols.sort_unstable();
    for (x, z) in cols {
        let bottom = terrain.get(&(x, z)).copied().unwrap_or(st.ground_y);
        let mut slots: [Option<(i32, i32)>; 8] = [None; 8];
        for y in ((bottom + 1)..size[1]).rev() {
            let own = masks.get(&[x, y, z]).map_or(0, |m| m.0);
            for (i, slot) in slots.iter_mut().enumerate() {
                if slot.is_some() {
                    continue;
                }
                let (dx, dz) = [(0, 1), (-1, 0), (0, -1), (1, 0)][i / 2];
                let (nx, nz) = (x + dx, z + dz);
                let ns = neighbour_slot(i);
                let theirs = if valid(nx, nz) { masks.get(&[nx, y, nz]).map_or(0, |m| m.0) } else { 0 };
                if own & (1 << i) == 0 && theirs & (1 << ns) == 0 {
                    continue;
                }
                let blocked = (bottom..y).any(|yy| {
                    let a = masks.get(&[x, yy, z]).is_some_and(|m| m.1 & (1 << i) == 0);
                    let b = valid(nx, nz) && masks.get(&[nx, yy, nz]).is_some_and(|m| m.1 & (1 << ns) == 0);
                    a || b
                });
                if !blocked {
                    *slot = Some((bottom, y - 1));
                }
            }
        }
        for (i, s) in slots.iter().enumerate() {
            let Some((lo, hi)) = *s else { continue };
            let cells = (hi - lo + 1) as u32;
            if cells as usize > max_cells {
                continue;
            }
            let (px, pz, turns) = slot_place(i, grid.square_size);
            let wx = x as f32 * grid.square_size + px;
            let wz = z as f32 * grid.square_size + pz;
            let key = ([(wx * 4.0).round() as i32, lo, (wz * 4.0).round() as i32], turns, cells);
            if !seen.insert(key) {
                continue;
            }
            let t = Mat4::from_translation(Vec3::new(wx, lo as f32 * grid.square_height, wz)) * Mat4::from_rotation_y(turns as f32 * std::f32::consts::FRAC_PI_2);
            out.push(Pylon { cells, transform: t });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbour_slots_meet() {
        for i in 0..8 {
            let (x, z, t) = slot_place(i, 32.0);
            let (dx, dz) = [(0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)][i / 2];
            let (nx, nz, nt) = slot_place(neighbour_slot(i), 32.0);
            assert_eq!((x, z, t), (nx + dx * 32.0, nz + dz * 32.0, nt), "slot {i}");
        }
    }

    #[test]
    #[ignore = "needs the game packs"]
    fn kits_load() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = PackSet::open(&packs).unwrap();
        for env in ["Speed", "Alpine", "Island", "Stadium", "Rally"] {
            let kit = load_kit(&set, env);
            let parts: Vec<usize> = kit.heights.iter().map(Vec::len).collect();
            eprintln!("{env}: {} heights, parts {parts:?}", kit.heights.len());
            for (h, parts) in kit.heights.iter().enumerate().take(3) {
                for p in parts {
                    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                    for v in &p.mesh.vertices {
                        let q = p.local.transform_point3(Vec3::from_array(v.position));
                        lo = lo.min(q);
                        hi = hi.max(q);
                    }
                    eprintln!("  h{} {} v {} t {} {lo:?}..{hi:?}", h + 1, p.material.source_path, p.mesh.vertices.len(), p.mesh.indices.len() / 3);
                }
            }
            if env != "Stadium" && env != "Rally" {
                assert_eq!(kit.heights.len(), 15);
                assert!(kit.heights.iter().all(|h| !h.is_empty()));
            }
        }
    }

    #[test]
    #[ignore = "needs the game packs"]
    fn blocks_asking_for_pylons() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = PackSet::open(&packs).unwrap();
        for env in ["Speed", "Alpine", "Island"] {
            let cat = tmf_editor::BlockCatalog::load(&set, Some(env)).unwrap();
            let mut names: Vec<String> = Vec::new();
            for b in cat.blocks.values() {
                for (air, units) in [(false, &b.ground), (true, &b.air)] {
                    let m: Vec<u32> = units.iter().map(|u| u.head[0]).collect();
                    if m.iter().any(|&v| v != 0) {
                        names.push(format!("{}{} {m:?}", b.name, if air { "/air" } else { "" }));
                    }
                }
            }
            eprintln!("{env}: {}", names.join(", "));
            let mut accept: std::collections::BTreeMap<(u32, u32), usize> = Default::default();
            for u in cat.blocks.values().flat_map(|b| b.ground.iter().chain(&b.air)) {
                *accept.entry((u.head[1], u.accept_pylons)).or_default() += 1;
            }
            eprintln!("{env} (AcceptPylons bool, mask) -> units: {accept:?}");
            for want in [1u32, 33, 72, 255] {
                let ex: Vec<&str> = cat
                    .blocks
                    .values()
                    .filter(|b| b.air.iter().chain(&b.ground).any(|u| u.accept_pylons == want))
                    .map(|b| b.name.as_str())
                    .take(8)
                    .collect();
                eprintln!("  accept {want}: {ex:?}");
            }
        }
    }
}
