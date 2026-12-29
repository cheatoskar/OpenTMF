//! What a mode finds when a race begins: [`Start`].

use std::path::Path;
use std::sync::Arc;

use tmf_collide::Blocks;
use tmf_modes::Game;
use tmf_modes::fields::TrackBlock;
use tmf_modes::objects::Course;
use tmf_modes::options::Options;
use tmf_scene::{RaceTrigger, RenderScene, Simulation};

use super::car::Beside;
use super::registry::ModeEntry;
use super::track::{Faces, track_blocks};

/// Who computes the rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// This computer.
    Here,
    Server,
    /// Nobody any more.
    Recording,
}

pub(super) enum Scene<'a> {
    Loaded(&'a RenderScene),
    /// Asked only if a mode needs it.
    Of(&'a dyn Simulation),
}

pub struct Start<'a> {
    pub place: Place,
    /// All that begin with it.
    pub(super) modes: &'a [&'static ModeEntry],
    pub course: &'a Course,
    pub options: &'a Options,
    /// Of the whole race, not only at this computer.
    pub players: usize,
    pub triggers: &'a [RaceTrigger],
    /// Whether the gates of the track work in this race.
    pub gates_work: bool,
    /// What stands in the way on the track.
    pub gates: &'a Blocks,
    /// What is computed beside each simulation of this computer; empty for a recording.
    pub beside: Vec<Vec<Box<dyn Beside>>>,
    pub(super) game: Option<Game>,
    pub(super) track: Option<&'a Path>,
    pub(super) scene: Scene<'a>,
}

impl Start<'_> {
    pub fn runs(&self, mode: &str) -> bool {
        self.modes.iter().any(|m| m.name == mode)
    }

    /// Adds rules; without effect where others compute them.
    pub fn rules(&mut self, add: impl FnOnce(Game) -> Game) {
        self.game = self.game.take().map(add);
    }

    /// The track as it is drawn; not in a network race.
    pub fn scene(&self) -> Option<&RenderScene> {
        match self.scene {
            Scene::Loaded(s) => Some(s),
            Scene::Of(_) => None,
        }
    }

    /// The track for what flies over it.
    pub fn faces(&self) -> Option<Arc<Faces>> {
        match self.scene {
            Scene::Loaded(s) => Some(Faces::of(s)),
            Scene::Of(sim) => sim.render_scene().inspect_err(|e| eprintln!("Game mode: the walls of the track are not known: {e}")).ok().map(|s| Faces::of(&s)),
        }
    }

    /// Environment and blocks of the track; nothing if they cannot be read.
    pub fn blocks(&self) -> (String, Vec<TrackBlock>) {
        let read = self.track.map(track_blocks).and_then(|r| r.inspect_err(|e| eprintln!("Game mode: blocks of the track unreadable: {e}")).ok());
        read.unwrap_or_default()
    }
}
