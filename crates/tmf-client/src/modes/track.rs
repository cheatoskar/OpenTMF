//! The track as the modes need it: its faces for what flies over it ([`Faces`]), its blocks as in the file.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use glam::Vec3;
use tmf_modes::fields::TrackBlock;
use tmf_modes::items::Walls;
use tmf_modes::portals::Gate;
use tmf_scene::RenderScene;

use super::portal::sim::Shared;
use super::portal::{Triangles, World};

/// The track for what flies over it. Built on its own thread; whoever needs it earlier waits for that.
pub struct Faces {
    triangles: Mutex<Option<Triangles>>,
    world: OnceLock<World>,
    portals: OnceLock<Shared>,
}

impl Faces {
    pub fn of(scene: &RenderScene) -> Arc<Faces> {
        let faces = Arc::new(Faces { triangles: Mutex::new(Some(Triangles::of(scene))), world: OnceLock::new(), portals: OnceLock::new() });
        let build = faces.clone();
        std::thread::spawn(move || {
            build.world();
        });
        faces
    }

    /// Known only after the modes have begun.
    pub fn set_portals(&self, all: Shared) {
        let _ = self.portals.set(all);
    }

    fn world(&self) -> &World {
        self.world.get_or_init(|| {
            let t = self.triangles.lock().unwrap_or_else(|e| e.into_inner()).take();
            World::build(t.unwrap_or_else(|| Triangles::of(&RenderScene::default())))
        })
    }
}

impl std::fmt::Debug for Faces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Faces")
    }
}

impl Walls for Faces {
    fn face(&self, from: [f32; 3], to: [f32; 3]) -> Option<(f32, [f32; 3])> {
        let (a, way) = (Vec3::from_array(from), Vec3::from_array(to) - Vec3::from_array(from));
        let l = way.length();
        let (t, n) = self.world().ray(a, way.try_normalize()?, l)?;
        Some((t / l, n.to_array()))
    }

    fn grass(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        let (a, way) = (Vec3::from_array(from), Vec3::from_array(to) - Vec3::from_array(from));
        way.try_normalize().is_some_and(|d| self.world().is_grass(a, d, way.length()))
    }

    fn portals(&self) -> Vec<[Gate; 2]> {
        let Some(all) = self.portals.get() else { return Vec::new() };
        let all = all.lock().unwrap_or_else(|e| e.into_inner());
        all.pairs().map(|p| p.map(|g| Gate { center: g.center, normal: g.normal, up: g.up })).collect()
    }
}

pub(super) fn track_blocks(track: &Path) -> Result<(String, Vec<TrackBlock>), String> {
    let raw = std::fs::read(track).map_err(|e| e.to_string())?;
    let bytes = tmf_editor::challenge::challenge_bytes(&raw).map_err(|e| e.to_string())?;
    let c = tmf_editor::Challenge::parse(&bytes).map_err(|e| e.to_string())?;
    let blocks = c.blocks.iter().filter(|b| !b.is_free()).map(|b| TrackBlock { name: b.name.clone(), cell: b.pos, dir: b.dir as u8, flags: b.flags }).collect();
    Ok((c.environment(), blocks))
}
