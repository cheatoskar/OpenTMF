//! Stands for the game modes (`../modes.rs`) in the program without them: a race never has any. [`Modes`] has no value, so
//! everything behind one is left out of the program.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use tmf_collide::Blocks;
use tmf_menu::screens::RaceHudValues;
use tmf_modes::View;
use tmf_modes::items::Flight;
use tmf_render::{DynamicObject, SceneRenderer};
use tmf_scene::{CarState, RaceTrigger, RenderScene, Simulation};
use winit::keyboard::KeyCode;

use crate::camera::Camera;
use crate::cup_table::{Area, Sheet};
use crate::input::{Controls, KeyMap, KeyState, Pad};
use crate::split::{Device, Setup};

/// Also names the driving keys.
#[path = "../modes/keys.rs"]
pub(crate) mod keys;
pub use keys::{Job, is_mode_key, keys_to_show, label};

pub mod registry {
    use tmf_modes::View;
    use tmf_ui::player_keys::PlayerAction;

    pub struct ModeEntry {
        pub name: &'static str,
        pub merge: Option<fn(&mut View, &View)>,
        pub button: Option<&'static str>,
        pub jump: Option<&'static str>,
        pub keys: &'static [(&'static str, &'static str, PlayerAction)],
    }

    pub static ALL: &[&ModeEntry] = &[];

    pub fn find(_: &str) -> Option<&'static ModeEntry> {
        None
    }

    pub fn running() -> std::iter::Empty<&'static ModeEntry> {
        std::iter::empty()
    }

    pub fn with_rules() -> std::iter::Empty<&'static ModeEntry> {
        std::iter::empty()
    }
}

/// What a network race hears of the modes; see `../modes/rules.rs`.
pub trait Rules: Send + Sync {
    fn buttons(&self, _k: usize) -> Option<&Buttons> {
        None
    }
    fn press(&self, _k: usize) {}
    fn exchange(&self, k: usize, state: tmf_modes::PlayerTick, out: &mut Vec<tmf_modes::Effect>);
    fn restart(&self, k: usize);
    fn close(&self, k: usize);
    fn set_left(&self, k: usize, left: bool);
    fn look(&self) -> (View, Vec<tmf_modes::Event>);
    fn picture(&self) -> Option<View> {
        None
    }
    fn shot_alpha(&self, alpha: f32) -> f32 {
        alpha
    }
}

#[derive(Debug, Default)]
pub struct Buttons;

impl Buttons {
    pub fn presses(&self) -> u32 {
        0
    }

    pub fn burned(&self) -> u32 {
        0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Players {
    Several,
    One,
    Other,
}

pub fn gates(_players: usize) -> Arc<Blocks> {
    Arc::default()
}

/// Asked only while a mode is on.
pub const COMMON_START: [&str; 0] = [];

pub fn prepare(_: &mut Option<Setup>) {}

type Sims = (Box<dyn Simulation>, Vec<Box<dyn Simulation>>, Option<Modes>);

#[allow(clippy::too_many_arguments)]
pub fn attach(first: Box<dyn Simulation>, others: Vec<Box<dyn Simulation>>, _: &Arc<Blocks>, _: Players, _: Option<&Path>, _: &RenderScene, _: &[RaceTrigger], _automated: bool) -> Sims {
    (first, others, None)
}

pub fn attach_online(sim: Box<dyn Simulation>, _: Arc<dyn Rules>, _me: usize, _: &Arc<Blocks>, _: Option<&Path>, _: &[RaceTrigger], _automated: bool) -> (Box<dyn Simulation>, Option<Modes>) {
    (sim, None)
}

pub struct Noise {
    pub sound: tmf_audio::kart::KartSound,
    pub gain: f32,
    pub pan: f32,
    pub pitch: f32,
}

/// The state of a recorded race.
pub enum Shown {}

pub fn watch(_players: usize, _raced: usize, _: Option<&Path>, _: &RenderScene) -> Option<(Modes, Arc<Shown>)> {
    None
}

pub enum Modes {}

impl Modes {
    pub fn follow(&mut self, _k: usize) {
        match *self {}
    }

    pub fn press_all(&self) {
        match *self {}
    }

    pub fn solo_key(&self, _: KeyCode, _: &KeyMap) {
        match *self {}
    }

    pub fn solo_pad(&self, _: &KeyState, _: &mut Pad, _blocked: bool) {
        match *self {}
    }

    pub fn key(&self, _: KeyCode, _: &[Device], _: &KeyMap) {
        match *self {}
    }

    pub fn driven(&self, _seat: usize, _: Controls) -> Controls {
        match *self {}
    }

    pub fn pads(&mut self, _: &[Device], _: &KeyState, _: &mut Pad, _blocked: bool) {
        match *self {}
    }

    pub fn gone(&self) -> std::iter::Empty<usize> {
        match *self {}
    }

    pub fn set_portals(&mut self, _: &portal::sim::Shared) {
        match *self {}
    }

    pub fn hides(&self, _seat: usize, _from: glam::Vec3, _to: glam::Vec3) -> bool {
        match *self {}
    }

    pub fn show(&mut self, _open: f32) {
        match *self {}
    }

    pub fn tell(&self) -> std::iter::Empty<(&'static str, Vec<u8>)> {
        match *self {}
    }

    pub fn first_wall(&self, _: &Flight) -> Option<u32> {
        match *self {}
    }

    pub fn spinning(&self, _k: usize) -> bool {
        match *self {}
    }

    pub fn match_result(&self, _tr: impl Fn(&str) -> String) -> Option<Vec<(String, Option<String>)>> {
        match *self {}
    }

    pub fn team_ms(&self) -> Option<u32> {
        match *self {}
    }

    pub fn ended(&self) -> Option<Instant> {
        match *self {}
    }

    pub fn load_shapes(&mut self, _: &mut SceneRenderer) {
        match *self {}
    }

    pub fn match_seen(&self) -> Option<(tmf_modes::football::Pitch, glam::Vec3)> {
        match *self {}
    }

    pub fn follow_car(&mut self, _seat: usize, _: &mut Camera, _: &CarState, _dt: f32) {
        match *self {}
    }

    pub fn film(&self, _: &mut Camera, _: Instant) {
        match *self {}
    }

    pub fn set_ticks(&mut self, _seat: usize, _before: u64, _now: u64, _alpha: f32) {
        match *self {}
    }

    pub fn frame(&mut self, _: Instant, _alpha: f32, _: &[&CarState], _: &mut [Vec<DynamicObject>]) {
        match *self {}
    }

    pub fn puffs(&self) -> Option<&items::fx::Puffs> {
        match *self {}
    }

    pub fn set_columns(&mut self, _: impl Iterator<Item = [u32; 4]>, _width: u32) {
        match *self {}
    }

    pub fn forget(&mut self) {
        match *self {}
    }

    pub fn noises(&mut self) -> std::iter::Empty<Noise> {
        match *self {}
    }

    pub fn sheet(&self, _: Area, _tr: impl Fn(&str) -> String, _own: impl Fn(usize) -> bool, _name: impl Fn(usize) -> Option<String>) -> Option<Sheet> {
        match *self {}
    }

    pub fn sheet_of(&self, _: &View, _: Area, _tr: impl Fn(&str) -> String, _own: impl Fn(usize) -> bool, _name: impl Fn(usize) -> Option<String>) -> Option<Sheet> {
        match *self {}
    }

    pub fn hud(&self, _k: usize, _: &mut RaceHudValues, _: Instant, _tr: impl Fn(&str) -> String, _key: impl Fn(Job) -> String) {
        match *self {}
    }
}

pub mod items {
    pub mod fx {
        use tmf_render::{ParticleBatch, ParticleTextureId, RibbonBatch, TextureImage};

        pub enum Puffs {}

        impl Puffs {
            pub fn is_empty(&self) -> bool {
                match *self {}
            }

            pub fn seen(&self, _eye: glam::Vec3) -> Seen {
                match *self {}
            }

            pub fn ribbons(&self) -> [RibbonBatch<'_>; 2] {
                match *self {}
            }
        }

        pub enum Seen {}

        impl Seen {
            pub fn batches(&self, _: ParticleTextureId) -> [ParticleBatch<'_>; 2] {
                match *self {}
            }
        }

        /// Asked only for [`Puffs`].
        pub fn picture() -> TextureImage {
            unreachable!()
        }
    }

    pub mod hud {
        use tmf_menu::draw::{Quad, Rgba};
        use tmf_menu::scene::Assets;
        use tmf_menu::screens::ItemHud;

        pub fn textures(_: &mut Vec<Rgba>) -> (usize, usize) {
            (0, 0)
        }

        pub fn quads(_: &ItemHud, _: (usize, usize), _: &Assets, _w: u32, _h: u32) -> Vec<Quad> {
            Vec::new()
        }
    }
}

pub mod football {
    pub mod start {
        use tmf_modes::football::Pitch;
        use tmf_scene::CarMotion;

        pub fn pitch() -> Option<Pitch> {
            None
        }

        /// Asked only with a [`Pitch`].
        pub fn place(_: &Pitch, _: (usize, usize, usize), _others: &[[f32; 3]]) -> CarMotion {
            CarMotion::default()
        }
    }

    pub mod hud {
        use tmf_menu::draw::Quad;
        use tmf_menu::scene::Assets;
        use tmf_menu::screens::FootballHud;

        pub fn quads(_: &FootballHud, _: &Assets, _w: u32, _h: u32) -> Vec<Quad> {
            Vec::new()
        }
    }
}

pub mod life {
    use tmf_menu::draw::Quad;

    pub fn quads(_: f32, _w: u32, _h: u32) -> Vec<Quad> {
        Vec::new()
    }
}

pub mod portal {
    pub mod sim {
        #[derive(Clone, Default)]
        pub struct Shared;
        #[derive(Clone, Default)]
        pub struct Jumps;
    }

    pub mod view {
        use tmf_render::{Camera, DynamicObject};
        use tmf_scene::CarState;

        use super::sim::Shared;
        use crate::gfx::Gfx;

        pub enum Door {}

        #[derive(Default)]
        pub struct PortalFrame;

        /// Parts of a view's objects that are cut off at a plane. Always empty.
        pub type Cuts = Vec<(std::ops::Range<usize>, glam::Vec4)>;

        pub fn draw_halves(_: &Shared, _: &CarState, _first: usize, _: &mut Vec<DynamicObject>, _: &mut Cuts) {}

        impl Gfx {
            pub(crate) fn draw_portals(&mut self, _of: usize, _: &Camera, _: &[DynamicObject]) {}
        }
    }

    pub fn on() -> bool {
        false
    }
}

pub mod collision {
    use std::sync::Arc;
    use std::time::Instant;

    use tmf_collide::Blocks;
    use tmf_scene::Simulation;

    pub fn on() -> bool {
        false
    }

    pub fn join(first: Box<dyn Simulation>, others: Vec<Box<dyn Simulation>>, _: &Arc<Blocks>) -> (Box<dyn Simulation>, Vec<Box<dyn Simulation>>) {
        (first, others)
    }

    pub fn gates_only(sim: Box<dyn Simulation>, _: &Arc<Blocks>) -> Box<dyn Simulation> {
        sim
    }

    pub fn clock_start(now: Instant) -> Instant {
        now
    }

    pub fn clock_restart(_last: Instant, _now: Instant, _max_lag_ns: u64) -> Option<Instant> {
        None
    }

    pub fn announce_ticks(_now: Instant, _leftover_ns: u64, _n: u32) {}
}
