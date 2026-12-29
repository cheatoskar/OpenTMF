//! Own blocks in every simulation this program opens.

use std::path::Path;
use std::sync::{Arc, Mutex};

use tmf_modes::football::Pitch;
use tmf_physics::addition::{self, Addition, Trim};
use tmf_physics::static_mesh::StaticMesh;

/// What a track says of its own blocks, and its pitch with walls.
type Said = (Vec<u8>, Option<Pitch>);

/// The own blocks of the track loaded last: a split screen and the ghosts open the same file again.
static LAST: Mutex<Option<(Said, Arc<Addition>)>> = Mutex::new(None);

/// From now on tracks and replays bring their own blocks along, wherever they are opened. Call once at the start.
pub fn install() {
    addition::set_source(of_file);
}

/// Such a library would silently race on grass, and times, replays and other players would no longer agree.
const NO_GROUNDS: &str = "this track lies on a ground that the physics library here does not know; install the current version";

/// `file`: a track, or a replay with its track; `packs`: the game's folder.
pub fn of_file(file: &[u8], packs: &Path) -> Result<Option<Arc<Addition>>, String> {
    if !tmf_physics::knows_grounds() && tmf_editor::mode_chunk::needs_other_ground(file).map_err(|e| e.to_string())? {
        return Err(NO_GROUNDS.into());
    }
    let said: Said = (tmf_editor::pieces_chunk::read(file).map_err(|e| e.to_string())?.unwrap_or_default(), super::arena::of_file(file));
    if said.0.is_empty() && said.1.is_none() {
        return Ok(None);
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, a)) = last.as_ref().filter(|(s, _)| *s == said) {
        return Ok(Some(a.clone()));
    }
    super::probe::set_packs(packs);
    let mut a = Addition::default();
    if !said.0.is_empty() {
        let (b, tunnels) = super::pack::read(&said.0).and_then(|p| Ok((super::build::build(&p)?, super::dig::tunnels(&p)))).map_err(|e| e.to_string())?;
        a.mesh = StaticMesh { positions: b.positions, triangles: b.triangles, surfaces: b.surfaces, chunk_ends: b.chunk_ends, ..Default::default() };
        (a.scene, a.uv1, a.uv_sets) = (b.scene, b.uv1, b.uv_sets);
        a.trim = super::dig::Mower::new(&tunnels).map(|m| Trim(Box::new(move |material, mesh, at| m.mow(material, mesh, &glam::Mat4::from_cols_array_2d(at)))));
    }
    if let Some(p) = &said.1 {
        super::arena::add_to(&mut a, p);
    }
    let a = Arc::new(a);
    *last = Some((said, a.clone()));
    Ok(Some(a))
}
