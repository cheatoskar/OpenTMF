//! Experiment `track3d`: a track from a 3D model.
//!
//! [`Track::load`] reads a GLB file and the settings file of the same name next to it (`.track3d`, see [`settings`]),
//! [`Track::circuit`] builds the race circuit of [`circuit`] without any file. Both give the triangles for the
//! physics ([`Collision`]), the picture ([`Visual`]) and the race rules ([`race`]); [`sim::Track3dSim`] puts them
//! around a simulation whose collision was replaced by [`Collision`].
//!
//! Model files are untrusted input: every size, index and number is checked, bad ones give an error or a warning.
//! Coordinates as everywhere: Y up, metres, right-handed, front faces counter-clockwise; glTF uses the same.

pub mod author;
pub mod circuit;
pub mod credit;
mod dress;
pub mod glb;
pub mod glb_write;
pub mod grid;
pub mod grounds;
pub mod library;
pub mod mesh;
pub mod model;
pub mod pieces;
pub mod race;
pub mod settings;
pub mod sim;
pub mod surface;

use std::path::Path;
use std::sync::Arc;

pub use glam;
pub use mesh::{Collision, Visual};
pub use model::Model;
pub use settings::{Draft, Settings};
use tmf_scene::CarMotion;

/// Largest model file read; the whole file is held in memory.
pub const MAX_FILE_BYTES: u64 = 1 << 30;

pub struct Track {
    pub settings: Settings,
    pub collision: Collision,
    /// Shared with the texture source of the running race.
    pub visual: Arc<Visual>,
    pub course: race::Course,
    pub warnings: Vec<String>,
}

impl Track {
    /// `path`: the `.glb` file or its `.track3d` settings file; `laps`: instead of the settings' own.
    pub fn load(path: &Path, laps: Option<u32>) -> Result<Arc<Track>, String> {
        let glb = path.with_extension("glb");
        let text_path = path.with_extension("track3d");
        let text = read_limited(&text_path, settings::MAX_FILE_BYTES).map_err(|e| {
            format!("{e}. The settings file with start, checkpoints and materials must lie next to the model")
        })?;
        let text = String::from_utf8(text).map_err(|_| format!("{}: not UTF-8", text_path.display()))?;
        let mut settings = Settings::parse(&text).map_err(|e| format!("{}: {e}", text_path.display()))?;
        settings.laps = laps.unwrap_or(settings.laps);
        let model = glb::parse(&read_limited(&glb, MAX_FILE_BYTES)?).map_err(|e| format!("{}: {e}", glb.display()))?;
        Track::build(&model, settings)
    }

    pub fn circuit(laps: Option<u32>) -> Result<Arc<Track>, String> {
        let (model, mut settings) = circuit::build();
        settings.laps = laps.unwrap_or(settings.laps);
        Track::build(&model, settings)
    }

    /// Where `count` cars start: the `grid` lines, else behind the start; `None`: no room, they share the start.
    pub fn start_places(&self, count: usize) -> Option<Vec<CarMotion>> {
        let start = standing(&self.course.start);
        let around = grid::Surroundings::of_collision(&self.collision, start.position);
        let listed: Vec<_> = self.settings.modes.objects.grid().collect();
        grid::listed(&around, &start, &listed, count).or_else(|| grid::places(&around, &start, count))
    }

    pub fn build(model: &Model, settings: Settings) -> Result<Arc<Track>, String> {
        let mut warnings = model.warnings.clone();
        let (mut collision, mut visual) = mesh::build(model, &settings, &mut warnings)?;
        let mut course = race::Course::new(&settings, collision.lowest)?;
        course.reach.iter_mut().chain([&mut course.finish]).for_each(|g| *g = dress::widen(g, &collision));
        if settings.banner {
            dress::finish(&settings.finish, &mut collision, &mut visual);
        }
        Ok(Arc::new(Track { settings, collision, visual: Arc::new(visual), course, warnings }))
    }
}

/// The car as it is put on a ground point.
pub fn standing(place: &settings::Place) -> CarMotion {
    CarMotion { position: place.above(sim::DROP_M), rotation: place.rotation(), ..Default::default() }
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let len = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if len > limit {
        return Err(format!("{}: {} MB, at most {} MB are read", path.display(), len >> 20, limit >> 20));
    }
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}
