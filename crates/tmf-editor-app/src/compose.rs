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
use tmf_editor::clips::ClipCell;
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, SceneRenderer, TextureSource};
use tmf_scene::{Material, Mesh, RenderScene};

use crate::blockmesh::{self, BlockMeshes, Key, State};
use crate::placing_run::Kept;
use crate::state::EditorState;
use crate::{clipkit, pylon};

#[derive(Clone)]
pub struct TerrainItem {
    mesh: Arc<Mesh>,
    material: Arc<Material>,
    transform: Mat4,
    key: (u32, [i32; 3]),
    /// Column it lies in, unless it reaches beyond it.
    cell: Option<[i32; 2]>,
}

/// One thing the view shows.
#[derive(Clone)]
struct Item {
    mesh: Arc<Mesh>,
    material: Arc<Material>,
    transform: Mat4,
    /// Plain ground, hidden in underground mode.
    ground: bool,
}

/// What a map looks like with the models at hand: depends on nothing shown before.
#[derive(Default)]
struct Arrangement {
    items: Vec<Item>,
    want: Vec<Key>,
    /// Footprint cells of blocks without a model.
    pending_cells: Vec<[i32; 3]>,
    pending: usize,
    failed: usize,
    pylons: usize,
    clips: usize,
}

/// Models that do not come from the block probes.
#[derive(Clone, Copy, Default)]
struct Kits<'a> {
    pylons: Option<&'a pylon::Kit>,
    clips: Option<&'a clipkit::Kit>,
}

fn arrange(ground: &[TerrainItem], kits: Kits<'_>, st: &EditorState, meshes: &BlockMeshes) -> Arrangement {
    let grid = st.map.grid;
    let mut a = Arrangement::default();
    let mut removed: HashSet<(u32, [i32; 3])> = HashSet::new();
    let mut covered: HashSet<[i32; 2]> = HashSet::new();
    let clips = if kits.clips.is_some() { st.map.clip_cells(&st.cat, st.ground_y - 1) } else { Vec::new() };
    // What stands on the ground takes the terrain below away (`RemoveGroundBlockAt`).
    let mut built: HashSet<[i32; 3]> = clips.iter().filter(|c| c.ground).map(|c| c.cell).collect();
    built.extend(st.map.occupancy(&st.cat).into_iter().filter(|(_, v)| v.iter().any(|&i| matches!(meshes.get(&Key::of(&st.map.blocks()[i])), State::Ready(_)))).map(|(c, _)| c));
    for b in st.map.blocks() {
        let info = st.cat.get(&b.name);
        if info.is_some_and(|i| i.is_clip()) {
            continue;
        }
        let terrain = info.is_some_and(|i| i.is_terrain());
        if terrain && built.contains(&[i32::from(b.pos[0]), i32::from(b.pos[1]) + 1, i32::from(b.pos[2])]) {
            covered.insert([i32::from(b.pos[0]), i32::from(b.pos[2])]);
            continue;
        }
        let k = Key::of(b);
        match meshes.get(&k) {
            State::Ready(m) => {
                let Some(bt) = blockmesh::block_transform(&st.cat, b, &grid) else { continue };
                a.items.extend(m.parts.iter().map(|p| Item { mesh: p.mesh.clone(), material: p.material.clone(), transform: bt * p.local, ground: false }));
                // Terrain replaces the plain ground of its column at any height; which ground its probe removed says
                // nothing about that.
                if terrain {
                    if !m.parts.is_empty() {
                        covered.insert([i32::from(b.pos[0]), i32::from(b.pos[2])]);
                    }
                } else {
                    removed.extend(m.removed.iter().map(|(v, c)| blockmesh::removal_key(*v, bt.transform_point3(*c))));
                }
            }
            State::Pending => {
                a.pending += 1;
                a.pending_cells.extend(st.footprint(b));
                a.want.push(k);
            }
            State::Failed => {
                a.failed += 1;
                a.pending_cells.extend(st.footprint(b));
            }
        }
    }
    if let Some(kit) = kits.clips {
        let grid = &st.map.grid;
        for c in &clips {
            a.clips += 1;
            if c.ground {
                covered.insert([c.cell[0], c.cell[2]]);
            }
            a.items.extend(kit.place(c, grid).map(|(p, transform)| Item { mesh: p.mesh.clone(), material: p.material.clone(), transform, ground: false }));
        }
    }
    if let Some(kit) = kits.pylons {
        for py in pylon::place(st, kit.heights.len()) {
            a.pylons += 1;
            let parts = &kit.heights[py.cells as usize - 1];
            a.items.extend(parts.iter().map(|p| Item { mesh: p.mesh.clone(), material: p.material.clone(), transform: py.transform * p.local, ground: false }));
        }
    }
    let left = ground.iter().filter(|t| !removed.contains(&t.key) && t.cell.is_none_or(|c| !covered.contains(&c)));
    a.items.extend(left.map(|t| Item { mesh: t.mesh.clone(), material: t.material.clone(), transform: t.transform, ground: true }));
    a
}

/// The column that holds the whole mesh.
pub(crate) fn column_of(m: &Mesh, t: &Mat4, grid: &Grid) -> Option<[i32; 2]> {
    let c = center(m, t)?;
    let cell = [(c.x / grid.square_size).floor(), (c.z / grid.square_size).floor()];
    let inside = |v: f32, k: usize| (-0.5..=grid.square_size + 0.5).contains(&(v - cell[k] * grid.square_size));
    let all = m.vertices.iter().all(|v| {
        let p = t.transform_point3(Vec3::from_array(v.position));
        inside(p.x, 0) && inside(p.z, 1)
    });
    all.then_some(cell.map(|v| v as i32))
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
                let cell = column_of(&mesh, &t, grid);
                terrain.push(TerrainItem { cell, mesh, material: materials.get(i.material as usize).cloned().unwrap_or_default(), transform: t, key });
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
            TerrainItem { mesh: t.mesh.clone(), material: t.material.clone(), transform, key: blockmesh::removal_key(t.mesh.vertices.len() as u32, c), cell: t.cell.map(|c| [c[0] + 1, c[1]]) }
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

/// Revision, block, place, direction and flags.
type CursorKey = (u64, String, [u8; 3], u8, u32);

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
    /// End pieces of open block sides (see [`crate::clipkit`]).
    pub clips: Option<clipkit::Kit>,
    /// End pieces at the cursor and what they were worked out for.
    cursor_clips: Option<(CursorKey, Vec<ClipCell>)>,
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
    /// Faces for placing objects, only while that is possible.
    kept: Kept,
    kept_mats: HashMap<MatKey, u32>,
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
            .chain(kit)
            .chain(self.clips.iter().flat_map(|k| k.parts().map(|p| p.material.clone())));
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

    pub fn set_keep_shapes(&mut self, on: bool) {
        if self.kept.on != on {
            self.kept = Kept { on, ..Default::default() };
            self.kept_mats.clear();
            self.composed = None;
        }
    }

    /// The faces of the whole track after a change; `None` without one or while block meshes are still to come.
    pub fn take_shapes(&mut self) -> Option<crate::placing::Shapes> {
        std::mem::take(&mut self.kept.whole).then(|| (std::mem::take(&mut self.kept.shapes), self.kept.groups.clone()))
    }

    fn keep(&mut self, src: &dyn TextureSource, mesh: &Arc<Mesh>, mat: &Material, at: Mat4) {
        if !self.kept.on {
            return;
        }
        let groups = &mut self.kept.groups;
        let tag = *self.kept_mats.entry(mat_key(mat)).or_insert_with(|| {
            use tmf_render::MaterialClass as C;
            let tag = groups.len() as u32;
            // Light, glass and water are seen, but nothing stands on them.
            let solid = !mat.water && matches!(tmf_render::material_setup(src, mat).0, Some(C::Opaque | C::AlphaTest | C::Decal));
            groups.push(if solid { tag } else { tmf_place::PASS });
            tag
        });
        self.kept.add(mesh, at, tag);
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
            State::Pending => return meshes.request(vec![k]),
            State::Failed => return,
        }
        // Assumption: the block at the cursor closes its open sides as a placed one does; the original's cursor code
        // (`UpdateBlockMobil`) only names the block's own model.
        let Some(kit) = self.clips.take() else { return };
        let key = (st.revision, b.name.clone(), b.pos, b.dir as u8, b.flags);
        if self.cursor_clips.as_ref().is_none_or(|c| c.0 != key) {
            let base = st.ground_y - 1;
            let mut map = st.map.clone();
            let before = map.clip_cells(&st.cat, base);
            map.challenge.blocks.push(b);
            let new = map.clip_cells(&st.cat, base).into_iter().filter(|c| !before.contains(c)).collect();
            self.cursor_clips = Some((key, new));
        }
        let new = self.cursor_clips.as_ref().map_or(Vec::new(), |c| c.1.clone());
        for (p, transform) in new.iter().flat_map(|c| kit.place(c, &st.map.grid)) {
            if let Some(id) = self.register(scene, src, &p.mesh, &p.material) {
                out.push(DynamicObject { mesh: id, transform, tint: [1.0; 4] });
            }
        }
        self.clips = Some(kit);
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
        let shown = arrange(&self.terrain, Kits { pylons: self.pylons.as_ref(), clips: self.clips.as_ref() }, st, meshes);
        meshes.request(shown.want);
        self.objects.clear();
        self.kept.shapes.clear();
        self.pending_cells = shown.pending_cells;
        self.pylon_count = shown.pylons;
        let pending = shown.pending;
        for i in &shown.items {
            self.keep(src, &i.mesh, &i.material, i.transform);
            if i.ground && self.hide_terrain {
                continue;
            }
            if let Some(id) = self.register(scene, src, &i.mesh, &i.material) {
                self.objects.push(DynamicObject { mesh: id, transform: i.transform, tint: [1.0; 4] });
            }
        }
        self.kept.whole = self.kept.on && pending == 0;
        self.composed = Some(key);
        self.stats = Stats {
            objects: self.objects.len(),
            registered: self.ids.len(),
            pending_blocks: pending,
            failed_blocks: shown.failed,
            compose_ms: t0.elapsed().as_secs_f64() * 1e3,
            upload_ms: self.register_ms,
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blockmesh::{BlockModel, Part};
    use tmf_editor::challenge::Dir;

    fn slab(x: f32, z: f32, y: f32) -> Mesh {
        let v = |dx: f32, dz: f32| tmf_scene::Vertex { position: [x + dx, y, z + dz], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] };
        Mesh { vertices: vec![v(0.0, 0.0), v(32.0, 0.0), v(32.0, 32.0), v(0.0, 32.0)], indices: vec![0, 2, 1, 0, 3, 2] }
    }

    fn ground(grid: &Grid) -> Vec<TerrainItem> {
        let mut out = Vec::new();
        for x in 0..grid.size[0] as i32 {
            for z in 0..grid.size[2] as i32 {
                let mesh = Arc::new(slab(x as f32 * 32.0, z as f32 * 32.0, 8.0));
                let t = Mat4::IDENTITY;
                let key = blockmesh::removal_key(4, center(&mesh, &t).unwrap());
                out.push(TerrainItem { cell: column_of(&mesh, &t, grid), mesh, material: Arc::default(), transform: t, key });
            }
        }
        out
    }

    fn model(k: &Key) -> BlockModel {
        let terrain = k.name == "TFlat" || k.name == "TEdge";
        let part = Part { mesh: Arc::new(slab(0.0, 0.0, if terrain { 8.0 } else { 0.0 })), material: Arc::default(), local: Mat4::IDENTITY };
        // Blocks on the ground take the grass away, terrain claims a wrong place as the old caches do.
        let removed = if terrain || k.ground { vec![(4, Vec3::new(16.0, 0.0, 16.0))] } else { Vec::new() };
        BlockModel { parts: vec![part], removed }
    }

    type Seen = Vec<(usize, [i32; 16])>;

    fn seen(items: &[Item]) -> Seen {
        let mut v: Seen = items.iter().map(|i| (Arc::as_ptr(&i.mesh) as usize, i.transform.to_cols_array().map(|f| (f * 16.0) as i32))).collect();
        v.sort();
        v
    }

    /// The view as [`EditorScene::compose`] keeps it: renewed only when its key says so.
    struct View {
        key: Option<(u64, u64)>,
        shown: Arrangement,
    }

    impl View {
        fn frame(&mut self, ground: &[TerrainItem], st: &EditorState, meshes: &mut BlockMeshes) {
            meshes.pump();
            let key = (st.revision, meshes.generation);
            if self.key != Some(key) {
                self.shown = arrange(ground, Kits::default(), st, meshes);
                meshes.request(std::mem::take(&mut self.shown.want));
                self.key = Some(key);
            }
            // The cursor asks for its model, too.
            if let Some(b) = st.candidate().filter(|_| !st.erase)
                && let State::Pending = meshes.get(&Key::of(&b))
            {
                meshes.request(vec![Key::of(&b)]);
            }
        }
    }

    #[test]
    fn the_kept_view_equals_a_fresh_one_after_any_edits() {
        let mut seed = 0x2026_1223_u64;
        let mut rnd = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _round in 0..8 {
            let mut st = EditorState::new(crate::state::tests::catalog(), "Stadium", "Random");
            let g = ground(&st.map.grid);
            let (mut meshes, answers) = BlockMeshes::manual();
            let mut open: Vec<Key> = Vec::new();
            let mut view = View { key: None, shown: Arrangement::default() };
            for step in 0..400 {
                st.set_cursor([rnd(12) as i32, 1 + rnd(2) as i32, rnd(12) as i32]);
                match rnd(10) {
                    0..=3 => {
                        st.toolbar.select_name(["TFlat", "TLong", "TRoad", "TGroundOnly", "TFlat"][rnd(5)]);
                        st.cursor.dir = Dir::from_u8(rnd(4) as u8);
                        if st.drag_kind().is_some() {
                            if st.begin_area().is_ok() {
                                let c = st.cursor.cell;
                                st.drag_area_to([rnd(12) as i32, c[1], rnd(12) as i32]);
                                let _ = st.finish_area();
                            }
                        } else {
                            let _ = st.apply();
                        }
                    }
                    4 | 5 => {
                        st.erase = true;
                        let _ = st.apply();
                        st.erase = false;
                    }
                    6 => {
                        st.undo();
                    }
                    7 => {
                        st.redo();
                    }
                    // Only the pointer moves.
                    _ => {}
                }
                open.extend(answers.requested());
                while !open.is_empty() && rnd(4) == 0 {
                    let k = open.swap_remove(rnd(open.len()));
                    let m = (rnd(20) != 0).then(|| model(&k));
                    answers.deliver(k, m);
                }
                view.frame(&g, &st, &mut meshes);
                let fresh = arrange(&g, Kits::default(), &st, &meshes);
                assert_eq!(seen(&view.shown.items), seen(&fresh.items), "step {step}");
                assert_eq!(view.shown.pending_cells, fresh.pending_cells, "step {step}");
                // Grass is missing exactly where something else lies.
                let ready = |b: &tmf_editor::Block| matches!(meshes.get(&Key::of(b)), State::Ready(_));
                let mut bare: HashSet<[i32; 2]> = HashSet::new();
                for b in st.map.blocks().iter().filter(|b| b.is_ground() && ready(b)) {
                    let t = blockmesh::block_transform(&st.cat, b, &st.map.grid).unwrap().transform_point3(Vec3::new(16.0, 0.0, 16.0));
                    bare.insert([(t.x / 32.0) as i32, (t.z / 32.0) as i32]);
                }
                // A block in the cell above takes painted terrain away, on the ground or not.
                let occupied = st.map.occupancy(&st.cat);
                for b in st.map.blocks().iter().filter(|b| st.cat.get(&b.name).is_some_and(|i| i.is_terrain())) {
                    let c = b.pos.map(i32::from);
                    if occupied.get(&[c[0], c[1] + 1, c[2]]).is_some_and(|v| v.iter().any(|&i| ready(&st.map.blocks()[i]))) {
                        bare.insert([c[0], c[2]]);
                    }
                }
                let grass = view.shown.items.iter().filter(|i| i.ground).count();
                assert_eq!(grass, g.len() - bare.len(), "step {step}");
            }
        }
    }

    #[cfg(feature = "fv")]
    type Counts = std::collections::BTreeMap<(u32, [i32; 3]), i32>;

    #[cfg(feature = "fv")]
    fn count(c: &mut Counts, m: &Mesh, t: &Mat4, by: i32) {
        if let Some(at) = center(m, t) {
            *c.entry(blockmesh::removal_key(m.vertices.len() as u32, at)).or_default() += by;
        }
    }

    #[cfg(feature = "fv")]
    fn count_scene(c: &mut Counts, s: &RenderScene, by: i32) {
        for i in s.instances.iter().filter(|i| i.visible && i.lod_level == 0) {
            count(c, &s.meshes[i.mesh as usize], &Mat4::from_cols_array_2d(&i.transform), by);
        }
    }

    /// Painted terrain in all environments: the view and ForeverValidator's scene of the same map hold the same parts.
    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game packs and the ForeverValidator DLL"]
    fn painted_terrain_matches_fv() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let mut bad = Vec::new();
        for env in ["Stadium", "Island", "Bay", "Coast", "Rally", "Alpine", "Speed"] {
            let cat = Arc::new(tmf_editor::BlockCatalog::load(&set, Some(env)).unwrap());
            let mut st = EditorState::new(cat.clone(), env, "Terrain");
            let mut meshes = BlockMeshes::start_uncached(cat.clone(), env, Some(packs.clone()));
            let types = st.terrain_types();
            for (n, name) in types.iter().enumerate() {
                if st.toolbar.select_name(name) {
                    let z = 2 + 8 * n as i32 % 24;
                    for (x, w, d) in [(2, 0, 0), (4, 1, 1), (8, 3, 4), (10, 4, 1), (17, 2, 2), (19, 0, 5)] {
                        st.cursor.cell = [x, st.ground_y, z];
                        let r = st.begin_area().and_then(|()| {
                            st.drag_area_to([x + w, st.ground_y, z + d]);
                            st.finish_area()
                        });
                        if let Err(e) = r {
                            println!("{env} {name}: {e}");
                        }
                    }
                }
            }
            // A block on the painted ground takes it away as it does with the plain one.
            let road = cat.blocks.values().filter(|i| i.kind == tmf_editor::catalog::BlockKind::Road && i.ground.len() == 1).min_by_key(|i| i.name.clone());
            if let Some(road) = road {
                for z in (0..types.len().min(3)).map(|n| 4 + 8 * n as i32) {
                    let b = tmf_editor::Block::new(&road.name, [10, st.ground_y as u8, z as u8], tmf_editor::Dir::from_u8(0), tmf_editor::challenge::flags::GROUND);
                    meshes.request([Key::of(&b)]);
                    st.map.challenge.blocks.push(b);
                }
                println!("{env}: with {} on it", road.name);
            }
            let t0 = Instant::now();
            meshes.request(blockmesh::terrain_keys(&cat));
            while meshes.pending() > 0 || meshes.decoration.is_none() {
                meshes.pump();
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            println!("{env}: {} terrain blocks, {} models in {:.0} ms", st.map.blocks().len(), meshes.len(), t0.elapsed().as_secs_f64() * 1e3);
            let grid = st.map.grid;
            let start = blockmesh::start_cell(&grid, st.ground_y).map(i32::from);
            let deco = meshes.decoration.clone().unwrap();
            let (stat, ground) = split_decoration(&deco.0, &grid, start);
            println!("{env}: {} ground parts, {} beyond a column", ground.len(), ground.iter().filter(|t| t.cell.is_none()).count());
            // The app asks for what a frame lacks the same way.
            let shown = loop {
                let a = arrange(&ground, Kits::default(), &st, &meshes);
                if a.want.is_empty() {
                    break a;
                }
                meshes.request(a.want);
                while meshes.pending() > 0 {
                    meshes.pump();
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            };
            let failed: std::collections::BTreeSet<_> = st.map.blocks().iter().map(Key::of).filter(|k| matches!(meshes.get(k), State::Failed)).collect();
            println!("{env}: failed {failed:?} {:?}", meshes.log.iter().filter(|l| failed.iter().any(|k| l.contains(&format!("\"{}\"", k.name)))).take(3).collect::<Vec<_>>());
            let (fv, _) = blockmesh::probe_scene(&packs, env, st.map.blocks(), blockmesh::start_block(&cat).as_ref()).unwrap();
            let mut diff = Counts::new();
            count_scene(&mut diff, &fv, 1);
            count_scene(&mut diff, &stat, -1);
            for i in &shown.items {
                count(&mut diff, &i.mesh, &i.transform, -1);
            }
            // The start block of the comparison map stands in the corner.
            let near = |c: &[i32; 3]| c[0] as f32 / 4.0 > (start[0] - 1) as f32 * grid.square_size && c[2] as f32 / 4.0 > (start[2] - 1) as f32 * grid.square_size;
            diff.retain(|k, n| *n != 0 && !near(&k.1));
            println!("{env}: {} pending, {} failed, {} parts differ", shown.pending, shown.failed, diff.len());
            for (k, n) in diff.iter().take(12) {
                println!("   {n:+} verts {} at cell {:.2} {:.2} {:.2}", k.0, k.1[0] as f32 / 4.0 / grid.square_size, k.1[1] as f32 / 4.0 / grid.square_height, k.1[2] as f32 / 4.0 / grid.square_size);
            }
            if !diff.is_empty() || shown.failed > 0 || st.map.blocks().is_empty() {
                bad.push(env);
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }

    #[cfg(feature = "fv")]
    fn fv_scene(packs: &std::path::Path, map: &tmf_editor::Map) -> RenderScene {
        use tmf_scene::Simulation;
        let f = std::env::temp_dir().join(format!("tmf-clips-{}.Challenge.Gbx", std::process::id()));
        std::fs::write(&f, map.to_bytes().unwrap()).unwrap();
        let sim = tmf_physics::ForeverSimulation::open(packs, &f, tmf_scene::Mode::Live).unwrap();
        let scene = sim.render_scene().unwrap();
        let _ = std::fs::remove_file(&f);
        scene
    }

    /// A saved track with painted terrain: the car drops from a start in the air onto dirt and into water.
    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game packs and the ForeverValidator DLL"]
    fn painted_terrain_is_driven_on() {
        use tmf_scene::Simulation;
        let packs = tmf_paths::find_packs(None).expect("packs");
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let cat = Arc::new(tmf_editor::BlockCatalog::load(&set, Some("Stadium")).unwrap());
        for name in ["StadiumDirt", "StadiumWater"] {
            let mut st = EditorState::new(cat.clone(), "Stadium", "Drive");
            assert!(st.toolbar.select_name(name), "{name}");
            st.cursor.cell = [4, st.ground_y, 4];
            st.begin_area().unwrap();
            st.drag_area_to([27, st.ground_y, 27]);
            st.finish_area().unwrap();
            for (block, x) in [("StadiumRoadMainStartLine", 15), ("StadiumRoadMainFinishLine", 24)] {
                st.map.challenge.blocks.push(tmf_editor::Block::new(block, [x, st.ground_y as u8 + 1, 15], tmf_editor::Dir::from_u8(0), 0));
            }
            let f = std::env::temp_dir().join(format!("tmf-drive-{}.Challenge.Gbx", std::process::id()));
            std::fs::write(&f, st.file_bytes().unwrap()).unwrap();
            let mut sim = tmf_physics::ForeverSimulation::open(&packs, &f, tmf_scene::Mode::Live).unwrap();
            let _ = std::fs::remove_file(&f);
            sim.push_input(tmf_scene::Input::Switch { action: tmf_scene::InputAction::Accelerate, pressed: true }).unwrap();
            let (mut grounds, mut low, mut end) = (std::collections::BTreeSet::new(), f32::MAX, [0.0; 3]);
            for _ in 0..100 {
                let s = sim.step(10).unwrap();
                (low, end) = (low.min(s.car.position[1]), s.car.position);
                grounds.extend(sim.wheel_ground().into_iter().flatten().map(|g| g.0));
            }
            println!("{name}: surfaces under the wheels {grounds:?}, lowest {low:.2} m, after 10 s at {end:?}");
            // `EPlugSurfaceMaterialId` 6: dirt.
            assert!(if name == "StadiumDirt" { grounds.contains(&6) } else { low < 8.0 }, "{name}");
        }
    }

    /// The end pieces of a campaign track per environment: what ForeverValidator adds and takes away for the track's
    /// clip blocks is what the view adds and takes away.
    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game packs and the ForeverValidator DLL"]
    fn end_pieces_match_fv() {
        fn tracks(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
                if p.is_dir() {
                    tracks(&p, out);
                } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
                    out.push(p);
                }
            }
        }
        let packs = tmf_paths::find_packs(None).expect("packs");
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let mut files = Vec::new();
        tracks(&tmf_paths::game_dir_of(&packs).join("GameData/Tracks/Campaigns/United/Race"), &mut files);
        files.sort();
        let mut bad = Vec::new();
        for env in ["Stadium", "Island", "Bay", "Coast", "Rally", "Alpine", "Speed"] {
            let cat = Arc::new(tmf_editor::BlockCatalog::load(&set, Some(env)).unwrap());
            let kit = clipkit::Kit::load(&set, &cat);
            let base = crate::state::default_ground_y(env) - 1;
            let clip = |b: &tmf_editor::Block| cat.get(&b.name).is_some_and(|i| i.is_clip());
            let maps = files.iter().filter_map(|p| {
                let c = tmf_editor::Challenge::parse(&tmf_editor::challenge::challenge_bytes(&std::fs::read(p).ok()?).ok()?).ok()?;
                (c.environment() == env).then(|| (p, tmf_editor::Map::from_challenge(c)))
            });
            let Some((path, map)) = maps.max_by_key(|(_, m)| m.blocks().iter().filter(|b| clip(b)).count()) else {
                println!("{env}: no track");
                bad.push(env);
                continue;
            };
            let mut with = map.clone();
            // The MediaTracker data names the clips and would not outlive their removal.
            with.challenge.drop_media_tracker();
            let synced = tmf_editor::clips::sync(&mut with, &cat, base);
            let mut without = with.clone();
            without.challenge.blocks.retain(|b| !clip(b));
            let mut fv = Counts::new();
            let (closed, open) = (fv_scene(&packs, &with), fv_scene(&packs, &without));
            count_scene(&mut fv, &closed, 1);
            count_scene(&mut fv, &open, -1);
            for i in cat.blocks.values().filter(|i| i.is_clip()) {
                for (ground, n) in [(true, i.ground_variants), (false, i.air_variants)] {
                    if n > 0 && !kit.has(&i.name, ground) {
                        println!("{env}: no model of {} ground {ground}", i.name);
                    }
                }
            }

            let st = EditorState::with_map(cat.clone(), with, None);
            let mut meshes = BlockMeshes::start_uncached(cat.clone(), env, Some(packs.clone()));
            meshes.request(st.map.blocks().iter().filter(|b| !clip(b)).map(Key::of));
            while meshes.pending() > 0 || meshes.decoration.is_none() {
                meshes.pump();
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let start = blockmesh::start_cell(&st.map.grid, st.ground_y).map(i32::from);
            let (_, ground) = split_decoration(&meshes.decoration.clone().unwrap().0, &st.map.grid, start);
            let (mut ours, t0) = (Counts::new(), Instant::now());
            let shown = arrange(&ground, Kits { clips: Some(&kit), pylons: None }, &st, &meshes);
            let ms = t0.elapsed().as_secs_f64() * 1e3;
            for i in &shown.items {
                count(&mut ours, &i.mesh, &i.transform, 1);
            }
            let t0 = Instant::now();
            for i in &arrange(&ground, Kits::default(), &st, &meshes).items {
                count(&mut ours, &i.mesh, &i.transform, -1);
            }
            let bare = t0.elapsed().as_secs_f64() * 1e3;
            fv.retain(|_, n| *n != 0);
            ours.retain(|_, n| *n != 0);
            let same = fv.iter().filter(|(k, n)| ours.get(*k) == Some(n)).count();
            let grid = st.map.grid;
            let show = |what: &str, a: &Counts, b: &Counts| {
                let odd: Vec<_> = a.iter().filter(|(k, n)| b.get(*k) != Some(n)).collect();
                for (k, n) in odd.iter().take(12) {
                    println!("   {what} {n:+} verts {} at cell {:.2} {:.2} {:.2}", k.0, k.1[0] as f32 / 4.0 / grid.square_size, k.1[1] as f32 / 4.0 / grid.square_height, k.1[2] as f32 / 4.0 / grid.square_size);
                }
                odd.len()
            };
            let mut names: HashMap<(u32, [i32; 3]), String> = HashMap::new();
            for (s, i) in [&closed, &open].into_iter().flat_map(|s| s.instances.iter().map(move |i| (s, i))) {
                if let Some(at) = center(&s.meshes[i.mesh as usize], &Mat4::from_cols_array_2d(&i.transform)) {
                    names.insert(blockmesh::removal_key(s.meshes[i.mesh as usize].vertices.len() as u32, at), s.materials[i.material as usize].source_path.clone());
                }
            }
            for i in &shown.items {
                if let Some(at) = center(&i.mesh, &i.transform) {
                    names.entry(blockmesh::removal_key(i.mesh.vertices.len() as u32, at)).or_insert_with(|| i.material.source_path.clone());
                }
            }
            for (what, a, b) in [("only ours", &ours, &fv), ("only FV", &fv, &ours)] {
                let mut kinds: std::collections::BTreeMap<_, (usize, Vec<_>)> = Default::default();
                for (k, n) in a.iter().filter(|(k, n)| b.get(*k) != Some(n)) {
                    let e = kinds.entry((k.0, *n, names.get(k))).or_default();
                    e.0 += 1;
                    e.1.push(k.1.map(|v| v as f32 / 4.0));
                }
                for (k, (n, at)) in kinds {
                    println!("   {env} {what} {k:?}: {n} at {:?}", &at[..at.len().min(3)]);
                }
            }
            let (more, less) = (show("only ours", &ours, &fv), show("only FV", &fv, &ours));
            for c in st.map.clip_cells(&cat, base).iter().filter(|_| more + less > 0).take(40) {
                println!("   {env} cell {:?} ground {} {} {:?}", c.cell, c.ground, c.clip, c.sides);
            }
            println!("{env}: {} clip cells, synced {synced:?}, {same} parts the same, {more} only ours, {less} only FV; arranged in {ms:.1} ms, {bare:.1} without; {}", shown.clips, path.display());
            if more + less > 0 || same == 0 {
                bad.push(env);
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }

    /// A track without a start is lit with a start of ours: hiding it must leave the plain ground whole.
    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game packs and the ForeverValidator DLL"]
    fn the_hidden_start_leaves_no_hole() {
        use tmf_scene::Simulation;
        let packs = tmf_paths::find_packs(None).expect("packs");
        let set = tmf_pak::PackSet::open(&packs).unwrap();
        let mut bad = Vec::new();
        for env in ["Stadium", "Island", "Bay", "Coast", "Rally", "Alpine", "Speed"] {
            let cat = Arc::new(tmf_editor::BlockCatalog::load(&set, Some(env)).unwrap());
            let st = EditorState::new(cat.clone(), env, "NoStart");
            let (bytes, hidden) = st.preview_bytes().unwrap();
            let f = std::env::temp_dir().join(format!("tmf-nostart-{env}-{}.Challenge.Gbx", std::process::id()));
            std::fs::write(&f, bytes).unwrap();
            let sim = tmf_physics::ForeverSimulation::open(&packs, &f, tmf_scene::Mode::Live).unwrap();
            let mut scene = sim.render_scene().unwrap();
            let _ = std::fs::remove_file(&f);
            let grid = st.map.grid;
            crate::hide_cells(&mut scene, &hidden, &grid);
            let (base, _) = blockmesh::probe_scene(&packs, env, &[], blockmesh::start_block(&cat).as_ref()).unwrap();
            let mut diff = Counts::new();
            count_scene(&mut diff, &scene, 1);
            count_scene(&mut diff, &base, -1);
            let start = blockmesh::start_cell(&grid, st.ground_y);
            let near = |c: &[i32; 3]| c[0] as f32 / 4.0 > f32::from(start[0] - 1) * grid.square_size && c[2] as f32 / 4.0 > f32::from(start[2] - 1) * grid.square_size;
            diff.retain(|k, n| *n != 0 && !near(&k.1));
            println!("{env}: hidden {hidden:?}, differences {diff:?}");
            if !diff.is_empty() {
                bad.push(env);
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
}
