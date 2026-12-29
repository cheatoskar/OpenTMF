//! What a mode shows, plays and says in a race: [`Face`]. The rules decide elsewhere (`tmf_modes`, on the simulation
//! threads or on a server); a face only sees their [`View`] and their events.

use std::any::Any;
use std::time::Instant;

use tmf_audio::kart::KartSound;
use tmf_menu::screens::RaceHudValues;
use tmf_modes::items::Flight;
use tmf_modes::objects::Course;
use tmf_modes::run::Run;
use tmf_modes::{CarView, Event, View};
use tmf_render::{DynamicObject, SceneRenderer};
use tmf_scene::CarState;

use super::items::fx::Puffs;
use super::keys::Job;
use super::portal::sim::Shared;
use crate::split::MAX_PLAYERS;

/// The render thread's side of a mode, for one race. A mode fills in what it needs. The item button needs nothing here: it
/// reaches the rules as `tmf_modes::PlayerTick::button`.
pub trait Face: Any {
    /// Creates the shapes in the renderer, after every load of the track. The cars are there already.
    fn load(&mut self, _: &mut SceneRenderer) {}
    /// The portals of the race, which are there after the modes.
    fn portals(&mut self, _: &Shared) {}
    /// The ticks of the simulation of a seat that the next picture is between, and how far.
    fn ticks(&mut self, _seat: usize, _ticks: [u64; 2], _alpha: f32) {}
    /// The same for a recorded race, in which `player` is followed.
    fn replay(&mut self, _: &Course, _: &Run, _player: usize, _slot: u32) {}
    /// A recorded race jumps to another place.
    fn forget(&mut self) {}

    /// The rules have gone on from `m.was` to `m.view`.
    fn look(&mut self, _m: &Moment, _events: &[Event], _out: &mut Out) {}
    /// After every face has looked, for each event of the rules.
    fn event(&mut self, _: &Event, _m: &Moment, _out: &mut Out) {}
    /// What the cameras need to know of a match.
    fn film(&self) -> Option<super::football::view::Film<'_>> {
        None
    }
    /// Whether something solid of the mode stands between two points now, as player `seat` of this computer sees it.
    fn hides(&self, _seat: usize, _from: glam::Vec3, _to: glam::Vec3) -> bool {
        false
    }
    /// For a picture without a drive: every gate and lift stands so far open (0 to 1) from now on.
    #[cfg(feature = "fv")]
    fn show(&mut self, _open: f32) {}
    /// Adds the shapes to every view. The own cars are there already.
    fn draw(&mut self, _m: &Moment, _views: &mut [Vec<DynamicObject>], _out: &mut Out) {}
    /// Fire, smoke and sparks of the last [`Face::draw`].
    fn puffs(&self) -> Option<&Puffs> {
        None
    }

    /// The line about this car on the race display: a text and a number. There is room for one, the first mode with one has it.
    fn status(&self, _: &CarView) -> Option<(&'static str, String)> {
        None
    }
    /// Cards on the race display of one player.
    fn hud(&self, _: &Hud, _: &mut RaceHudValues) {}
    /// What everybody did, once the match is over.
    fn board(&self, _: &View, _tr: &dyn Fn(&str) -> String) -> Option<Board> {
        None
    }

    /// Network race: messages for the server's half, once before the start.
    fn tell(&self) -> Vec<Vec<u8>> {
        Vec::new()
    }
    /// Network race: after how many ticks a projectile meets a wall, for a server that does not know the track.
    fn first_wall(&self, _: &Flight) -> Option<u32> {
        None
    }
}

/// One picture of the race.
pub struct Moment<'a> {
    pub now: Instant,
    /// Since the race was loaded (s).
    pub time: f32,
    /// What the rules say, now and at the last picture.
    pub view: &'a View,
    pub was: &'a View,
    /// How far the picture is between the last two ticks of the own car, and of what the rules move.
    pub alpha: f32,
    pub flight: f32,
    /// Each player's car as shown.
    pub cars: &'a [&'a CarState],
    /// The player of the first view, and how many views there are.
    pub first: usize,
    pub seats: usize,
    /// Where the views lie across the screen: -1 left to 1 right.
    pub columns: &'a [f32; MAX_PLAYERS],
}

/// A sound to play, for [`crate::sound::Sound::kart`].
#[derive(Clone, Copy, Debug)]
pub struct Noise {
    /// Whom it warns; `None`: it is for all.
    pub seat: Option<usize>,
    pub sound: KartSound,
    pub gain: f32,
    pub pan: f32,
    pub pitch: f32,
}

/// What the modes want to be heard and read.
#[derive(Default)]
pub struct Out {
    pub(super) noises: Vec<Noise>,
    /// For each player: the last sentence, and since when.
    pub(super) notes: Vec<Option<(&'static str, Instant)>>,
}

impl Out {
    pub fn noise(&mut self, n: Noise) {
        // Nobody takes them without a sound device.
        if self.noises.len() < 8 {
            self.noises.push(n);
        }
    }

    /// For two seconds on the display of this player. The context `|Modes|` keeps the words from translating a menu text of
    /// the game.
    pub fn say(&mut self, player: usize, text: &'static str, now: Instant) {
        if let Some(n) = self.notes.get_mut(player) {
            *n = Some((text, now));
        }
    }

    pub fn say_all(&mut self, text: &'static str, now: Instant) {
        self.notes.fill(Some((text, now)));
    }
}

/// A table with a line for each player.
pub struct Board {
    /// Over the names, then over every column.
    pub heads: Vec<String>,
    /// The best first: the player, a colour code before the name, the columns.
    pub rows: Vec<(usize, &'static str, Vec<String>)>,
}

/// The race display of one player.
pub struct Hud<'a> {
    pub player: usize,
    pub now: Instant,
    /// When the race was loaded.
    pub began: Instant,
    pub view: &'a View,
    pub tr: &'a dyn Fn(&str) -> String,
    /// What is printed on the player's item button and jump key.
    pub key: &'a dyn Fn(Job) -> String,
}
