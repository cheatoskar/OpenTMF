//! The game's own blocks as models for own blocks: a track names them, and their shape is read from the game here on every
//! machine. The physics loads a small track with the blocks far from each other; what it has more than the empty track is
//! theirs, in the picture and to the touch. Nothing of it is ever written to a file.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use glam::{Mat4, Vec3};
use tmf_editor::catalog::{BlockCatalog, Grid, WaypointType};
use tmf_editor::challenge::{Block, Dir, flags};
use tmf_editor::map::Map;
use tmf_physics::ForeverSimulation;
use tmf_scene::{Instance, Material, Mesh, Mode, RenderScene, RenderSceneExtras, Simulation};

use super::tunnel::{MAX_WORK, Place, Tube, Way};
use super::{DAMAGED, GameBlock, MAX_MODEL_TRIANGLES, NO_BLOCK, NOT_READABLE, Pose, Refusal, TOO_MANY_TRIANGLES, TOO_MUCH_TO_DIG, cut};
use crate::mesh::{self, Collision};

/// Cells between two blocks; none is that long.
const APART: i32 = 10;
/// Levels an air block stands above the ground.
const RAISED: i32 = 6;

/// A block of the game about the middle of its cells and the floor of the lowest.
#[derive(Clone, Debug, Default)]
pub struct Probed {
    pub meshes: Vec<Mesh>,
    pub materials: Vec<Material>,
    pub instances: Vec<Instance>,
    /// Per mesh, as [`RenderSceneExtras`] has them.
    pub uv1: Vec<Option<Vec<[f32; 2]>>>,
    pub uv_sets: Vec<Vec<Vec<[f32; 2]>>>,
    pub solid: Collision,
    /// Lowest corner of its cells.
    pub corner: Vec3,
    /// Height of the open ground if the block stands on it.
    pub lawn: Option<f32>,
    /// For its tunnels, see [`MAX_WORK`].
    pub work: usize,
}

/// So far (m) the picture of a block's own floor lies above the open ground. A block of the track takes the ground under
/// it away, one that stands freely does not, and two faces in one place flicker.
pub(super) const ABOVE_LAWN: f32 = 0.015;

impl Probed {
    /// Lifts what is seen at the height of the ground; mesh, vertex and height of what it moved.
    pub(super) fn lift(&mut self) -> Vec<(u32, u32, f32)> {
        let Some(lawn) = self.lawn else { return Vec::new() };
        let mut out = Vec::new();
        for (n, m) in self.meshes.iter_mut().enumerate() {
            for (k, v) in m.vertices.iter_mut().enumerate().filter(|(_, v)| (v.position[1] - lawn).abs() < 1e-3) {
                out.push((n as u32, k as u32, v.position[1]));
                v.position[1] += ABOVE_LAWN;
            }
        }
        out
    }

    /// Takes the inside of a tunnel away; `at`: where this stands seen from the tunnel. `false`: they do not meet.
    pub(super) fn cut(&mut self, way: &Way, at: &Pose) -> Result<bool, Refusal> {
        let tube = Tube::of(way).ok_or(Refusal::with(DAMAGED, "tunnel"))?;
        self.work += tube.work(self.solid.triangles.len() + self.meshes.iter().map(|m| m.indices.len() / 3).sum::<usize>());
        if self.work > MAX_WORK {
            return Err(Refusal::new(TOO_MUCH_TO_DIG));
        }
        let place = Place::of(at);
        let (local, outside) = (|p| place.point(p), |t| tube.outside(t));
        let mut any = cut::cut_solid(&mut self.solid, local, outside);
        for (m, sets) in self.meshes.iter_mut().zip(self.uv1.iter_mut().zip(&mut self.uv_sets)) {
            any |= cut::cut_mesh(m, sets, local, outside).gone > 1e-6;
        }
        let most = self.solid.triangles.len().max(self.meshes.iter().map(|m| m.indices.len() / 3).sum());
        if most > MAX_MODEL_TRIANGLES * 2 { Err(Refusal::with(TOO_MANY_TRIANGLES, MAX_MODEL_TRIANGLES * 2)) } else { Ok(any) }
    }
}

static PACKS: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Where the game is; needed before a track with blocks of the game is read.
pub fn set_packs(dir: &Path) {
    *PACKS.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir.to_path_buf());
}

type Corners = [[f32; 3]; 3];

fn bits(t: &Corners) -> [[u32; 3]; 3] {
    t.map(|c| c.map(f32::to_bits))
}

/// The same instance in two loads: numbers of meshes differ.
fn instance_key(s: &RenderScene, i: &Instance) -> u64 {
    let mut h = DefaultHasher::new();
    if let Some(m) = s.meshes.get(i.mesh as usize) {
        (m.vertices.len(), m.indices.len()).hash(&mut h);
        m.vertices.iter().step_by((m.vertices.len() / 8).max(1)).for_each(|v| v.position.map(f32::to_bits).hash(&mut h));
    }
    s.materials.get(i.material as usize).map(|m| &m.source_path).hash(&mut h);
    i.transform.iter().flatten().for_each(|f| f.to_bits().hash(&mut h));
    h.finish()
}

struct Loaded {
    scene: RenderScene,
    extras: RenderSceneExtras,
    triangles: Vec<(Corners, u8)>,
}

fn load(packs: &Path, env: &str, blocks: &[Block]) -> Result<Loaded, String> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let mut m = Map::new(env, "Day", "OwnBlocksProbe", "opentmf");
    m.challenge.blocks.extend(blocks.iter().cloned());
    let bytes = m.to_bytes().map_err(|e| e.to_string())?;
    let name = format!("opentmf-probe-{}-{}.Challenge.Gbx", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    let sim = ForeverSimulation::open(packs, &path, Mode::Live);
    let _ = std::fs::remove_file(&path);
    let sim = sim.map_err(|e| e.to_string())?;
    let triangles = sim.collision_triangles().map_err(|e| e.to_string())?;
    Ok(Loaded {
        scene: sim.render_scene().map_err(|e| e.to_string())?,
        extras: sim.render_scene_extras().ok().flatten().unwrap_or_default(),
        triangles: triangles.into_iter().map(|t| (t.corners, t.surface as u8)).collect(),
    })
}

/// The empty track of an environment.
struct Empty {
    start: Block,
    ground_y: i32,
    instances: HashSet<u64>,
    triangles: HashSet<[[u32; 3]; 3]>,
    /// The open ground above the floor of its cells.
    lawn: Option<f32>,
}

/// The height most of what is level between these two has.
fn widest_level(triangles: &[(Corners, u8)], between: std::ops::RangeInclusive<f32>) -> Option<f32> {
    let mut by: HashMap<i32, (f64, f32)> = HashMap::new();
    for (t, _) in triangles {
        let [a, b, c] = t.map(Vec3::from_array);
        let n = (b - a).cross(c - a);
        if between.contains(&a.y) && n.y.abs() > 0.999 * n.length() {
            let e = by.entry((a.y * 100.0).round() as i32).or_insert((0.0, a.y));
            e.0 += f64::from(n.length());
        }
    }
    by.into_values().max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1))).map(|e| e.1)
}

fn ground_y(env: &str) -> i32 {
    match env {
        "Bay" | "Island" => 5,
        "Alpine" | "Coast" | "Rally" | "Speed" => 4,
        _ => 1,
    }
}

fn empty(packs: &Path, env: &str) -> Result<Arc<Empty>, String> {
    static KNOWN: Mutex<Vec<(PathBuf, String, Arc<Empty>)>> = Mutex::new(Vec::new());
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = known.iter().find(|k| k.0 == packs && k.1 == env) {
        return Ok(k.2.clone());
    }
    let (grid, y) = (Grid::for_environment(env), ground_y(env));
    let name = if env == "Stadium" {
        "StadiumRoadMainStartLine".to_string()
    } else {
        // A track without a start does not load.
        let set = tmf_pak::PackSet::open(packs).map_err(|e| e.to_string())?;
        let cat = BlockCatalog::load(&set, Some(env)).map_err(|e| e.to_string())?;
        cat.blocks.values().find(|i| i.waypoint == WaypointType::Start && i.has_ground()).map(|i| i.name.clone()).ok_or("no start block")?
    };
    let corner = [(grid.size[0] - 1) as u8, y as u8, (grid.size[2] - 1) as u8];
    let start = Block::new(&name, corner, Dir::North, flags::GROUND);
    let l = load(packs, env, std::slice::from_ref(&start))?;
    let floor = y as f32 * grid.square_height;
    let e = Arc::new(Empty {
        start,
        ground_y: y,
        instances: l.scene.instances.iter().map(|i| instance_key(&l.scene, i)).collect(),
        triangles: l.triangles.iter().map(|t| bits(&t.0)).collect(),
        lawn: widest_level(&l.triangles, floor..=floor + grid.square_height).map(|h| h - floor),
    });
    known.push((packs.to_path_buf(), env.to_string(), e.clone()));
    Ok(e)
}

/// The blocks in their order; one the game does not know is an error.
pub fn blocks(all: &[GameBlock]) -> Result<Vec<Probed>, Refusal> {
    let packs = PACKS.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or_else(|| Refusal::with(NOT_READABLE, "the game is not found"))?;
    let mut out = vec![Probed::default(); all.len()];
    let mut by_env: HashMap<&str, Vec<usize>> = HashMap::new();
    for (n, b) in all.iter().enumerate() {
        by_env.entry(&b.environment).or_default().push(n);
    }
    for (env, numbers) in by_env {
        let grid = Grid::for_environment(env);
        let side = |axis: usize| ((grid.size[axis] as i32 - 5) / APART).max(1);
        for some in numbers.chunks((side(0) * side(2)) as usize) {
            let found = batch(&packs, env, &grid, side(0), &some.iter().map(|n| &all[*n]).collect::<Vec<_>>())?;
            for (n, p) in some.iter().zip(found) {
                out[*n] = p;
            }
        }
    }
    Ok(out)
}

fn batch(packs: &Path, env: &str, grid: &Grid, per_row: i32, all: &[&GameBlock]) -> Result<Vec<Probed>, Refusal> {
    let broken = |e: String| Refusal::with(NOT_READABLE, e);
    let empty = empty(packs, env).map_err(broken)?;
    let cell = |n: usize, b: &GameBlock| [1 + n as i32 % per_row * APART, empty.ground_y + if b.ground { 0 } else { RAISED }, 1 + n as i32 / per_row * APART];
    let mut placed = vec![empty.start.clone()];
    placed.extend(all.iter().enumerate().map(|(n, b)| {
        Block::new(&b.name, cell(n, b).map(|c| c as u8), Dir::North, b.variant | if b.ground { flags::GROUND } else { 0 })
    }));
    let l = load(packs, env, &placed).map_err(broken)?;
    // Which block a point belongs to: half the way to the next one counts.
    let slot = |p: Vec3| {
        let at = |v: f32| ((v / grid.square_size - 1.0 + (APART - 6) as f32 * 0.5) / APART as f32).floor() as i32;
        let (x, z) = (at(p.x), at(p.z));
        (x >= 0 && z >= 0 && x < per_row).then(|| (z * per_row + x) as usize).filter(|n| *n < all.len())
    };
    let origin = |n: usize| {
        let c = cell(n, all[n]);
        Vec3::new(c[0] as f32 * grid.square_size, c[1] as f32 * grid.square_height, c[2] as f32 * grid.square_size)
    };
    let mut triangles: Vec<Vec<(Corners, u8)>> = vec![Vec::new(); all.len()];
    for (t, surface) in l.triangles.iter().filter(|(t, _)| !empty.triangles.contains(&bits(t))) {
        if let Some(n) = slot(t.iter().map(|c| Vec3::from_array(*c)).sum::<Vec3>() / 3.0) {
            triangles[n].push((*t, *surface));
        }
    }
    let mut instances: Vec<Vec<&Instance>> = vec![Vec::new(); all.len()];
    for i in l.scene.instances.iter().filter(|i| i.visible && i.lod_level == 0 && !empty.instances.contains(&instance_key(&l.scene, i))) {
        let Some(m) = l.scene.meshes.get(i.mesh as usize) else { continue };
        let to = Mat4::from_cols_array_2d(&i.transform);
        let (lo, hi) = m.vertices.iter().map(|v| to.transform_point3(Vec3::from_array(v.position))).fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
        if let Some(n) = slot((lo + hi) * 0.5).filter(|_| lo.is_finite()) {
            instances[n].push(i);
        }
    }
    let shape = |n: usize| -> Result<Probed, Refusal> {
        if instances[n].is_empty() && triangles[n].is_empty() {
            return Err(Refusal::with(NO_BLOCK, &all[n].name));
        }
        let from = origin(n);
        // Whole cells as far as something of it is hit, or seen if nothing is.
        let far = triangles[n].iter().flat_map(|t| t.0).map(|c| Vec3::from_array(c) - from).fold(Vec3::ZERO, Vec3::max);
        let cells = |v: f32| (v / grid.square_size - 0.05).ceil().max(1.0) * grid.square_size * 0.5;
        let middle = from + Vec3::new(cells(far.x), 0.0, cells(far.z));
        let mut p = Probed { corner: from - middle, lawn: empty.lawn, ..Probed::default() };
        let mut materials = HashMap::new();
        for i in &instances[n] {
            // Every part lies in the block's own space, like the parts of a model.
            let (k, to) = (i.mesh as usize, Mat4::from_translation(-middle) * Mat4::from_cols_array_2d(&i.transform));
            let mut m = l.scene.meshes[k].clone();
            for v in &mut m.vertices {
                v.position = to.transform_point3(Vec3::from_array(v.position)).to_array();
                v.normal = to.transform_vector3(Vec3::from_array(v.normal)).normalize_or_zero().to_array();
            }
            p.meshes.push(m);
            p.uv1.push(l.extras.mesh_uv1.get(k).cloned().flatten());
            p.uv_sets.push(l.extras.mesh_uv_sets.get(k).cloned().unwrap_or_default());
            let material = *materials.entry(i.material).or_insert_with(|| {
                p.materials.push(l.scene.materials.get(i.material as usize).cloned().unwrap_or_default());
                p.materials.len() as u32 - 1
            });
            p.instances.push(Instance { mesh: p.meshes.len() as u32 - 1, material, transform: Mat4::IDENTITY.to_cols_array_2d(), ..**i });
        }
        let mut points: HashMap<[u32; 3], u32> = HashMap::new();
        let c = &mut p.solid;
        for (t, surface) in &triangles[n] {
            let t = t.map(|v| {
                let v: [f32; 3] = std::array::from_fn(|k| v[k] - middle[k]);
                *points.entry(v.map(f32::to_bits)).or_insert_with(|| {
                    c.positions.push(v);
                    c.positions.len() as u32 - 1
                })
            });
            c.triangles.push(t);
            c.surfaces.push(*surface);
        }
        c.lowest = c.positions.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
        if !c.triangles.is_empty() {
            mesh::chunk(c);
        }
        Ok(p)
    };
    (0..all.len()).map(shape).collect()
}
