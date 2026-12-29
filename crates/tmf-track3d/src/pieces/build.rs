//! Own blocks as triangles for the physics and as meshes for the picture, and where the renderer gets their textures.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use tmf_scene::{Instance, RenderScene};

use super::*;
use crate::mesh::{MATERIAL_PREFIX, MAX_COLLISION_TRIANGLES, TEXTURE_PREFIX, WHITE};
use crate::model::ModelMaterial;

/// Chunks of triangles the physics takes (`fv_add_static_mesh`).
const MAX_CHUNKS: usize = 8192;
/// Triangles of all pieces, and meshes times pieces.
const MAX_DRAWN: usize = 6_000_000;
const MAX_INSTANCES: usize = 20_000;
/// Unpacked pictures of all models of a track.
const MAX_IMAGE_BYTES: u64 = 1 << 30;
/// Model files kept in memory for the next race and for the textures of this one.
const KEPT_BYTES: usize = 256 << 20;
/// Below this double area (square metres) the physics has no plane for a triangle, see `mesh`.
const MIN_DOUBLE_AREA: f32 = 2e-5;

/// Paths of the materials and textures of own blocks.
pub const PREFIX: &str = "opentmf-block/";

static KEPT: Mutex<Vec<Arc<Shape>>> = Mutex::new(Vec::new());

fn kept() -> MutexGuard<'static, Vec<Arc<Shape>>> {
    KEPT.lock().unwrap_or_else(|e| e.into_inner())
}

/// The model read and checked; kept, because every load of a track and every player of a split screen asks again.
pub fn shape(file: &Arc<ModelFile>) -> Result<Arc<Shape>, Refusal> {
    {
        let mut all = kept();
        if let Some(i) = all.iter().position(|s| s.file.id == file.id && *s.file == **file) {
            let s = all.remove(i);
            all.push(s.clone());
            return Ok(s);
        }
    }
    let s = Arc::new(Shape::read(file.clone())?);
    keep(&s);
    Ok(s)
}

fn keep(s: &Arc<Shape>) {
    let mut all = kept();
    all.push(s.clone());
    while all.len() > 1 && all.iter().map(|s| s.weight()).sum::<usize>() > KEPT_BYTES {
        all.remove(0);
    }
}

/// Gives the materials and textures of a model names no other model has.
pub(super) fn rename(v: &mut Visual, id: u128) {
    for m in &mut v.materials {
        for p in [&mut m.source_path].into_iter().chain(&mut m.bitmap_paths) {
            *p = match (p.strip_prefix(MATERIAL_PREFIX), p.strip_prefix(TEXTURE_PREFIX)) {
                (Some(n), _) => format!("{PREFIX}{id:032x}/m/{n}"),
                (_, Some(n)) => format!("{PREFIX}{id:032x}/t/{n}"),
                _ => continue,
            };
        }
    }
}

/// Shape and the rest of a path; `None` for every other path and for a model that is gone.
fn part_of(path: &str, kind: &str) -> Option<(Arc<Shape>, String)> {
    let (id, rest) = path.strip_prefix(PREFIX)?.split_once('/')?;
    let id = u128::from_str_radix(id, 16).ok()?;
    let rest = rest.strip_prefix(kind)?.to_string();
    kept().iter().rev().find(|s| s.file.id == id).map(|s| (s.clone(), rest))
}

/// The model's own material behind a path of a [`tmf_scene::Material`].
pub fn material(path: &str) -> Option<ModelMaterial> {
    let (s, n) = part_of(path, "m/")?;
    s.visual.material(&format!("{MATERIAL_PREFIX}{n}")).cloned()
}

/// Pixels of one of our textures; `None` for every other path.
pub fn texture(path: &str) -> Option<Result<(u32, u32, Vec<u8>), String>> {
    path.strip_prefix(PREFIX)?;
    let Some((s, n)) = part_of(path, "t/") else { return Some(Err("this model is gone".into())) };
    s.visual.texture(&format!("{TEXTURE_PREFIX}{n}"))
}

/// What a race and the picture need of the own blocks of a track.
#[derive(Debug, Default)]
pub struct Built {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Per triangle, `EPlugSurfaceMaterialId`.
    pub surfaces: Vec<u8>,
    /// Exclusive triangle ends, ascending.
    pub chunk_ends: Vec<u32>,
    pub scene: RenderScene,
    /// Per mesh of the scene, empty for models of their own.
    pub uv1: Vec<Option<Vec<[f32; 2]>>>,
    pub uv_sets: Vec<Vec<Vec<[f32; 2]>>>,
}

/// `p` turned, scaled and moved. Written out in one fixed order: the physics of every machine has to see the same bits.
struct Exact {
    m: [[f32; 3]; 3],
    at: [f32; 3],
}

impl Exact {
    fn of(p: &Pose) -> Exact {
        let [x, y, z, w] = p.rotation.to_array();
        let s = p.scale;
        let m = [
            [(1.0 - 2.0 * (y * y + z * z)) * s, (2.0 * (x * y - w * z)) * s, (2.0 * (x * z + w * y)) * s],
            [(2.0 * (x * y + w * z)) * s, (1.0 - 2.0 * (x * x + z * z)) * s, (2.0 * (y * z - w * x)) * s],
            [(2.0 * (x * z - w * y)) * s, (2.0 * (y * z + w * x)) * s, (1.0 - 2.0 * (x * x + y * y)) * s],
        ];
        Exact { m, at: p.position.to_array() }
    }

    fn point(&self, p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| ((self.m[i][0] * p[0] + self.m[i][1] * p[1]) + self.m[i][2] * p[2]) + self.at[i])
    }
}

fn double_area(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    let (u, v): ([f32; 3], [f32; 3]) = (std::array::from_fn(|i| b[i] - a[i]), std::array::from_fn(|i| c[i] - a[i]));
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
}

impl Built {
    fn add_solid(&mut self, c: &Collision, pose: &Pose) -> Result<(), Refusal> {
        if self.triangles.len() + c.triangles.len() > MAX_COLLISION_TRIANGLES || self.chunk_ends.len() + c.chunk_ends.len() > MAX_CHUNKS {
            return Err(Refusal::new(TOO_MUCH_TO_HIT));
        }
        let (to, base) = (Exact::of(pose), self.positions.len() as u32);
        let points: Vec<[f32; 3]> = c.positions.iter().map(|p| to.point(*p)).collect();
        let near = |p: &[f32; 3]| p.iter().all(|v| v.is_finite() && v.abs() <= mesh::MAX_COORDINATE);
        let mut begin = 0;
        for &end in &c.chunk_ends {
            for k in begin..end as usize {
                let t = c.triangles[k];
                let [a, b, d] = t.map(|i| points[i as usize]);
                if [a, b, d].iter().all(near) && double_area(a, b, d) >= MIN_DOUBLE_AREA {
                    self.triangles.push(t.map(|i| i + base));
                    self.surfaces.push(c.surfaces[k]);
                }
            }
            begin = end as usize;
            if self.chunk_ends.last().map_or(0, |e| *e as usize) < self.triangles.len() {
                self.chunk_ends.push(self.triangles.len() as u32);
            }
        }
        // Points no triangle uses may be anything, but the physics looks at all of them.
        self.positions.extend(points.into_iter().map(|p| if near(&p) { p } else { [0.0; 3] }));
        Ok(())
    }
}

/// The shapes of the models, in their order.
pub fn shapes(p: &Pieces) -> Result<Vec<Arc<Shape>>, Refusal> {
    let bored = p.models.iter().filter_map(|m| m.bore()).flat_map(|b| b.blocks).map(|b| b.0);
    read_blocks(p.models.iter().filter_map(|m| m.block()).chain(bored).map(|b| Arc::new(ModelFile::of_block(&b))).collect())?;
    let mut work = 0;
    let all = p.models.iter().map(|m| {
        let s = shape(m)?;
        work += s.work;
        if work > tunnel::MAX_WORK { Err(Refusal::new(TOO_MUCH_TO_DIG)) } else { Ok(s) }
    });
    all.collect()
}

/// Blocks of the game that are not yet known, all in one go.
pub(super) fn read_blocks(mut new: Vec<Arc<ModelFile>>) -> Result<(), Refusal> {
    new.sort_by_key(|m| m.id);
    new.dedup_by_key(|m| m.id);
    new.retain(|m| !kept().iter().any(|s| s.file.id == m.id));
    if new.len() > 1 {
        Shape::of_blocks(&new)?.into_iter().for_each(|s| keep(&Arc::new(s)));
    }
    Ok(())
}

/// Whether so much can be drawn and driven on; the editor asks before it places one more.
pub fn check(p: &Pieces, shapes: &[Arc<Shape>]) -> Result<(), Refusal> {
    if p.list.len() > MAX_PIECES {
        return Err(Refusal::with(TOO_MANY_PIECES, MAX_PIECES));
    }
    let of = |i: &Piece| &shapes[i.model];
    let drawn: usize = p.list.iter().map(|i| of(i).triangles).sum();
    let instances: usize = p.list.iter().map(|i| of(i).visual.instances.len()).sum();
    let images: u64 = shapes.iter().map(|s| s.visual.image_bytes()).sum();
    if drawn > MAX_DRAWN || instances > MAX_INSTANCES || images > MAX_IMAGE_BYTES {
        return Err(Refusal::new(TOO_MUCH_TO_DRAW));
    }
    let hit: usize = p.list.iter().filter(|i| i.ground != Ground::Scenery).map(|i| of(i).triangles).sum();
    if hit > MAX_COLLISION_TRIANGLES { Err(Refusal::new(TOO_MUCH_TO_HIT)) } else { Ok(()) }
}

pub fn build(p: &Pieces) -> Result<Built, Refusal> {
    let p = &p.used();
    let shapes = shapes(p)?;
    check(p, &shapes)?;
    let mut out = Built::default();
    // First mesh and material of each model.
    let mut first = Vec::new();
    for s in &shapes {
        first.push((out.scene.meshes.len() as u32, out.scene.materials.len() as u32));
        out.scene.meshes.extend(s.visual.meshes.iter().cloned());
        out.scene.materials.extend(s.visual.materials.iter().cloned());
        let sets = s.of_game.as_ref().map(|g| (g.uv1.clone(), g.uv_sets.clone()));
        let (uv1, uv_sets) = sets.unwrap_or_else(|| (vec![None; s.visual.meshes.len()], vec![Vec::new(); s.visual.meshes.len()]));
        out.uv1.extend(uv1);
        out.uv_sets.extend(uv_sets);
    }
    // Blocks of the game keep their materials; this one, which nothing uses, still tells that own blocks stand here.
    if !p.is_empty() {
        out.scene.materials.push(tmf_scene::Material { source_path: PREFIX.into(), ..Default::default() });
    }
    let mut solids: HashMap<(usize, Ground), Collision> = HashMap::new();
    for i in &p.list {
        let (s, (mesh, material)) = (&shapes[i.model], first[i.model]);
        let transform = i.pose.matrix().to_cols_array_2d();
        out.scene.instances.extend(s.visual.instances.iter().map(|v| Instance { mesh: v.mesh + mesh, material: v.material + material, transform, ..*v }));
        if i.ground != Ground::Scenery {
            out.add_solid(solids.entry((i.model, i.ground)).or_insert_with(|| s.collision(i.ground)), &i.pose)?;
        }
    }
    debug_assert!(shapes.iter().flat_map(|s| &s.visual.materials).all(|m| m.bitmap_paths.iter().all(|p| p != WHITE)));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pieces::tests::{block, block_model, file};

    fn at(x: f32, angles: [f32; 3], scale: f32) -> Pose {
        Pose { position: Vec3::new(x, 10.0, 0.0), rotation: from_angles(angles), scale }
    }

    #[test]
    fn what_is_hit_lies_where_it_is_drawn() {
        let models = vec![file("ramp", block("road", [0.0; 3], [8.0, 2.0, 16.0])), file("post", block("metal", [0.0; 3], [1.0, 4.0, 1.0]))];
        let list = vec![
            Piece { model: 0, pose: at(0.0, [30.0, -20.0, 5.0], 1.5), ground: Ground::Named },
            Piece { model: 1, pose: at(50.0, [0.0; 3], 1.0), ground: Ground::All(Surface::DIRT) },
            Piece { model: 0, pose: at(100.0, [90.0, 0.0, 0.0], 0.5), ground: Ground::Scenery },
        ];
        let b = build(&Pieces { models, list }).unwrap();
        assert_eq!((b.triangles.len(), b.scene.instances.len(), b.scene.meshes.len()), (24, 3, 2));
        assert_eq!(b.chunk_ends, [12, 24]);
        assert_eq!((b.surfaces[0], b.surfaces[12]), (Surface::ASPHALT.0, Surface::DIRT.0));
        // Every corner that is hit is one that is drawn.
        for (n, t) in b.triangles.iter().enumerate() {
            let i = &b.scene.instances[n / 12];
            let m = Mat4::from_cols_array_2d(&i.transform);
            let drawn: Vec<Vec3> = b.scene.meshes[i.mesh as usize].vertices.iter().map(|v| m.transform_point3(Vec3::from_array(v.position))).collect();
            for c in t.map(|k| Vec3::from_array(b.positions[k as usize])) {
                assert!(drawn.iter().any(|d| d.distance(c) < 1e-4), "{c}");
            }
        }
        let lowest = b.positions[8..].iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        assert!((0.0..=10.0).contains(&lowest));
    }

    #[test]
    fn a_model_nothing_stands_for_is_not_built() {
        let models = vec![file("a", block("road", [0.0; 3], [1.0; 3])), file("b", block("wood", [0.0; 3], [2.0; 3])), file("broken", b"no glb".to_vec())];
        let b = build(&Pieces { models, list: vec![Piece { model: 1, pose: Pose::default(), ground: Ground::Named }] }).unwrap();
        assert_eq!((b.scene.meshes.len(), b.scene.instances.len(), b.triangles.len()), (1, 1, 12));
    }

    #[test]
    fn textures_are_found_by_their_model() {
        let mut m = block_model("sign", [0.0; 3], [3.0; 3]);
        m.images = vec![crate::model::ImageData::Rgba { width: 2, height: 1, pixels: vec![9; 8] }];
        m.materials[0].image = Some(0);
        let models = vec![file("sign", crate::glb_write::write(&m).unwrap()), file("plain", block("road", [0.0; 3], [2.0; 3]))];
        let list = (0..2).map(|model| Piece { model, pose: Pose::default(), ground: Ground::Named }).collect();
        let b = build(&Pieces { models, list }).unwrap();
        let used: Vec<_> = b.scene.instances.iter().map(|i| &b.scene.materials[i.material as usize]).collect();
        assert!(used.iter().all(|m| m.source_path.starts_with(PREFIX)));
        assert_eq!((material(&used[0].source_path).unwrap().name, material(&used[1].source_path).unwrap().name), ("sign".into(), "road".into()));
        assert_eq!(texture(&used[0].bitmap_paths[0]).unwrap().unwrap(), (2, 1, vec![9; 8]));
        assert_eq!(texture(&used[1].bitmap_paths[0]).unwrap().unwrap().0, 4, "white");
        assert!(texture("Stadium/x.dds").is_none() && material("track3d/material/0").is_none());
        assert!(texture(&format!("{PREFIX}00/t/0")).unwrap().is_err());
    }

    #[test]
    fn too_much_for_the_physics_or_the_picture_is_refused() {
        let fine = {
            let mut m = block_model("road", [0.0; 3], [4.0; 3]);
            let p = m.parts[0].clone();
            // The same block thousands of times, each a little higher.
            for i in 1..4000 {
                let base = m.parts[0].positions.len() as u32;
                m.parts[0].positions.extend(p.positions.iter().map(|v| [v[0], v[1] + i as f32 * 0.01, v[2]]));
                m.parts[0].triangles.extend(p.triangles.iter().map(|t| t.map(|k| k + base)));
            }
            file("fine", crate::glb_write::write(&m).unwrap())
        };
        let with = |n: usize, ground| Pieces { models: vec![fine.clone()], list: vec![Piece { model: 0, pose: Pose::default(), ground }; n] };
        assert_eq!(build(&with(30, Ground::Named)).unwrap_err().msgid, TOO_MUCH_TO_HIT);
        assert!(build(&with(30, Ground::Scenery)).is_ok());
        assert_eq!(build(&with(200, Ground::Scenery)).unwrap_err().msgid, TOO_MUCH_TO_DRAW);
    }

    #[test]
    fn shrunk_to_nothing_leaves_no_empty_chunk() {
        let p = Pieces {
            models: vec![file("s", block("road", [0.0; 3], [0.4, 0.01, 0.4]))],
            list: vec![Piece { model: 0, pose: Pose { scale: 0.01, ..Default::default() }, ground: Ground::Named }],
        };
        let b = build(&p).unwrap();
        assert!(b.triangles.is_empty() && b.chunk_ends.is_empty() && b.scene.instances.len() == 1);
    }
}
