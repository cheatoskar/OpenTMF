//! Block mesh cache: the render instances of every block (name, variant, ground/air), in the
//! block's own frame, so the editor composes the map locally after each edit instead of
//! reloading it in ForeverValidator (about 2 s per load).
//!
//! The meshes come from ForeverValidator itself: a worker builds probe maps with many blocks on
//! separate cells, loads each once and assigns every instance that the empty map does not have
//! (the baseline) to the block whose cells contain it. Results are kept in memory and in
//! `<cache dir>/editor/blockmeshes-<env>.bin`.
//!
//! Frame: `local = inverse(T(cell origin)) * world` for direction North. Other directions turn
//! the footprint like `tmf_editor::map::placed_units`: one step maps +X to +Z, then the turned
//! footprint is moved back to its minimum corner (checked against FV in the tests).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use glam::{Mat4, Vec3};
use tmf_editor::catalog::{BlockCatalog, Grid, WaypointType};
use tmf_editor::challenge::{Block, Dir, flags};
use tmf_editor::map::Map;
use tmf_scene::{Material, Mesh, RenderScene, RenderSceneExtras, Vertex};

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    pub name: String,
    pub variant: u32,
    pub ground: bool,
}

impl Key {
    pub fn of(b: &Block) -> Key {
        Key { name: b.name.clone(), variant: b.variant(), ground: b.is_ground() }
    }

    fn block(&self, pos: [u8; 3]) -> Block {
        Block::new(&self.name, pos, Dir::North, self.variant | if self.ground { flags::GROUND } else { 0 })
    }
}

#[derive(Clone, Debug)]
pub struct Part {
    pub mesh: Arc<Mesh>,
    pub material: Arc<Material>,
    pub local: Mat4,
}

#[derive(Clone, Debug, Default)]
pub struct BlockModel {
    pub parts: Vec<Part>,
    /// Empty-map instances (terrain) the block removes: vertex count and local centre.
    pub removed: Vec<(u32, Vec3)>,
}

/// Matches an instance by vertex count and centre on a quarter-metre grid.
pub fn removal_key(verts: u32, center: Vec3) -> (u32, [i32; 3]) {
    (verts, (center * 4.0).round().as_ivec3().to_array())
}

/// The empty map's instances, to tell block instances from the stadium and terrain.
struct Baseline {
    keys: HashSet<u64>,
    /// Key, vertex count and centre per instance.
    items: Vec<(u64, u32, Vec3)>,
}

impl Baseline {
    fn of(s: &RenderScene) -> Baseline {
        let mut items = Vec::new();
        for i in &s.instances {
            let Some(m) = s.meshes.get(i.mesh as usize) else { continue };
            if let Some(c) = mesh_center(m, &Mat4::from_cols_array_2d(&i.transform)) {
                items.push((instance_key(s, i), m.vertices.len() as u32, c));
            }
        }
        Baseline { keys: items.iter().map(|x| x.0).collect(), items }
    }
}

/// Rotation + offset that turns a block of `size` cells (direction North) into direction `dir`,
/// keeping its minimum corner at the origin.
pub fn dir_transform(size: [i32; 3], dir: Dir, grid: &Grid) -> Mat4 {
    let quarter = dir as u8 as f32;
    // One direction step maps +X to +Z: a rotation about Y by -90 degrees.
    let rot = Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2 * quarter);
    let (sx, sz) = (size[0] as f32 * grid.square_size, size[2] as f32 * grid.square_size);
    let corners = [Vec3::ZERO, Vec3::new(sx, 0.0, 0.0), Vec3::new(0.0, 0.0, sz), Vec3::new(sx, 0.0, sz)];
    let mut min = Vec3::splat(f32::MAX);
    for c in corners {
        min = min.min(rot.transform_point3(c));
    }
    Mat4::from_translation(Vec3::new(-min.x, 0.0, -min.z)) * rot
}

/// World transform of a placed block's parts: `world = block_transform * part.local`.
pub fn block_transform(cat: &BlockCatalog, b: &Block, grid: &Grid) -> Option<Mat4> {
    let info = cat.get(&b.name)?;
    let size = info.size(b.is_ground());
    let origin = Vec3::new(
        f32::from(b.pos[0]) * grid.square_size,
        f32::from(b.pos[1]) * grid.square_height,
        f32::from(b.pos[2]) * grid.square_size,
    );
    Some(Mat4::from_translation(origin) * dir_transform(size, b.dir, grid))
}

pub enum State<'a> {
    Ready(&'a Arc<BlockModel>),
    Pending,
    Failed,
}

enum Msg {
    Models(Vec<(Key, BlockModel)>),
    Failed(Vec<Key>, String),
    Decoration(Box<(RenderScene, Option<RenderSceneExtras>)>),
    Log(String),
}

pub struct BlockMeshes {
    models: HashMap<Key, Arc<BlockModel>>,
    pending: HashSet<Key>,
    failed: HashSet<Key>,
    tx: Sender<Vec<Key>>,
    rx: Receiver<Msg>,
    /// Empty map (stadium, terrain), for the editor's static scene.
    pub decoration: Option<Arc<(RenderScene, Option<RenderSceneExtras>)>>,
    cache_file: Option<PathBuf>,
    dirty: bool,
    /// Increases when models arrive (the view re-registers meshes).
    pub generation: u64,
    pub log: Vec<String>,
}

impl BlockMeshes {
    /// Starts the probe worker. Without packs (or the `fv` feature) every block stays pending.
    pub fn start(cat: Arc<BlockCatalog>, environment: &str, packs: Option<PathBuf>) -> BlockMeshes {
        Self::start_on(cat, environment, packs, false)
    }

    /// `open`: the decoration is that of a track on open ground (`Challenge::open_ground`). The blocks are the same.
    pub fn start_on(cat: Arc<BlockCatalog>, environment: &str, packs: Option<PathBuf>, open: bool) -> BlockMeshes {
        let (tx, req_rx) = mpsc::channel::<Vec<Key>>();
        let (res_tx, rx) = mpsc::channel::<Msg>();
        let env = environment.to_string();
        let _ = std::thread::Builder::new().name("editor-blockmeshes".into()).spawn(move || {
            worker(cat, &env, open, packs, req_rx, res_tx);
        });
        let cache_file = tmf_paths::cache_dir().map(|d| d.join("editor").join(format!("blockmeshes-{environment}.bin")));
        let mut s = BlockMeshes {
            models: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            tx,
            rx,
            decoration: None,
            cache_file,
            dirty: false,
            generation: 0,
            log: Vec::new(),
        };
        // A first start has no cache file yet; saving creates the folder.
        if let Some(f) = s.cache_file.clone().filter(|f| f.is_file()) {
            let t0 = std::time::Instant::now();
            match read_cache(&f) {
                Ok(m) => {
                    s.log.push(format!("block mesh cache: {} models in {:.0} ms", m.len(), t0.elapsed().as_secs_f64() * 1e3));
                    s.models = m.into_iter().map(|(k, v)| (k, Arc::new(v))).collect();
                    s.generation += 1;
                }
                Err(e) => s.log.push(format!("block mesh cache not used: {e}")),
            }
        }
        s
    }

    /// The real worker, but nothing read from or written to the disk cache.
    #[cfg(test)]
    pub(crate) fn start_uncached(cat: Arc<BlockCatalog>, environment: &str, packs: Option<PathBuf>) -> BlockMeshes {
        let mut s = Self::start(cat, environment, packs);
        s.models.clear();
        s.cache_file = None;
        s
    }

    /// A cache whose models the test delivers itself.
    #[cfg(test)]
    pub(crate) fn manual() -> (BlockMeshes, Answers) {
        let (tx, requests) = mpsc::channel::<Vec<Key>>();
        let (answers, rx) = mpsc::channel::<Msg>();
        let s = BlockMeshes {
            models: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            tx,
            rx,
            decoration: None,
            cache_file: None,
            dirty: false,
            generation: 0,
            log: Vec::new(),
        };
        (s, Answers { requests, answers })
    }

    pub fn get(&self, k: &Key) -> State<'_> {
        match self.models.get(k) {
            Some(m) => State::Ready(m),
            None if self.failed.contains(k) => State::Failed,
            None => State::Pending,
        }
    }

    /// Track cost like the original: the vertex count of the
    /// placed blocks' models, divided by 100. `None` while a model is still loading.
    pub fn track_cost(&self, blocks: &[Block], keep: impl Fn(&Block) -> bool, count: impl Fn(&Part) -> u64) -> Option<u32> {
        let mut verts = 0u64;
        for b in blocks.iter().filter(|b| keep(b)) {
            match self.get(&Key::of(b)) {
                State::Ready(m) => verts += m.parts.iter().map(&count).sum::<u64>(),
                State::Pending => return None,
                State::Failed => {}
            }
        }
        Some((verts / 100) as u32)
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn models(&self) -> impl Iterator<Item = &Arc<BlockModel>> {
        self.models.values()
    }

    /// Queues the keys that are neither cached, pending nor failed.
    pub fn request(&mut self, keys: impl IntoIterator<Item = Key>) {
        let mut want: Vec<Key> = keys
            .into_iter()
            .filter(|k| !self.models.contains_key(k) && !self.pending.contains(k) && !self.failed.contains(k))
            .collect();
        want.sort();
        want.dedup();
        if want.is_empty() {
            return;
        }
        self.pending.extend(want.iter().cloned());
        let _ = self.tx.send(want);
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Takes worker results; returns `true` if models or the decoration changed.
    pub fn pump(&mut self) -> bool {
        let mut changed = false;
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Models(list) => {
                    for (k, v) in list {
                        self.pending.remove(&k);
                        self.models.insert(k, Arc::new(v));
                    }
                    self.dirty = true;
                    self.generation += 1;
                    changed = true;
                }
                Msg::Failed(keys, e) => {
                    let names: Vec<&str> = keys.iter().take(3).map(|k| k.name.as_str()).collect();
                    self.log.push(format!("probe failed for {} blocks ({names:?}...): {e}", keys.len()));
                    for k in keys {
                        self.pending.remove(&k);
                        self.failed.insert(k);
                    }
                    self.generation += 1;
                    changed = true;
                }
                Msg::Log(l) => self.log.push(l),
                Msg::Decoration(s) => {
                    self.decoration = Some(Arc::new(*s));
                    changed = true;
                }
            }
        }
        if self.dirty && self.pending.is_empty() {
            self.save_cache();
        }
        changed
    }

    fn save_cache(&mut self) {
        self.dirty = false;
        let Some(f) = &self.cache_file else { return };
        if let Err(e) = write_cache(f, &self.models) {
            self.log.push(format!("block mesh cache not written: {e}"));
        }
    }
}

#[cfg(test)]
pub(crate) struct Answers {
    requests: Receiver<Vec<Key>>,
    answers: Sender<Msg>,
}

#[cfg(test)]
impl Answers {
    pub(crate) fn requested(&self) -> Vec<Key> {
        self.requests.try_iter().flatten().collect()
    }

    pub(crate) fn deliver(&self, k: Key, m: Option<BlockModel>) {
        let _ = self.answers.send(match m {
            Some(m) => Msg::Models(vec![(k, m)]),
            None => Msg::Failed(vec![k], "test".into()),
        });
    }
}

// ------------------------------------------------------------------ probe worker

/// Start block of every probe map and of the baseline: the far corner, which no probe slot uses.
pub fn start_cell(grid: &Grid, ground_y: i32) -> [u8; 3] {
    [(grid.size[0] - 1) as u8, ground_y as u8, (grid.size[2] - 1) as u8]
}

/// The probed start itself (it must not sit on `start_cell` to differ from the baseline).
fn start_probe_cell(grid: &Grid, ground_y: i32) -> [u8; 3] {
    [(grid.size[0] - 4) as u8, ground_y as u8, (grid.size[2] - 1) as u8]
}

/// Rows z >= this are reserved for the start blocks.
fn slot_rows(grid: &Grid) -> i32 {
    grid.size[2] as i32 - 3
}

fn worker(cat: Arc<BlockCatalog>, env: &str, open: bool, packs: Option<PathBuf>, rx: Receiver<Vec<Key>>, tx: Sender<Msg>) {
    let Some(packs) = packs else {
        while let Ok(keys) = rx.recv() {
            let _ = tx.send(Msg::Failed(keys, "game packs not found".into()));
        }
        return;
    };
    let start = start_block(&cat);
    let t0 = std::time::Instant::now();
    let (baseline, mut base_extras) = match (&start, probe_scene(&packs, env, open, &[], start.as_ref())) {
        (Some(_), Ok(s)) => s,
        (None, _) => {
            fail_all(&rx, &tx, "catalog has no start block");
            return;
        }
        (_, Err(e)) => {
            fail_all(&rx, &tx, &e);
            return;
        }
    };
    let grid = Grid::for_environment(env);
    let base = Baseline::of(&baseline);
    let mut deco = baseline.clone();
    let gy = crate::state::default_ground_y(env);
    let stays = crate::preview::hide_cells(&mut deco, &[start_cell(&grid, gy).map(i32::from)], &grid);
    if let Some(e) = &mut base_extras {
        let mut k = stays.iter();
        e.instance_corpus.retain(|_| k.next() == Some(&true));
    }
    let _ = tx.send(Msg::Log(format!("decoration: empty map from ForeverValidator in {:.0} ms", t0.elapsed().as_secs_f64() * 1e3)));
    let _ = tx.send(Msg::Decoration(Box::new((deco, base_extras))));

    let mut queue: Vec<Vec<Key>> = Vec::new();
    loop {
        if queue.is_empty() {
            match rx.recv() {
                Ok(k) => queue.push(k),
                Err(_) => return,
            }
        }
        while let Ok(k) = rx.try_recv() {
            queue.push(k);
        }
        // Oldest request first: the map's blocks come before the catalog prefetch.
        let keys = queue.remove(0);
        let mut batches = pack_batches(&cat, &grid, gy, keys, &tx);
        while let Some(batch) = batches.pop() {
            let has_start = batch.iter().any(|(k, _)| cat.get(&k.name).is_some_and(|i| is_start_like(&i.waypoint)));
            let t0 = std::time::Instant::now();
            match probe_batch(&packs, env, open, &cat, &grid, &batch, if has_start { None } else { start.as_ref() }, &base) {
                Ok(models) => {
                    let _ = tx.send(Msg::Log(format!("probed {} blocks in {:.0} ms", models.len(), t0.elapsed().as_secs_f64() * 1e3)));
                    let _ = tx.send(Msg::Models(models));
                }
                // Halve to isolate the block FV refuses; a subset of a packing stays valid.
                Err(_) if batch.len() > 1 => {
                    let mut a = batch;
                    let b = a.split_off(a.len() / 2);
                    batches.push(a);
                    batches.push(b);
                }
                Err(e) => {
                    let _ = tx.send(Msg::Failed(batch.into_iter().map(|(k, _)| k).collect(), e));
                }
            }
        }
    }
}

fn fail_all(rx: &Receiver<Vec<Key>>, tx: &Sender<Msg>, e: &str) {
    while let Ok(keys) = rx.recv() {
        let _ = tx.send(Msg::Failed(keys, e.to_string()));
    }
}

fn is_start_like(w: &WaypointType) -> bool {
    matches!(w, WaypointType::Start | WaypointType::StartFinish)
}

pub(crate) fn start_block(cat: &BlockCatalog) -> Option<Key> {
    let info = cat
        .get("StadiumRoadMainStartLine")
        .or_else(|| cat.blocks.values().find(|i| i.waypoint == WaypointType::Start && i.has_ground()))?;
    Some(Key { name: info.name.clone(), variant: 0, ground: info.has_ground() })
}

/// Height at which a terrain block lies right on the plain ground.
fn terrain_y(cat: &BlockCatalog, name: &str, ground_y: i32) -> i32 {
    let height = tmf_editor::terrain::Terrain::new(cat, ground_y - 1)
        .and_then(|t| t.level_of_flat(name).ok()?)
        .map(|l| l.1 - (ground_y - 1))
        .or_else(|| cat.zones.iter().find(|z| z.block == name).map(|z| z.height));
    ground_y - 1 + height.unwrap_or(0)
}

/// Shelf packing of block footprints (direction North) with one free cell around each.
/// Returns batches of (key, position); keys that cannot be placed at all are reported failed.
fn pack_batches(cat: &BlockCatalog, grid: &Grid, ground_y: i32, keys: Vec<Key>, tx: &Sender<Msg>) -> Vec<Vec<(Key, [u8; 3])>> {
    let (rows, width) = (slot_rows(grid), grid.size[0] as i32);
    let mut batches: Vec<Vec<(Key, [u8; 3])>> = Vec::new();
    let mut cur: Vec<(Key, [u8; 3])> = Vec::new();
    let (mut x, mut z, mut row_depth) = (0i32, 0i32, 0i32);
    let mut bad = Vec::new();
    let mut alone = Vec::new();
    for k in keys {
        let Some(info) = cat.get(&k.name) else {
            bad.push(k);
            continue;
        };
        // A map holds one start: start blocks are probed alone, without the baseline start.
        if is_start_like(&info.waypoint) {
            alone.push(vec![(k, start_probe_cell(grid, ground_y))]);
            continue;
        }
        let size = info.size(k.ground);
        if size[0] <= 0 || size[2] <= 0 || size[0] > width - 2 || size[2] > rows {
            bad.push(k);
            continue;
        }
        if x + size[0] > width {
            x = 0;
            z += row_depth + 1;
            row_depth = 0;
        }
        if z + size[2] > rows {
            batches.push(std::mem::take(&mut cur));
            (x, z, row_depth) = (0, 0, 0);
        }
        let y = match k.ground {
            _ if info.is_terrain() => terrain_y(cat, &k.name, ground_y),
            true => ground_y,
            false => ground_y + 1,
        };
        cur.push((k, [x as u8, y as u8, z as u8]));
        x += size[0] + 1;
        row_depth = row_depth.max(size[2]);
    }
    if !cur.is_empty() {
        batches.push(cur);
    }
    batches.extend(alone);
    if !bad.is_empty() {
        let _ = tx.send(Msg::Failed(bad, "no footprint in the catalog".into()));
    }
    batches
}

fn probe_map(env: &str, open: bool, blocks: &[Block], start: Option<&Key>) -> Map {
    let mut m = Map::new(env, "Day", "EditorProbe", "tmnf-rust");
    if open {
        m.set_open_ground(m.grid.size[0], Default::default());
    }
    if let Some(s) = start {
        m.challenge.blocks.push(s.block(start_cell(&m.grid, crate::state::default_ground_y(env))));
    }
    m.challenge.blocks.extend(blocks.iter().cloned());
    m
}

#[cfg(feature = "fv")]
pub(crate) fn probe_scene(packs: &Path, env: &str, open: bool, blocks: &[Block], start: Option<&Key>) -> Result<(RenderScene, Option<RenderSceneExtras>), String> {
    use tmf_scene::Simulation;
    let m = probe_map(env, open, blocks, start);
    let bytes = m.to_bytes().map_err(|e| e.to_string())?;
    let dir = crate::preview::work_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let p = crate::preview::own_file(&dir, "Probe");
    std::fs::write(&p, bytes).map_err(|e| e.to_string())?;
    let sim = tmf_physics::ForeverSimulation::open(packs, &p, tmf_scene::Mode::Live);
    let _ = std::fs::remove_file(&p);
    let sim = sim.map_err(|e| e.to_string())?;
    let scene = sim.render_scene().map_err(|e| e.to_string())?;
    Ok((scene, sim.render_scene_extras().ok().flatten()))
}

#[cfg(not(feature = "fv"))]
pub(crate) fn probe_scene(_packs: &Path, _env: &str, _open: bool, _blocks: &[Block], _start: Option<&Key>) -> Result<(RenderScene, Option<RenderSceneExtras>), String> {
    let _ = probe_map;
    Err("built without the `fv` feature".into())
}

/// Identity of an instance across loads: mesh content and transform (mesh indices differ).
fn instance_key(s: &RenderScene, i: &tmf_scene::Instance) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Some(m) = s.meshes.get(i.mesh as usize) {
        m.vertices.len().hash(&mut h);
        m.indices.len().hash(&mut h);
        for v in m.vertices.iter().step_by((m.vertices.len() / 8).max(1)) {
            v.position.map(f32::to_bits).hash(&mut h);
        }
    }
    s.materials.get(i.material as usize).map(|m| m.source_path.clone()).hash(&mut h);
    i.transform.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>().hash(&mut h);
    h.finish()
}

fn mesh_center(m: &Mesh, t: &Mat4) -> Option<Vec3> {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for v in &m.vertices {
        let p = t.transform_point3(Vec3::from_array(v.position));
        lo = lo.min(p);
        hi = hi.max(p);
    }
    (lo.x <= hi.x).then(|| (lo + hi) * 0.5)
}

fn probe_batch(
    packs: &Path,
    env: &str,
    open: bool,
    cat: &BlockCatalog,
    grid: &Grid,
    batch: &[(Key, [u8; 3])],
    start: Option<&Key>,
    base: &Baseline,
) -> Result<Vec<(Key, BlockModel)>, String> {
    let blocks: Vec<Block> = batch.iter().map(|(k, p)| k.block(*p)).collect();
    let (scene, _) = probe_scene(packs, env, open, &blocks, start)?;
    let meshes: Vec<Arc<Mesh>> = scene.meshes.iter().cloned().map(Arc::new).collect();
    let materials: Vec<Arc<Material>> = scene.materials.iter().cloned().map(Arc::new).collect();
    // Footprint boxes (x, z in metres) per slot.
    let boxes: Vec<(f32, f32, f32, f32)> = batch
        .iter()
        .map(|(k, p)| {
            let size = cat.get(&k.name).map_or([1, 1, 1], |i| i.size(k.ground));
            let x0 = f32::from(p[0]) * grid.square_size;
            let z0 = f32::from(p[2]) * grid.square_size;
            (x0, z0, x0 + size[0] as f32 * grid.square_size, z0 + size[2] as f32 * grid.square_size)
        })
        .collect();
    let mut models: Vec<BlockModel> = vec![BlockModel::default(); batch.len()];
    let margin = grid.square_size * 0.5;
    let slot_of = |c: Vec3| {
        boxes.iter().position(|b| c.x >= b.0 - margin && c.x <= b.2 + margin && c.z >= b.1 - margin && c.z <= b.3 + margin)
    };
    let origin_of = |slot: usize| {
        let p = batch[slot].1;
        Vec3::new(f32::from(p[0]) * grid.square_size, f32::from(p[1]) * grid.square_height, f32::from(p[2]) * grid.square_size)
    };
    let root = tmf_editor::terrain::Terrain::new(cat, 0).map(|t| t.root_block().to_string());
    let plain: Vec<[i32; 2]> = batch.iter().filter(|(k, _)| Some(&k.name) == root.as_ref()).map(|(_, p)| [i32::from(p[0]), i32::from(p[2])]).collect();
    let mut present = HashSet::with_capacity(scene.instances.len());
    for inst in &scene.instances {
        let key = instance_key(&scene, inst);
        present.insert(key);
        if inst.lod_level != 0 || !inst.visible {
            continue;
        }
        let Some(mesh) = meshes.get(inst.mesh as usize) else { continue };
        let t = Mat4::from_cols_array_2d(&inst.transform);
        // The plain ground's own block looks like the empty map here, but raised it is a part like any other.
        if base.keys.contains(&key) && !plain.iter().any(|c| crate::compose::column_of(mesh, &t, grid) == Some(*c)) {
            continue;
        }
        let Some(c) = mesh_center(mesh, &t) else { continue };
        let Some(slot) = slot_of(c) else { continue };
        let origin = origin_of(slot);
        models[slot].parts.push(Part {
            mesh: meshes[inst.mesh as usize].clone(),
            material: materials.get(inst.material as usize).cloned().unwrap_or_default(),
            local: Mat4::from_translation(-origin) * t,
        });
    }
    for &(key, verts, c) in &base.items {
        if !present.contains(&key)
            && let Some(slot) = slot_of(c)
        {
            let origin = origin_of(slot);
            models[slot].removed.push((verts, c - origin));
        }
    }
    Ok(batch.iter().map(|(k, _)| k.clone()).zip(models).collect())
}

// ------------------------------------------------------------------ disk cache

const MAGIC: &[u8; 8] = b"TMFBLK05";

struct W(Vec<u8>);

impl W {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
}

struct R<'a>(&'a [u8]);

impl R<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        if self.0.len() < n {
            return Err("truncated".into());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    /// Element count of a list whose elements take at least `min_size` bytes each; bounded by the
    /// bytes left, so a corrupt file cannot request a huge allocation.
    fn count(&mut self, min_size: usize) -> Result<usize, String> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min_size) > self.0.len() {
            return Err("bad count".into());
        }
        Ok(n)
    }
    fn str(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|e| e.to_string())
    }
}

fn mesh_content_hash(m: &Mesh) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    m.indices.hash(&mut h);
    for v in &m.vertices {
        for f in v.position.iter().chain(&v.normal).chain(&v.color).chain(&v.uv0) {
            f.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

fn write_cache(path: &Path, models: &HashMap<Key, Arc<BlockModel>>) -> Result<(), String> {
    // Every probe load brings its own copy of a mesh: write equal meshes and materials once.
    let mut mesh_ids: HashMap<*const Mesh, u32> = HashMap::new();
    let mut mat_ids: HashMap<*const Material, u32> = HashMap::new();
    let mut by_content: HashMap<u64, u32> = HashMap::new();
    let mut mat_by_value: HashMap<(String, Vec<String>, u8, bool), u32> = HashMap::new();
    let mut meshes: Vec<&Mesh> = Vec::new();
    let mut mats: Vec<&Material> = Vec::new();
    for m in models.values() {
        for p in &m.parts {
            if let std::collections::hash_map::Entry::Vacant(e) = mesh_ids.entry(Arc::as_ptr(&p.mesh)) {
                let id = *by_content.entry(mesh_content_hash(&p.mesh)).or_insert_with(|| {
                    meshes.push(&p.mesh);
                    meshes.len() as u32 - 1
                });
                e.insert(id);
            }
            if let std::collections::hash_map::Entry::Vacant(e) = mat_ids.entry(Arc::as_ptr(&p.material)) {
                let k = &p.material;
                let id = *mat_by_value.entry((k.source_path.clone(), k.bitmap_paths.clone(), k.surface_id, k.water)).or_insert_with(|| {
                    mats.push(&p.material);
                    mats.len() as u32 - 1
                });
                e.insert(id);
            }
        }
    }
    let mut w = W(MAGIC.to_vec());
    w.u32(meshes.len() as u32);
    for m in &meshes {
        w.u32(m.vertices.len() as u32);
        for v in &m.vertices {
            for f in v.position.iter().chain(&v.normal).chain(&v.color).chain(&v.uv0) {
                w.f32(*f);
            }
        }
        w.u32(m.indices.len() as u32);
        for i in &m.indices {
            w.u32(*i);
        }
    }
    w.u32(mats.len() as u32);
    for m in &mats {
        w.str(&m.source_path);
        w.u32(m.bitmap_paths.len() as u32);
        for b in &m.bitmap_paths {
            w.str(b);
        }
        w.u32(u32::from(m.surface_id));
        w.u32(u32::from(m.water));
    }
    let mut keys: Vec<&Key> = models.keys().collect();
    keys.sort();
    w.u32(keys.len() as u32);
    for k in keys {
        w.str(&k.name);
        w.u32(k.variant);
        w.u32(u32::from(k.ground));
        let m = &models[k];
        w.u32(m.parts.len() as u32);
        for p in &m.parts {
            w.u32(mesh_ids[&Arc::as_ptr(&p.mesh)]);
            w.u32(mat_ids[&Arc::as_ptr(&p.material)]);
            for f in p.local.to_cols_array() {
                w.f32(f);
            }
        }
        w.u32(m.removed.len() as u32);
        for (v, c) in &m.removed {
            w.u32(*v);
            for f in c.to_array() {
                w.f32(f);
            }
        }
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, &w.0).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn read_cache(path: &Path) -> Result<HashMap<Key, BlockModel>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut r = R(&bytes);
    if r.take(8)? != MAGIC {
        return Err("other format version".into());
    }
    let n = r.count(8)?;
    let mut meshes = Vec::with_capacity(n);
    for _ in 0..n {
        let nv = r.count(48)?;
        let mut vertices = Vec::with_capacity(nv);
        for _ in 0..nv {
            let mut f = [0f32; 12];
            for x in &mut f {
                *x = r.f32()?;
            }
            vertices.push(Vertex {
                position: [f[0], f[1], f[2]],
                normal: [f[3], f[4], f[5]],
                color: [f[6], f[7], f[8], f[9]],
                uv0: [f[10], f[11]],
            });
        }
        let ni = r.count(4)?;
        let mut indices = Vec::with_capacity(ni);
        for _ in 0..ni {
            indices.push(r.u32()?);
        }
        meshes.push(Arc::new(Mesh { vertices, indices }));
    }
    let n = r.count(16)?;
    let mut mats = Vec::with_capacity(n);
    for _ in 0..n {
        let source_path = r.str()?;
        let nb = r.count(4)?;
        let mut bitmap_paths = Vec::with_capacity(nb);
        for _ in 0..nb {
            bitmap_paths.push(r.str()?);
        }
        let surface_id = r.u32()? as u8;
        let water = r.u32()? != 0;
        mats.push(Arc::new(Material { source_path, bitmap_paths, surface_id, water }));
    }
    let n = r.count(16)?;
    let mut out = HashMap::with_capacity(n);
    for _ in 0..n {
        let key = Key { name: r.str()?, variant: r.u32()?, ground: r.u32()? != 0 };
        let np = r.count(72)?;
        let mut parts = Vec::with_capacity(np);
        for _ in 0..np {
            let mesh = meshes.get(r.u32()? as usize).ok_or("bad mesh index")?.clone();
            let material = mats.get(r.u32()? as usize).ok_or("bad material index")?.clone();
            let mut f = [0f32; 16];
            for x in &mut f {
                *x = r.f32()?;
            }
            parts.push(Part { mesh, material, local: Mat4::from_cols_array(&f) });
        }
        let nr = r.count(16)?;
        let mut removed = Vec::with_capacity(nr);
        for _ in 0..nr {
            let v = r.u32()?;
            removed.push((v, Vec3::new(r.f32()?, r.f32()?, r.f32()?)));
        }
        out.insert(key, BlockModel { parts, removed });
    }
    Ok(out)
}

/// Every terrain block with all interchangeable models: painting shows them at once.
pub fn terrain_keys(cat: &BlockCatalog) -> Vec<Key> {
    let forms = |info: &tmf_editor::BlockInfo| {
        let models = info.ground_models.clone();
        models.into_iter().enumerate().flat_map(|(v, n)| (0..n.min(64) as u32).map(move |m| v as u32 | m << 6)).collect::<Vec<_>>()
    };
    // Island also has the border block `IslandHills`, which no zone of the collection uses: it cannot be painted, no track
    // of the game holds it, and ForeverValidator refuses it.
    let terrain = cat.blocks.values().filter(|i| i.is_terrain() && i.has_ground() && cat.zones.iter().any(|z| z.block == i.name));
    terrain.flat_map(|i| forms(i).into_iter().map(|variant| Key { name: i.name.clone(), variant, ground: true })).collect()
}

/// Every block form of the catalog that the editor can place (prefetch list), terrain aside.
pub fn all_keys(cat: &BlockCatalog) -> Vec<Key> {
    let mut out = Vec::new();
    for info in cat.blocks.values() {
        if info.is_clip() || info.is_terrain() {
            continue;
        }
        if info.has_ground() {
            out.extend((0..info.ground_variants.max(1) as u32).map(|v| Key { name: info.name.clone(), variant: v, ground: true }));
        }
        if info.has_air() {
            out.extend((0..info.air_variants.max(1) as u32).map(|v| Key { name: info.name.clone(), variant: v, ground: false }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Grid {
        Grid::for_environment("Stadium")
    }

    #[test]
    fn dir_transform_keeps_footprint_at_origin() {
        let g = grid();
        for (size, dir) in [([1, 1, 1], Dir::East), ([2, 1, 3], Dir::East), ([2, 1, 3], Dir::South), ([2, 1, 3], Dir::West)] {
            let t = dir_transform(size, dir, &g);
            let (sx, sz) = (size[0] as f32 * 32.0, size[2] as f32 * 32.0);
            let mut lo = Vec3::splat(f32::MAX);
            let mut hi = Vec3::splat(f32::MIN);
            for c in [Vec3::ZERO, Vec3::new(sx, 0.0, 0.0), Vec3::new(0.0, 0.0, sz), Vec3::new(sx, 0.0, sz)] {
                let p = t.transform_point3(c);
                lo = lo.min(p);
                hi = hi.max(p);
            }
            assert!(lo.abs_diff_eq(Vec3::ZERO, 1e-3), "{size:?} {dir:?} {lo}");
            let turned = if dir as u8 % 2 == 1 { (sz, sx) } else { (sx, sz) };
            assert!((hi.x - turned.0).abs() < 1e-3 && (hi.z - turned.1).abs() < 1e-3, "{size:?} {dir:?} {hi}");
        }
        // East: +X turns into +Z
        let t = dir_transform([1, 1, 1], Dir::East, &g);
        let d = t.transform_vector3(Vec3::X);
        assert!(d.abs_diff_eq(Vec3::Z, 1e-5), "{d}");
    }

    #[test]
    fn cache_roundtrip() {
        let mesh = Arc::new(Mesh {
            vertices: vec![Vertex { position: [1.0, 2.0, 3.0], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.5, 0.25] }],
            indices: vec![0, 0, 0],
        });
        let material = Arc::new(Material { source_path: "a/b".into(), bitmap_paths: vec!["t".into()], surface_id: 3, water: false });
        let model = BlockModel {
            parts: vec![
                Part { mesh: mesh.clone(), material: material.clone(), local: Mat4::from_translation(Vec3::X) },
                Part { mesh, material, local: Mat4::IDENTITY },
            ],
            removed: vec![(4, Vec3::new(16.0, 1.0, 16.0))],
        };
        let mut m = HashMap::new();
        m.insert(Key { name: "A".into(), variant: 2, ground: true }, Arc::new(model));
        let f = std::env::temp_dir().join(format!("tmf-blockmesh-test-{}.bin", std::process::id()));
        write_cache(&f, &m).unwrap();
        let back = read_cache(&f).unwrap();
        let _ = std::fs::remove_file(&f);
        let b = &back[&Key { name: "A".into(), variant: 2, ground: true }];
        assert_eq!(b.parts.len(), 2);
        assert!(Arc::ptr_eq(&b.parts[0].mesh, &b.parts[1].mesh));
        assert_eq!(b.parts[0].material.source_path, "a/b");
        assert_eq!(b.parts[0].mesh.vertices[0].uv0, [0.5, 0.25]);
        assert_eq!(b.parts[0].local, Mat4::from_translation(Vec3::X));
        assert_eq!(b.removed, vec![(4, Vec3::new(16.0, 1.0, 16.0))]);
    }

    #[test]
    fn corrupt_cache_counts_are_errors() {
        let f = std::env::temp_dir().join(format!("tmf-blockmesh-corrupt-{}.bin", std::process::id()));
        for n in [u32::MAX, 1 << 28] {
            let mut bytes = MAGIC.to_vec();
            bytes.extend_from_slice(&n.to_le_bytes());
            bytes.extend_from_slice(&[0; 64]);
            std::fs::write(&f, &bytes).unwrap();
            assert!(read_cache(&f).is_err());
        }
        let _ = std::fs::remove_file(&f);
    }

    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game packs and the ForeverValidator DLL"]
    fn every_block_of_the_editor_has_its_model() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let mut bad = Vec::new();
        for env in ["Stadium", "Island", "Coast", "Bay", "Rally", "Alpine", "Speed"] {
            let cat = Arc::new(BlockCatalog::load(&set, Some(env)).unwrap());
            let t0 = std::time::Instant::now();
            let mut meshes = BlockMeshes::start_uncached(cat.clone(), env, Some(packs.clone()));
            let terrain = terrain_keys(&cat);
            assert!(!terrain.is_empty(), "{env}");
            meshes.request(terrain);
            meshes.request(all_keys(&cat));
            while meshes.pending() > 0 {
                meshes.pump();
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let no_zone: Vec<&str> = cat.blocks.values().filter(|i| i.is_terrain() && !cat.zones.iter().any(|z| z.block == i.name)).map(|i| i.name.as_str()).collect();
            let empty: Vec<String> = meshes.models.iter().filter(|(_, m)| m.parts.is_empty()).map(|(k, _)| format!("{} {} {}", k.name, k.variant, k.ground)).collect();
            println!("{env}: {} models, {} refused, without parts {empty:?}, terrain blocks without a zone {no_zone:?}, {:.0} s", meshes.len(), meshes.failed.len(), t0.elapsed().as_secs_f32());
            bad.extend(meshes.failed.iter().map(|k| format!("{env} {k:?}")));
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// Composes blocks from probed models and compares with FV loading the same map.
    /// Materials of the empty maps' terrain per environment and how the renderer classifies them.
    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game packs and the ForeverValidator DLL"]
    fn terrain_materials() {
        use tmf_render::TextureSource;
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let src = tmf_render::pak::PakTextureSource::open(&packs).unwrap();
        for env in ["Island", "Coast", "Rally", "Stadium"] {
            let set = tmf_pak::PackSet::open(&packs).unwrap();
            let cat = BlockCatalog::load(&set, Some(env)).unwrap();
            let (s, extras) = probe_scene(&packs, env, false, &[], start_block(&cat).as_ref()).unwrap();
            let mut count: HashMap<u32, (usize, usize)> = HashMap::new();
            for i in &s.instances {
                let e = count.entry(i.material).or_default();
                e.0 += 1;
                e.1 = i.mesh as usize;
            }
            let mut mats: Vec<_> = count.into_iter().collect();
            mats.sort_by_key(|m| std::cmp::Reverse(m.1.0));
            eprintln!("== {env}");
            for (m, (n, mesh)) in mats.into_iter().take(8) {
                let mat = &s.materials[m as usize];
                let (class, tex) = tmf_render::material_setup(&src, mat);
                let d = src.describe_material(&mat.source_path);
                let sets: Vec<usize> = extras.as_ref().and_then(|x| x.mesh_uv_sets.get(mesh)).map(|v| v.iter().map(Vec::len).collect()).unwrap_or_default();
                eprintln!("  {n:4} {} class {class:?} tex {tex:?} uv sets {sets:?}", mat.source_path);
                if let Some(d) = d {
                    eprintln!("       shader {} model {} bitmaps {:?}", d.shader, d.model, d.bitmaps);
                }
            }
        }
    }

    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game packs and the ForeverValidator DLL"]
    fn composed_blocks_match_fv() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let cat = BlockCatalog::load(&set, Some("Stadium")).unwrap();
        let g = grid();
        let start = start_block(&cat);
        let (base, _) = probe_scene(&packs, "Stadium", false, &[], start.as_ref()).unwrap();
        let baseline = Baseline::of(&base);
        let base_keys = &baseline.keys;
        let keys = [
            Key { name: "StadiumRoadMainGTCurve2".into(), variant: 0, ground: true },
            Key { name: "StadiumRoadMain".into(), variant: 3, ground: true },
            Key { name: "StadiumPlatformToRoadMain".into(), variant: 0, ground: false },
            Key { name: "StadiumRoadMainCheckpoint".into(), variant: 0, ground: true },
        ];
        let (tx, _rx) = mpsc::channel();
        let batches = pack_batches(&cat, &g, 1, keys.to_vec(), &tx);
        let t0 = std::time::Instant::now();
        let models: HashMap<Key, BlockModel> = batches
            .iter()
            .flat_map(|b| probe_batch(&packs, "Stadium", false, &cat, &g, b, start.as_ref(), &baseline).unwrap())
            .collect();
        eprintln!("probed {} models in {:.0} ms", models.len(), t0.elapsed().as_secs_f64() * 1e3);
        for k in &keys {
            eprintln!("{k:?}: {} parts", models[k].parts.len());
            assert!(!models[k].parts.is_empty(), "{k:?}");
        }
        for (k, pos) in [(0usize, [10u8, 1, 10]), (1, [5, 1, 20]), (2, [20, 3, 5]), (3, [15, 1, 15])] {
            for dir in [Dir::North, Dir::East, Dir::South, Dir::West] {
                let key = &keys[k];
                let b = Block::new(&key.name, pos, dir, key.variant | if key.ground { flags::GROUND } else { 0 });
                let (s, _) = probe_scene(&packs, "Stadium", false, std::slice::from_ref(&b), start.as_ref()).unwrap();
                let mut fv: Vec<(usize, [i32; 3])> = s
                    .instances
                    .iter()
                    .filter(|i| i.lod_level == 0 && i.visible && !base_keys.contains(&instance_key(&s, i)))
                    .map(|i| {
                        let m = &s.meshes[i.mesh as usize];
                        let c = mesh_center(m, &Mat4::from_cols_array_2d(&i.transform)).unwrap();
                        (m.vertices.len(), (c * 2.0).round().as_ivec3().to_array())
                    })
                    .collect();
                let present: HashSet<u64> = s.instances.iter().map(|i| instance_key(&s, i)).collect();
                let mut fv_removed: Vec<(u32, [i32; 3])> =
                    baseline.items.iter().filter(|x| !present.contains(&x.0)).map(|x| removal_key(x.1, x.2)).collect();
                let bt = block_transform(&cat, &b, &g).unwrap();
                let mut ours: Vec<(usize, [i32; 3])> = models[key]
                    .parts
                    .iter()
                    .map(|p| (p.mesh.vertices.len(), (mesh_center(&p.mesh, &(bt * p.local)).unwrap() * 2.0).round().as_ivec3().to_array()))
                    .collect();
                let mut our_removed: Vec<(u32, [i32; 3])> =
                    models[key].removed.iter().map(|(v, c)| removal_key(*v, bt.transform_point3(*c))).collect();
                fv.sort();
                ours.sort();
                fv_removed.sort();
                our_removed.sort();
                eprintln!("{} {dir:?}: fv {} ours {} removed {}", key.name, fv.len(), ours.len(), fv_removed.len());
                assert_eq!(fv, ours, "{} {dir:?}", key.name);
                assert_eq!(fv_removed, our_removed, "{} {dir:?} removed", key.name);
            }
        }
    }
}
