//! From the model to collision triangles and drawable meshes.
//!
//! Limits, all read off the physics source: a mesh octree there splits without a depth limit and its fast traversal
//! holds 24 open nodes, so the triangles are cut into small compact chunks ([`CHUNK_TRIANGLES`]); every chunk is one
//! static solid, and those are searched linearly while the scene is prepared, which bounds their number and with it
//! [`MAX_COLLISION_TRIANGLES`]. Positions are `f32`: [`MAX_COORDINATE`] keeps them finer than 1 mm. Triangles whose
//! plane cannot be computed are never hit and are dropped here ([`MIN_DOUBLE_AREA`]).

use std::collections::{HashMap, HashSet};

use glam::{EulerRot, Quat, Vec3};
use tmf_scene::{Instance, Material, Mesh, RenderLayer, Vertex};

use crate::model::{Alpha, ImageData, MAX_IMAGE_SIDE, Model, ModelMaterial};
use crate::settings::Settings;
use crate::surface::{Sides, Surface, Treatment, guess};

pub const CHUNK_TRIANGLES: usize = 512;
pub const MAX_COLLISION_TRIANGLES: usize = 1_000_000;
pub const MAX_COORDINATE: f32 = 8000.0;
/// Square metres; the physics skips normals shorter than 1e-5 before normalising.
const MIN_DOUBLE_AREA: f32 = 2e-5;
/// Drawn meshes are culled whole, so they are cut into cells of this size.
const CELL_M: f32 = 128.0;
const MAX_CELLS_PER_SIDE: f32 = 24.0;

/// Paths the renderer asks its texture source for.
pub const MATERIAL_PREFIX: &str = "track3d/material/";
pub const TEXTURE_PREFIX: &str = "track3d/texture/";
/// Texture of materials without an image.
pub const WHITE: &str = "track3d/texture/white";

#[derive(Clone, Debug, Default)]
pub struct Collision {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Per triangle, `EPlugSurfaceMaterialId`.
    pub surfaces: Vec<u8>,
    /// Exclusive triangle ends, ascending.
    pub chunk_ends: Vec<u32>,
    pub lowest: f32,
}

#[derive(Clone, Debug)]
pub struct Visual {
    pub meshes: Vec<Mesh>,
    /// `source_path` = [`MATERIAL_PREFIX`] + index into `model_materials`.
    pub materials: Vec<Material>,
    pub instances: Vec<Instance>,
    pub model_materials: Vec<ModelMaterial>,
    pub images: Vec<ImageData>,
    /// [`Model::image_side`].
    pub image_side: u32,
}

impl Default for Visual {
    fn default() -> Self {
        Visual { meshes: Vec::new(), materials: Vec::new(), instances: Vec::new(), model_materials: Vec::new(), images: Vec::new(), image_side: MAX_IMAGE_SIDE }
    }
}

impl Visual {
    /// Of all textures as they are shown, unpacked.
    pub fn image_bytes(&self) -> u64 {
        self.images.iter().map(|i| i.shown_bytes(self.image_side)).sum()
    }

    pub fn material(&self, source_path: &str) -> Option<&ModelMaterial> {
        self.model_materials.get(source_path.strip_prefix(MATERIAL_PREFIX)?.parse::<usize>().ok()?)
    }

    /// Pixels of one of this track's texture paths; `None` for every other path.
    pub fn texture(&self, path: &str) -> Option<Result<(u32, u32, Vec<u8>), String>> {
        let name = path.strip_prefix(TEXTURE_PREFIX)?;
        if path == WHITE {
            return Some(Ok((4, 4, vec![255; 64])));
        }
        let image = name.parse::<usize>().ok().and_then(|i| self.images.get(i));
        Some(image.map_or_else(|| Err("no such image".into()), |i| i.decode_within(self.image_side)))
    }
}

#[derive(Default)]
struct Dropped {
    not_finite: usize,
    too_far: usize,
    flat: usize,
    double: usize,
}

/// From the model's space to the track's.
#[derive(Clone, Copy)]
pub(crate) struct Placing {
    turn: Quat,
    scale: f32,
    offset: Vec3,
}

impl Placing {
    pub fn of(s: &Settings) -> Placing {
        let [x, y, z] = s.rotate_deg.map(f32::to_radians);
        Placing { turn: Quat::from_euler(EulerRot::ZYX, z, y, x), scale: s.scale, offset: Vec3::from_array(s.offset) }
    }

    pub fn point(&self, p: [f32; 3]) -> Vec3 {
        self.turn * (Vec3::from_array(p) * self.scale) + self.offset
    }
}

pub fn build(model: &Model, settings: &Settings, warnings: &mut Vec<String>) -> Result<(Collision, Visual), String> {
    make(model, settings, warnings, None, true)
}

/// Only what is drawn, also of a track that cannot be driven yet; `paint`: every part in one linear colour instead of its
/// texture.
pub fn picture(model: &Model, settings: &Settings, paint: Option<&dyn Fn(Treatment) -> [f32; 3]>) -> Visual {
    make(model, settings, &mut Vec::new(), paint, false).map(|(_, v)| v).unwrap_or_default()
}

fn make(
    model: &Model,
    settings: &Settings,
    warnings: &mut Vec<String>,
    paint: Option<&dyn Fn(Treatment) -> [f32; 3]>,
    physics: bool,
) -> Result<(Collision, Visual), String> {
    let placing = Placing::of(settings);

    let mut unnamed: Vec<String> = Vec::new();
    let treatments: Vec<Treatment> = model
        .parts
        .iter()
        .map(|p| {
            let m = &model.materials[p.material];
            settings.treatment(&m.name, &p.node, &p.mesh).or_else(|| guess(&m.name)).unwrap_or_else(|| {
                if !unnamed.contains(&m.name) {
                    unnamed.push(m.name.clone());
                }
                Treatment::solid(Surface::CONCRETE)
            })
        })
        .collect();
    if !unnamed.is_empty() {
        let shown = unnamed.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
        warnings.push(format!("{} materials without a rule count as concrete: {shown}", unnamed.len()));
    }

    let mut dropped = Dropped::default();
    let (mut facing_down, mut floors) = (0usize, 0usize);
    let mut c = Collision { lowest: f32::INFINITY, ..Default::default() };
    let mut seen: HashSet<[[u32; 3]; 3]> = HashSet::new();
    let mut draw: HashMap<(usize, [i32; 3]), Drawn> = HashMap::new();
    let placed: Vec<Vec<Vec3>> = model
        .parts
        .iter()
        .zip(&treatments)
        .map(|(p, t)| {
            let sink = Vec3::Y * (f32::from(t.sink_mm) / 1000.0);
            p.positions.iter().map(|&v| placing.point(v) - sink).collect()
        })
        .collect();
    let cell = cell_size(&placed);

    for (i, (part, t)) in model.parts.iter().zip(&treatments).enumerate() {
        if t.surface.is_none() && !t.visible {
            continue;
        }
        let points = &placed[i];
        let mut material = &model.materials[part.material];
        let painted;
        if let Some(paint) = paint {
            let [r, g, b] = paint(*t);
            painted = ModelMaterial { color: [r, g, b, 1.0], ..material.clone() };
            material = &painted;
        }
        let base = c.positions.len() as u32;
        let mut used = false;
        for tri in &part.triangles {
            let [a, b, d] = tri.map(|v| points[v as usize]);
            if !(a.is_finite() && b.is_finite() && d.is_finite()) {
                dropped.not_finite += 1;
                continue;
            }
            if [a, b, d].iter().any(|v| v.abs().max_element() > MAX_COORDINATE) {
                dropped.too_far += 1;
                continue;
            }
            let normal = (b - a).cross(d - a);
            if normal.length() < MIN_DOUBLE_AREA {
                dropped.flat += 1;
                continue;
            }
            if t.visible {
                let key = ((a + b + d) / 3.0 / cell).floor().as_ivec3().to_array();
                draw.entry((part.material, key)).or_default().add(i, part, points, *tri, normal, material, placing.turn);
            }
            let Some(surface) = t.surface.filter(|_| physics) else { continue };
            let slope = normal.normalize().y;
            if slope.abs() > 0.5 {
                floors += 1;
                facing_down += usize::from(slope < 0.0 && t.sides == Sides::File && !material.double_sided);
            }
            let flip = t.sides == Sides::Up && slope < 0.0;
            let front = if flip { [tri[0], tri[2], tri[1]] } else { *tri };
            let both = t.sides == Sides::Both || (t.sides == Sides::File && material.double_sided);
            for face in [Some(front), both.then_some([front[0], front[2], front[1]])].into_iter().flatten() {
                if !seen.insert(face_key(face.map(|v| points[v as usize]))) {
                    dropped.double += 1;
                    continue;
                }
                if c.triangles.len() >= MAX_COLLISION_TRIANGLES {
                    return Err(format!(
                        "more than {MAX_COLLISION_TRIANGLES} triangles to drive on: declare objects the car never reaches as `scenery`"
                    ));
                }
                c.triangles.push(face.map(|v| base + v));
                c.surfaces.push(surface.0);
                used = true;
                c.lowest = c.lowest.min(a.y).min(b.y).min(d.y);
            }
        }
        if used {
            // Points no kept triangle uses may be anything, also NaN: the physics refuses those.
            c.positions.extend(points.iter().map(|p| if p.is_finite() && p.abs().max_element() <= MAX_COORDINATE { p.to_array() } else { [0.0; 3] }));
        }
    }
    drop(seen);
    for (n, what) in [
        (dropped.not_finite, "with unusable coordinates"),
        (dropped.too_far, "farther than 8 km from the origin (check `scale` and `offset`)"),
        (dropped.flat, "without area"),
        (dropped.double, "that lie exactly on another one"),
    ] {
        if n > 0 {
            warnings.push(format!("{n} triangles {what} left out"));
        }
    }
    if facing_down * 4 > floors {
        warnings.push(format!("{facing_down} of {floors} level triangles face down and do not carry the car: try `up` or `both` in the rules"));
    }
    if physics && c.triangles.is_empty() {
        return Err("the model has no triangle the car can touch (check `scale` and the material rules)".into());
    }
    chunk(&mut c);

    let visual = visual(draw, model, paint.is_some());
    Ok((c, visual))
}

/// The corners as bit patterns, turned so the smallest comes first; the order around the face stays.
fn face_key(p: [Vec3; 3]) -> [[u32; 3]; 3] {
    // `+ 0.0` turns -0.0 into 0.0.
    let k = p.map(|v| (v + 0.0).to_array().map(f32::to_bits));
    let first = (0..3).min_by_key(|&i| k[i]).unwrap_or(0);
    [k[first], k[(first + 1) % 3], k[(first + 2) % 3]]
}

fn cell_size(placed: &[Vec<Vec3>]) -> f32 {
    let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for p in placed.iter().flatten().filter(|p| p.is_finite() && p.abs().max_element() <= MAX_COORDINATE) {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    let size = (hi - lo).max_element();
    match size {
        // In one piece, wherever its origin is: everything is in cell 0.
        s if s <= CELL_M => f32::INFINITY,
        s if s.is_finite() => (s / MAX_CELLS_PER_SIDE).max(CELL_M),
        _ => CELL_M,
    }
}

/// Sorts the triangles into compact groups: halves the longest side of the bounds until a group is small enough.
pub(crate) fn chunk(c: &mut Collision) {
    let centre: Vec<Vec3> =
        c.triangles.iter().map(|t| t.iter().map(|&v| Vec3::from_array(c.positions[v as usize])).sum::<Vec3>() / 3.0).collect();
    let mut order: Vec<u32> = (0..c.triangles.len() as u32).collect();
    let mut ends = Vec::new();
    let mut open = vec![(0, order.len())];
    while let Some((begin, end)) = open.pop() {
        if end - begin <= CHUNK_TRIANGLES {
            ends.push(end as u32);
            continue;
        }
        let group = &mut order[begin..end];
        let (lo, hi) = group.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), &t| {
            (lo.min(centre[t as usize]), hi.max(centre[t as usize]))
        });
        let axis = (hi - lo).max_position();
        let half = group.len() / 2;
        // The index as a tie break keeps the result the same on every machine.
        group.select_nth_unstable_by(half, |&a, &b| {
            centre[a as usize][axis].total_cmp(&centre[b as usize][axis]).then(a.cmp(&b))
        });
        open.push((begin + half, end));
        open.push((begin, begin + half));
    }
    c.triangles = order.iter().map(|&t| c.triangles[t as usize]).collect();
    c.surfaces = order.iter().map(|&t| c.surfaces[t as usize]).collect();
    c.chunk_ends = ends;
}

/// Triangles of one material in one cell.
#[derive(Default)]
struct Drawn {
    mesh: Mesh,
    /// Part, vertex and, without stored normals, the triangle.
    index: HashMap<(usize, u32, usize), u32>,
}

impl Drawn {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        part_index: usize,
        part: &crate::model::Part,
        points: &[Vec3],
        tri: [u32; 3],
        normal: Vec3,
        material: &ModelMaterial,
        turn: Quat,
    ) {
        let flat = if part.normals.is_empty() { self.mesh.indices.len() + 1 } else { 0 };
        let corners = tri.map(|v| {
            *self.index.entry((part_index, v, flat)).or_insert_with(|| {
                let i = v as usize;
                let stored = part.normals.get(i).map(|n| turn * Vec3::from_array(*n)).filter(|n| n.is_finite() && *n != Vec3::ZERO);
                let colour = part.colors.get(i).copied().unwrap_or([1.0; 4]);
                let uv = part.uvs.get(i).copied().filter(|u| u[0].is_finite() && u[1].is_finite()).unwrap_or([0.0; 2]);
                self.mesh.vertices.push(Vertex {
                    position: points[i].to_array(),
                    normal: stored.unwrap_or(normal).normalize_or(Vec3::Y).to_array(),
                    color: std::array::from_fn(|k| {
                        let linear = colour[k] * material.color[k];
                        if k == 3 { linear } else { srgb(linear) }
                    }),
                    // The renderer turns v over (the game's meshes count it from below).
                    uv0: [uv[0], 1.0 - uv[1]],
                });
                self.mesh.vertices.len() as u32 - 1
            })
        });
        self.mesh.indices.extend(corners);
    }
}

fn srgb(linear: f32) -> f32 {
    let x = if linear.is_finite() { linear.clamp(0.0, 1.0) } else { 1.0 };
    if x <= 0.003_130_8 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
}

/// Opaque faces are drawn from their front only; double-sided ones get a second set for the back.
fn add_backs(m: &mut Mesh) {
    let n = m.vertices.len() as u32;
    let backs: Vec<Vertex> = m.vertices.iter().map(|v| Vertex { normal: v.normal.map(|x| -x), ..*v }).collect();
    m.vertices.extend(backs);
    let turned: Vec<u32> = m.indices.chunks_exact(3).flat_map(|t| [t[0] + n, t[2] + n, t[1] + n]).collect();
    m.indices.extend(turned);
}

fn visual(draw: HashMap<(usize, [i32; 3]), Drawn>, model: &Model, plain: bool) -> Visual {
    let mut keys: Vec<_> = draw.keys().copied().collect();
    keys.sort_unstable();
    let mut draw = draw;
    let mut v = Visual::default();
    for m in &model.materials {
        let i = v.materials.len();
        let texture = m.image.filter(|_| !plain).map_or_else(|| WHITE.into(), |t| format!("{TEXTURE_PREFIX}{t}"));
        v.materials.push(Material {
            source_path: format!("{MATERIAL_PREFIX}{i}"),
            bitmap_paths: vec![texture],
            ..Default::default()
        });
    }
    for key in keys {
        let Some(d) = draw.remove(&key) else { continue };
        let mut mesh = d.mesh;
        let m = &model.materials[key.0];
        if m.double_sided && m.alpha == Alpha::Opaque {
            add_backs(&mut mesh);
        }
        v.instances.push(Instance {
            mesh: v.meshes.len() as u32,
            material: key.0 as u32,
            transform: glam::Mat4::IDENTITY.to_cols_array_2d(),
            layer: RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        });
        v.meshes.push(mesh);
    }
    v.model_materials = model.materials.clone();
    if plain {
        v.model_materials.iter_mut().for_each(|m| m.alpha = Alpha::Opaque);
    }
    (v.images, v.image_side) = (model.images.clone(), model.image_side);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Part;

    fn settings(more: &str) -> Settings {
        Settings::parse(&format!("start = 0 0 0 0\nfinish = 0 0 50 0\n{more}")).unwrap()
    }

    /// `n` x `n` squares of 1 m, facing up.
    fn floor(n: u32, material: usize) -> Part {
        let mut p = Part { node: "floor".into(), material, ..Default::default() };
        for z in 0..=n {
            for x in 0..=n {
                p.positions.push([x as f32, 0.0, z as f32]);
            }
        }
        let at = |x, z| z * (n + 1) + x;
        for z in 0..n {
            for x in 0..n {
                p.triangles.push([at(x, z), at(x, z + 1), at(x + 1, z)]);
                p.triangles.push([at(x + 1, z), at(x, z + 1), at(x + 1, z + 1)]);
            }
        }
        p
    }

    fn model(names: &[&str], parts: Vec<Part>) -> Model {
        Model { materials: names.iter().map(|n| ModelMaterial::named(n)).collect(), parts, ..Default::default() }
    }

    fn run(m: Model, more: &str) -> (Collision, Visual, Vec<String>) {
        let mut w = Vec::new();
        let (c, v) = build(&m, &settings(more), &mut w).unwrap();
        check(&c, &v);
        (c, v, w)
    }

    /// What the physics and the renderer rely on.
    fn check(c: &Collision, v: &Visual) {
        assert_eq!(c.triangles.len(), c.surfaces.len());
        assert_eq!(c.chunk_ends.last().copied(), Some(c.triangles.len() as u32));
        let mut begin = 0;
        for &e in &c.chunk_ends {
            assert!(e > begin && (e - begin) as usize <= CHUNK_TRIANGLES);
            begin = e;
        }
        assert!(c.triangles.iter().flatten().all(|&i| (i as usize) < c.positions.len()));
        assert!(c.positions.iter().flatten().all(|x| x.is_finite() && x.abs() <= MAX_COORDINATE));
        for i in &v.instances {
            let m = &v.meshes[i.mesh as usize];
            assert!((i.material as usize) < v.materials.len());
            assert!(m.indices.len() % 3 == 0 && m.indices.iter().all(|&x| (x as usize) < m.vertices.len()));
            assert!(m.vertices.iter().all(|v| v.normal.iter().all(|n| n.is_finite())));
        }
    }

    #[test]
    fn rules_choose_surface_and_visibility() {
        let names = ["asphalt_a", "leaves", "helper", "unknown"];
        let parts = (0..4).map(|m| Part { positions: floor(1, m).positions.iter().map(|p| [p[0], m as f32, p[2]]).collect(), ..floor(1, m) }).collect();
        let (c, v, w) = run(model(&names, parts), "material leaves = scenery\nmaterial helper = dirt hidden\n");
        let mut s = c.surfaces.clone();
        s.sort_unstable();
        assert_eq!(s, [0, 0, 6, 6, 16, 16]);
        assert_eq!(v.instances.iter().map(|i| i.material).collect::<Vec<_>>(), [0, 1, 3]);
        assert!(w.iter().any(|w| w.contains("unknown")), "{w:?}");
        assert_eq!(v.material(&v.materials[1].source_path).unwrap().name, "leaves");
        assert_eq!(v.texture(WHITE).unwrap().unwrap().2.len(), 64);
        assert!(v.texture("Stadium/Media/x.dds").is_none());
        assert!(v.texture("track3d/texture/7").unwrap().is_err());
    }

    #[test]
    fn ground_can_be_lowered_under_the_road() {
        let m = model(&["Road", "Lawn"], vec![floor(2, 0), floor(2, 1)]);
        let (c, v, _) = run(m, "material Road = road\nmaterial Lawn = grass sink 0.05");
        check(&c, &v);
        for (t, s) in c.triangles.iter().zip(&c.surfaces) {
            let y = if Surface(*s) == Surface::GRASS { -0.05 } else { 0.0 };
            assert!(t.iter().all(|&i| (c.positions[i as usize][1] - y).abs() < 1e-6));
        }
        assert!((c.lowest + 0.05).abs() < 1e-6);
    }

    #[test]
    fn broken_triangles_are_left_out() {
        let mut p = floor(2, 0);
        p.positions.extend([[f32::NAN; 3], [1e30, 0.0, 0.0], [0.5, 0.0, 0.0]]);
        let good = p.triangles.len();
        p.triangles.extend([[0, 1, 9], [0, 1, 10], [0, 11, 1], [2, 2, 2], p.triangles[0], [p.triangles[1][1], p.triangles[1][2], p.triangles[1][0]]]);
        let (c, _, w) = run(model(&["road"], vec![p]), "");
        assert_eq!(c.triangles.len(), good);
        assert_eq!(w.len(), 4, "{w:?}");
    }

    #[test]
    fn reversed_faces_are_reported_and_can_be_turned() {
        let mut p = floor(2, 0);
        p.triangles.iter_mut().for_each(|t| t.swap(1, 2));
        let up = |c: &Collision| {
            c.triangles
                .iter()
                .filter(|t| {
                    let [a, b, d] = t.map(|i| Vec3::from_array(c.positions[i as usize]));
                    (b - a).cross(d - a).y > 0.0
                })
                .count()
        };
        let (c, _, w) = run(model(&["road"], vec![p.clone()]), "");
        assert_eq!((up(&c), w.len()), (0, 1));
        let (c, _, w) = run(model(&["road"], vec![p.clone()]), "material road = road up");
        assert_eq!((up(&c), c.triangles.len(), w.len()), (8, 8, 0));
        let (c, _, _) = run(model(&["road"], vec![p]), "material road = road both");
        assert_eq!((up(&c), c.triangles.len()), (8, 16));
    }

    #[test]
    fn odd_scales_and_turned_models() {
        for (scale, k) in [(0.001, 1000.0), (100.0, 0.01), (39.37, 1.0 / 39.37)] {
            let mut p = floor(3, 0);
            // z up, as many tools export it.
            p.positions.iter_mut().for_each(|v| *v = [v[0] * k, -v[2] * k, v[1] * k]);
            let (c, _, w) = run(model(&["road"], vec![p]), &format!("scale = {scale}\nrotate = -90 0 0\noffset = 100 5 0"));
            assert!(w.is_empty(), "{w:?}");
            let hi = c.positions.iter().fold([f32::MIN; 3], |m, p| std::array::from_fn(|i| m[i].max(p[i])));
            assert!((hi[0] - 103.0).abs() < 1e-3 && (hi[1] - 5.0).abs() < 1e-3 && (hi[2] - 3.0).abs() < 1e-3, "{hi:?}");
        }
        let e = build(&model(&["road"], vec![floor(3, 0)]), &settings("scale = 0.0001"), &mut Vec::new()).unwrap_err();
        assert!(e.contains("scale"), "{e}");
        let e = build(&model(&["road"], vec![floor(3, 0)]), &settings("offset = 90000 0 0"), &mut Vec::new()).unwrap_err();
        assert!(e.contains("scale"), "{e}");
    }

    #[test]
    fn large_models_are_cut_into_compact_chunks() {
        let (c, v, _) = run(model(&["road"], vec![floor(300, 0)]), "");
        assert_eq!(c.triangles.len(), 180_000);
        assert!(c.chunk_ends.len() <= 2 * 180_000 / CHUNK_TRIANGLES + 1, "{}", c.chunk_ends.len());
        let mut begin = 0;
        for &e in &c.chunk_ends {
            let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            for i in c.triangles[begin..e as usize].iter().flatten() {
                let p = Vec3::from_array(c.positions[*i as usize]);
                (lo, hi) = (lo.min(p), hi.max(p));
            }
            assert!((hi - lo).max_element() < 30.0, "chunk of {} m", (hi - lo).max_element());
            begin = e as usize;
        }
        assert_eq!(v.meshes.len(), 9, "three 128 m cells per side");
    }

    #[test]
    fn all_triangles_in_one_spot_still_end() {
        // Same centre, different sizes: no axis separates them.
        let mut p = Part::default();
        for i in 0..3000u32 {
            let r = 1.0 + i as f32 * 0.01;
            p.positions.extend([[-r, 0.0, -r], [0.0, 0.0, 2.0 * r], [r, 0.0, -r]]);
            p.triangles.push([i * 3, i * 3 + 1, i * 3 + 2]);
        }
        let (c, _, _) = run(model(&["road"], vec![p]), "");
        assert_eq!(c.triangles.len(), 3000);
    }

    #[test]
    fn too_many_triangles_are_an_error() {
        let e = build(&model(&["road"], vec![floor(710, 0)]), &settings(""), &mut Vec::new()).unwrap_err();
        assert!(e.contains("scenery"), "{e}");
        let (c, v, _) = run(model(&["road", "forest"], vec![floor(10, 0), floor(710, 1)]), "material forest = scenery");
        assert_eq!(c.triangles.len(), 200);
        assert!(v.meshes.len() > 9);
    }

    #[test]
    fn many_materials_keep_their_own_look() {
        let names: Vec<String> = (0..500).map(|i| format!("m{i}")).collect();
        let parts = (0..500).map(|m| Part { positions: floor(1, 0).positions.iter().map(|p| [p[0], m as f32 * 0.1, p[2]]).collect(), ..floor(1, m) }).collect();
        let mut m = model(&names.iter().map(String::as_str).collect::<Vec<_>>(), parts);
        m.materials[7].double_sided = true;
        m.materials[7].color = [0.5, 0.0, 1.0, 1.0];
        let (_, v, _) = run(m, "default = grass");
        assert_eq!(v.instances.len(), 500);
        let seven = &v.meshes[v.instances.iter().find(|i| i.material == 7).unwrap().mesh as usize];
        assert_eq!(seven.indices.len(), 12, "front and back");
        assert!((seven.vertices[0].color[0] - 0.7354).abs() < 1e-3);
    }
}
