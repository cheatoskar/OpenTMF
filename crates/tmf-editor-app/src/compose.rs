//! Editor view of the map: the empty stadium is tmf-render's static scene (loaded once); terrain
//! and blocks are dynamic objects composed from the block mesh cache after every edit, so an edit
//! costs no ForeverValidator load and no scene upload.
//!
//! Block materials are appended to the static scene's material list (without instances) so the
//! dynamic objects get the scene's full block shading via `use_scene_material`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use glam::{Mat4, Vec3};
use tmf_editor::catalog::Grid;
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, SceneRenderer, TextureSource};
use tmf_scene::{Material, Mesh, RenderScene};

use crate::blockmesh::{self, BlockMeshes, Key, State};
use crate::pylon;
use crate::state::EditorState;

pub struct TerrainItem {
    mesh: Arc<Mesh>,
    material: Arc<Material>,
    transform: Mat4,
    key: (u32, [i32; 3]),
}

fn center(m: &Mesh, t: &Mat4) -> Option<Vec3> {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for v in &m.vertices {
        let p = t.transform_point3(Vec3::from_array(v.position));
        lo = lo.min(p);
        hi = hi.max(p);
    }
    (lo.x <= hi.x).then(|| (lo + hi) * 0.5)
}

/// Splits the empty map into the static part and the terrain of the play area (blocks on the
/// ground remove it cell by cell). The cell under the probe's start block gets a copy of its
/// neighbour's terrain.
pub fn split_decoration(scene: &RenderScene, grid: &Grid, start_cell: [i32; 3]) -> (RenderScene, Vec<TerrainItem>) {
    let (sx, sz) = (grid.size[0] as f32 * grid.square_size, grid.size[2] as f32 * grid.square_size);
    let ground_top = (start_cell[1] + 1) as f32 * grid.square_height;
    let meshes: Vec<Arc<Mesh>> = scene.meshes.iter().cloned().map(Arc::new).collect();
    let materials: Vec<Arc<Material>> = scene.materials.iter().cloned().map(Arc::new).collect();
    let mut stat = RenderScene { map_name: scene.map_name.clone(), meshes: scene.meshes.clone(), materials: scene.materials.clone(), instances: Vec::new() };
    let mut terrain = Vec::new();
    for i in &scene.instances {
        let t = Mat4::from_cols_array_2d(&i.transform);
        let c = scene.meshes.get(i.mesh as usize).and_then(|m| center(m, &t));
        match c {
            Some(c) if i.visible && c.x > 0.0 && c.x < sx && c.z > 0.0 && c.z < sz && c.y < ground_top => {
                let mesh = meshes[i.mesh as usize].clone();
                let key = blockmesh::removal_key(mesh.vertices.len() as u32, c);
                terrain.push(TerrainItem { mesh, material: materials.get(i.material as usize).cloned().unwrap_or_default(), transform: t, key });
            }
            _ => stat.instances.push(i.clone()),
        }
    }
    let cell_of = |p: Vec3| [(p.x / grid.square_size).floor() as i32, (p.z / grid.square_size).floor() as i32];
    let src = [start_cell[0] - 1, start_cell[2]];
    let shift = Vec3::new(grid.square_size, 0.0, 0.0);
    let copies: Vec<TerrainItem> = terrain
        .iter()
        .filter(|t| center(&t.mesh, &t.transform).is_some_and(|c| cell_of(c) == src))
        .map(|t| {
            let transform = Mat4::from_translation(shift) * t.transform;
            let c = center(&t.mesh, &transform).unwrap_or_default();
            TerrainItem { mesh: t.mesh.clone(), material: t.material.clone(), transform, key: blockmesh::removal_key(t.mesh.vertices.len() as u32, c) }
        })
        .collect();
    terrain.extend(copies);
    share_terrain_meshes(&mut terrain);
    (stat, terrain)
}

/// FV bakes every terrain cell into its own mesh; moved to their centre (and their texture
/// coordinates to the first tile) the cells share a few meshes, so they draw instanced.
fn share_terrain_meshes(items: &mut [TerrainItem]) {
    let mut shared: HashMap<u64, Arc<Mesh>> = HashMap::new();
    for t in items {
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let mut uv_min = [f32::MAX; 2];
        for v in &t.mesh.vertices {
            lo = lo.min(Vec3::from_array(v.position));
            hi = hi.max(Vec3::from_array(v.position));
            uv_min = [uv_min[0].min(v.uv0[0]), uv_min[1].min(v.uv0[1])];
        }
        if lo.x > hi.x {
            continue;
        }
        let c = ((lo + hi) * 0.5).round();
        let shift = [uv_min[0].floor(), uv_min[1].floor()];
        let mut m = (*t.mesh).clone();
        for v in &mut m.vertices {
            v.position = (Vec3::from_array(v.position) - c).to_array();
            v.uv0 = [v.uv0[0] - shift[0], v.uv0[1] - shift[1]];
        }
        let mesh = shared.entry(mesh_hash(&m)).or_insert_with(|| Arc::new(m)).clone();
        t.mesh = mesh;
        t.transform *= Mat4::from_translation(c);
    }
}

type MatKey = (String, Vec<String>, u8, bool);

fn mat_key(m: &Material) -> MatKey {
    (m.source_path.clone(), m.bitmap_paths.clone(), m.surface_id, m.water)
}

fn mesh_hash(m: &Mesh) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    m.indices.hash(&mut h);
    for v in &m.vertices {
        v.position.map(f32::to_bits).hash(&mut h);
        v.uv0.map(f32::to_bits).hash(&mut h);
    }
    h.finish()
}

fn dynamic_material(src: &dyn TextureSource, m: &Material) -> Option<DynamicMaterial> {
    let (class, texture) = tmf_render::material_setup(src, m);
    let class = class?;
    let c = tmf_render::material::surface_color(m.surface_id, m.water);
    let color = if texture.is_some() { [1.0; 4] } else { [c[0], c[1], c[2], 1.0] };
    Some(DynamicMaterial { class, color, texture })
}

#[derive(Default)]
pub struct Stats {
    pub objects: usize,
    pub registered: usize,
    pub pending_blocks: usize,
    pub failed_blocks: usize,
    pub compose_ms: f64,
    /// Time the last compose spent handing new meshes to the renderer.
    pub upload_ms: f64,
}

#[derive(Default)]
pub struct EditorScene {
    /// Scene load count of the renderer the ids belong to (a load drops dynamic meshes).
    loads: u64,
    ids: HashMap<(u64, String, u8, bool), Option<DynamicMeshId>>,
    hashes: HashMap<usize, (Arc<Mesh>, u64)>,
    terrain: Vec<TerrainItem>,
    pub objects: Vec<DynamicObject>,
    /// Footprint cells of blocks whose meshes are not there yet.
    pub pending_cells: Vec<[i32; 3]>,
    /// Pylon meshes of the map's environment (see [`crate::pylon`]).
    pub pylons: Option<pylon::Kit>,
    pub pylon_count: usize,
    composed: Option<(u64, u64, u64)>,
    /// Underground mode: the cells of the play area are drawn without their terrain.
    hide_terrain: bool,
    /// Milliseconds spent registering new meshes since the last compose.
    register_ms: f64,
    /// Index in the loaded static scene of each block and terrain material.
    scene_mats: HashMap<MatKey, u32>,
    /// A registered mesh uses a material the static scene lacks (a reload adds it).
    pub missing_materials: bool,
    pub stats: Stats,
}

impl EditorScene {
    /// Appends every block and terrain material to `scene` (no instances use them) and remembers
    /// their indices for [`SceneRenderer::use_scene_material`]. Call before loading `scene`.
    pub fn add_block_materials(&mut self, scene: &mut RenderScene, meshes: &BlockMeshes, terrain: &[TerrainItem]) {
        self.scene_mats.clear();
        for (i, m) in scene.materials.iter().enumerate() {
            self.scene_mats.entry(mat_key(m)).or_insert(i as u32);
        }
        let kit = self.pylons.iter().flat_map(|k| k.parts().map(|p| p.material.clone()));
        let extra = meshes
            .models()
            .flat_map(|m| m.parts.iter().map(|p| p.material.clone()))
            .chain(terrain.iter().map(|t| t.material.clone()))
            .chain(kit);
        for m in extra {
            if let std::collections::hash_map::Entry::Vacant(e) = self.scene_mats.entry(mat_key(&m)) {
                e.insert(scene.materials.len() as u32);
                scene.materials.push((*m).clone());
            }
        }
        self.missing_materials = false;
    }

    pub fn set_hide_terrain(&mut self, hide: bool) {
        if self.hide_terrain != hide {
            self.hide_terrain = hide;
            self.composed = None;
        }
    }

    pub fn set_terrain(&mut self, terrain: Vec<TerrainItem>) {
        self.terrain = terrain;
        self.composed = None;
    }

    pub fn is_current(&self, st: &EditorState, meshes: &BlockMeshes, loads: u64) -> bool {
        self.composed == Some((st.revision, meshes.generation, loads))
    }

    fn register(&mut self, scene: &mut SceneRenderer, src: &dyn TextureSource, mesh: &Arc<Mesh>, mat: &Material) -> Option<DynamicMeshId> {
        let ptr = Arc::as_ptr(mesh) as usize;
        let h = match self.hashes.get(&ptr) {
            Some((_, h)) => *h,
            None => {
                let h = mesh_hash(mesh);
                self.hashes.insert(ptr, (mesh.clone(), h));
                h
            }
        };
        let key = (h, mat.source_path.clone(), mat.surface_id, mat.water);
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        let t = Instant::now();
        let dm = (!mesh.indices.is_empty()).then(|| dynamic_material(src, mat)).flatten();
        let id = dm.map(|dm| scene.add_dynamic_mesh(mesh, dm));
        if let Some(id) = id {
            match self.scene_mats.get(&mat_key(mat)) {
                Some(&i) => {
                    scene.use_scene_material(id, i);
                }
                None => self.missing_materials = true,
            }
        }
        self.ids.insert(key, id);
        self.register_ms += t.elapsed().as_secs_f64() * 1e3;
        id
    }

    /// The selected block at the cursor (the game shows the block's own model there; the
    /// game's manual: "The cursor looks like the block you have selected to place").
    pub fn cursor_block(&mut self, st: &EditorState, meshes: &mut BlockMeshes, scene: &mut SceneRenderer, src: &dyn TextureSource, out: &mut Vec<DynamicObject>) {
        out.clear();
        if st.erase || st.copy_anchor.is_some() {
            return;
        }
        let Some(b) = st.candidate() else { return };
        let k = Key::of(&b);
        match meshes.get(&k) {
            State::Ready(m) => {
                let m = m.clone();
                let Some(bt) = blockmesh::block_transform(&st.cat, &b, &st.map.grid) else { return };
                for p in &m.parts {
                    if let Some(id) = self.register(scene, src, &p.mesh, &p.material) {
                        out.push(DynamicObject { mesh: id, transform: bt * p.local, tint: [1.0; 4] });
                    }
                }
            }
            State::Pending => meshes.request(vec![k]),
            State::Failed => {}
        }
    }

    /// Rebuilds the object list if the map, the cache or the renderer changed; returns `true` then.
    pub fn compose(&mut self, st: &EditorState, meshes: &mut BlockMeshes, scene: &mut SceneRenderer, src: &dyn TextureSource, loads: u64) -> bool {
        if loads != self.loads {
            self.ids.clear();
            self.loads = loads;
            self.composed = None;
        }
        let key = (st.revision, meshes.generation, loads);
        if self.composed == Some(key) {
            return false;
        }
        // Only the models the map shows are handed to the renderer (each one also queues its textures); registering
        // all cached models up front cost 0.8 to 1.4 s at every start. A newly placed block registers its own.
        self.register_ms = 0.0;
        let t0 = Instant::now();
        let grid = st.map.grid;
        self.objects.clear();
        self.pending_cells.clear();
        let mut removed: HashSet<(u32, [i32; 3])> = HashSet::new();
        let mut want = Vec::new();
        let (mut pending, mut failed) = (0, 0);
        for b in st.map.blocks() {
            let k = Key::of(b);
            match meshes.get(&k) {
                State::Ready(m) => {
                    let m = m.clone();
                    let Some(bt) = blockmesh::block_transform(&st.cat, b, &grid) else { continue };
                    for p in &m.parts {
                        if let Some(id) = self.register(scene, src, &p.mesh, &p.material) {
                            self.objects.push(DynamicObject { mesh: id, transform: bt * p.local, tint: [1.0; 4] });
                        }
                    }
                    removed.extend(m.removed.iter().map(|(v, c)| blockmesh::removal_key(*v, bt.transform_point3(*c))));
                }
                State::Pending => {
                    pending += 1;
                    self.pending_cells.extend(st.footprint(b));
                    want.push(k);
                }
                State::Failed => {
                    failed += 1;
                    self.pending_cells.extend(st.footprint(b));
                }
            }
        }
        meshes.request(want);
        let kit = self.pylons.clone();
        self.pylon_count = 0;
        if let Some(kit) = kit {
            for py in pylon::place(st, kit.heights.len()) {
                self.pylon_count += 1;
                for p in &kit.heights[py.cells as usize - 1] {
                    if let Some(id) = self.register(scene, src, &p.mesh, &p.material) {
                        self.objects.push(DynamicObject { mesh: id, transform: py.transform * p.local, tint: [1.0; 4] });
                    }
                }
            }
        }
        for i in 0..self.terrain.len() {
            let t = &self.terrain[i];
            if self.hide_terrain || removed.contains(&t.key) {
                continue;
            }
            let (mesh, mat, transform) = (t.mesh.clone(), t.material.clone(), t.transform);
            if let Some(id) = self.register(scene, src, &mesh, &mat) {
                self.objects.push(DynamicObject { mesh: id, transform, tint: [1.0; 4] });
            }
        }
        self.composed = Some(key);
        self.stats = Stats {
            objects: self.objects.len(),
            registered: self.ids.len(),
            pending_blocks: pending,
            failed_blocks: failed,
            compose_ms: t0.elapsed().as_secs_f64() * 1e3,
            upload_ms: self.register_ms,
        };
        true
    }
}
