//! Things a track brings beside its blocks: more to collide with and more to see. Where they come from is the caller's
//! business ([`set_source`], `tmf_track3d::pieces`); a track without them is opened exactly as before.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use tmf_scene::{Material, Mesh, RenderScene, RenderSceneExtras};

use crate::static_mesh::StaticMesh;

#[derive(Debug, Default)]
pub struct Addition {
    /// Its start pose means nothing; without triangles there is only something to see.
    pub mesh: StaticMesh,
    pub scene: RenderScene,
    /// Per mesh of `scene`, as in [`RenderSceneExtras`]; may be shorter.
    pub uv1: Vec<Option<Vec<[f32; 2]>>>,
    pub uv_sets: Vec<Vec<Vec<[f32; 2]>>>,
    /// What it takes out of the track's own picture.
    pub trim: Option<Trim>,
    trimmed: OnceLock<Vec<(usize, Mesh)>>,
}

type Cut = dyn Fn(&Material, &Mesh, &[[f32; 4]; 4]) -> Option<Mesh> + Send + Sync;

/// What is left of a mesh that stands like this; `None`: all of it. Only for meshes with one set of coordinates.
pub struct Trim(pub Box<Cut>);

impl std::fmt::Debug for Trim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Trim")
    }
}

/// Looks into the bytes of a track or replay; `Ok(None)` for one without additions. The path is the game's packs folder.
pub type Source = fn(&[u8], &Path) -> Result<Option<Arc<Addition>>, String>;

static SOURCE: OnceLock<Source> = OnceLock::new();

/// For every simulation opened from now on. The first call counts.
pub fn set_source(s: Source) {
    let _ = SOURCE.set(s);
}

pub(crate) fn of(file: &[u8], packs: &Path) -> Result<Option<Arc<Addition>>, String> {
    SOURCE.get().map_or(Ok(None), |s| s(file, packs))
}

impl Addition {
    /// Puts the meshes behind those of the track, whose numbers stay.
    pub(crate) fn add_to(&self, scene: &mut RenderScene) {
        let trimmed = self.trimmed.get_or_init(|| {
            let Some(trim) = &self.trim else { return Vec::new() };
            let of = |(n, i): (usize, &tmf_scene::Instance)| Some((n, trim.0(scene.materials.get(i.material as usize)?, scene.meshes.get(i.mesh as usize)?, &i.transform)?));
            scene.instances.iter().enumerate().filter_map(of).collect()
        });
        let (meshes, materials) = (scene.meshes.len() as u32, scene.materials.len() as u32);
        scene.meshes.extend(self.scene.meshes.iter().cloned());
        scene.materials.extend(self.scene.materials.iter().cloned());
        scene.instances.extend(self.scene.instances.iter().map(|i| tmf_scene::Instance { mesh: i.mesh + meshes, material: i.material + materials, ..*i }));
        for (n, m) in trimmed {
            if let Some(i) = scene.instances.get_mut(*n) {
                i.mesh = scene.meshes.len() as u32;
            }
            scene.meshes.push(m.clone());
        }
    }

    /// The extras need to know what the scene lost.
    pub(crate) fn needs_scene(&self) -> bool {
        self.trim.is_some() && self.trimmed.get().is_none()
    }

    /// The lists of the extras that are as long as those of the scene. The additions belong to no corpus: they get no
    /// light map of their own but cast shadows into the others'.
    pub(crate) fn add_to_extras(&self, e: &mut RenderSceneExtras) {
        let meshes = self.scene.meshes.len();
        e.mesh_uv1.extend((0..meshes).map(|i| self.uv1.get(i).cloned().flatten()));
        e.mesh_uv_sets.extend((0..meshes).map(|i| self.uv_sets.get(i).cloned().unwrap_or_default()));
        for (_, m) in self.trimmed.get().into_iter().flatten() {
            e.mesh_uv1.push(None);
            e.mesh_uv_sets.push(vec![m.vertices.iter().map(|v| v.uv0).collect()]);
        }
        if !e.instance_corpus.is_empty() {
            e.instance_corpus.resize(e.instance_corpus.len() + self.scene.instances.len(), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::{Instance, Material, Mesh, RenderLayer};

    #[test]
    fn what_is_trimmed_gets_a_mesh_of_its_own() {
        let instance = |mesh: u32| Instance { mesh, material: 0, transform: [[0.0; 4]; 4], layer: RenderLayer::World, visible: true, lod_level: 0, lod_far_distance: 0.0 };
        let mut s = RenderScene { map_name: String::new(), meshes: vec![Mesh::default(); 2], materials: vec![Material::default()], instances: vec![instance(0), instance(1), instance(0)] };
        s.instances[2].transform[3][0] = 5.0;
        let trim = Trim(Box::new(|_, _, t| (t[3][0] > 1.0).then(|| Mesh { vertices: vec![Default::default(); 3], indices: vec![0, 1, 2] })));
        let a = Addition { scene: RenderScene { meshes: vec![Mesh::default()], ..Default::default() }, trim: Some(trim), ..Default::default() };
        assert!(a.needs_scene());
        a.add_to(&mut s);
        assert_eq!((s.instances.iter().map(|i| i.mesh).collect::<Vec<_>>(), s.meshes.len(), s.meshes[3].indices.len()), (vec![0, 1, 3], 4, 3));
        let mut e = RenderSceneExtras { mesh_uv1: vec![None; 2], mesh_uv_sets: vec![Vec::new(); 2], ..Default::default() };
        a.add_to_extras(&mut e);
        assert_eq!((e.mesh_uv1.len(), e.mesh_uv_sets.len(), e.mesh_uv_sets[3][0].len()), (4, 4, 3));
    }

    #[test]
    fn additions_come_behind_everything_else() {
        let instance = Instance { mesh: 0, material: 0, transform: [[0.0; 4]; 4], layer: RenderLayer::World, visible: true, lod_level: 0, lod_far_distance: 0.0 };
        let scene = |n: usize| RenderScene { map_name: String::new(), meshes: vec![Mesh::default(); n], materials: vec![Material::default(); n], instances: vec![instance.clone(); n] };
        let a = Addition { scene: scene(2), ..Default::default() };
        let mut s = scene(3);
        a.add_to(&mut s);
        assert_eq!((s.meshes.len(), s.materials.len(), s.instances[3].mesh, s.instances[4].material), (5, 5, 3, 3));
        let mut e = RenderSceneExtras { mesh_uv1: vec![None; 3], mesh_uv_sets: vec![Vec::new(); 3], instance_corpus: vec![Some(0); 3], ..Default::default() };
        a.add_to_extras(&mut e);
        assert_eq!((e.mesh_uv1.len(), e.mesh_uv_sets.len(), e.instance_corpus), (5, 5, vec![Some(0), Some(0), Some(0), None, None]));
        let mut none = RenderSceneExtras::default();
        a.add_to_extras(&mut none);
        assert!(none.instance_corpus.is_empty(), "without corpora there is no list");
    }
}
