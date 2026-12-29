//! Collisions between players on different computers. Every player simulates only the own car, so nobody ever has all cars
//! of the same moment:
//!
//! * [`Bumper`] (every client) pushes the own car at once, against the other cars continued to the own tick.
//! * [`Referee`] (server, no track physics) looks at the states of both cars around the contact and decides one common
//!   push for each contact.
//! * The client replaces its guess by the decision within a few ticks.
//!
//! A hit is one event and is decided by the server's own calculation. Leaning on each other is a soft force that both
//! clients compute on their own, and so is a second hit right after one; the server only evens out what one lost and the
//! other did not get.
//!
//! The owner of a car is always right about where it is: nothing here moves a car, only its speed changes, and the track
//! physics decides what comes of it. No clock and no sockets: the caller passes ticks and messages in. All players drive
//! the same car model, so equal masses are assumed.
//!
//! Ticks are session time / 10 ms on the server's clock, for all cars alike. A client's tick must count up evenly with its
//! simulation; a clock correction belongs into a restart, not into a race.

mod client;
mod history;
mod server;

use tmf_scene::{CarBody, CarMotion, Ellipsoid};

pub use client::Bumper;
pub use server::Referee;

use crate::math::matrix;
use crate::solver::Shape;

/// What every client sends of its own car, about 30 times a second. Loss, repetition and any order are fine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    pub car: u8,
    /// `motion` is the one at the start of this tick, before [`Bumper::step`].
    pub tick: u64,
    /// Counts restarts, respawns and jumps (portals): the car is solid again only after it was clear of the others.
    pub life: u8,
    /// Without a sent spin leave it 0: it is then taken from the rotations.
    pub motion: CarMotion,
    /// At least three wheels on the ground.
    pub grounded: bool,
    /// On the track and not finished. Others are no obstacle.
    pub racing: bool,
}

/// What a client says about a contact it felt. Goes to the server only, with every [`State`] while [`Bumper::touches`]
/// returns it; loss, repetition and any order are fine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub car: u8,
    pub other: u8,
    /// Of `car` and `other`.
    pub lives: [u8; 2],
    /// Tick of the first push: later states of `car` contain it.
    pub start: u64,
    /// It was a hit, which the server has to decide.
    pub hit: bool,
    /// Tick up to which `lean` counts.
    pub at: u64,
    /// Speed `car` got from `other` in these lives (m/s): by leaning and by hits, corrected by the decisions. Only the
    /// `lean` pushes of the server are not counted.
    pub lean: [f32; 3],
}

/// Change of a car's motion.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Push {
    pub velocity: [f32; 3],
    /// Radians per second.
    pub spin: [f32; 3],
}

/// The server's decision, for the two cars concerned. Has to arrive (reliable channel); the order does not matter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Judgement {
    /// Counts up; a repeated one is ignored.
    pub number: u32,
    pub tick: u64,
    /// The first one has the lower number.
    pub cars: [u8; 2],
    pub lives: [u8; 2],
    /// Whole push of the hit; for `lean` what each car still has to get so that nothing of the momentum is lost. A push of 0: there was no hit.
    pub pushes: [Push; 2],
    pub lean: bool,
}

/// The collision body of the car model, for a server without game files. A client reads it from its simulation
/// ([`crate::outline`]); the server takes the one of the first player who sends a valid one, on a
/// Stadium track only one of the Stadium car's size.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    /// In car space.
    pub ellipsoids: Vec<Ellipsoid>,
    pub body: CarBody,
}

impl Outline {
    pub const MAX_ELLIPSOIDS: usize = 16;

    /// Whether this can be the Stadium car: its size, how much of it is solid, and how it turns. So nobody can give all cars
    /// a larger or an emptier body than they have. `tmf-client` holds the real one against it (`the_server_knows_the_car`).
    pub fn is_stadium_car(&self) -> bool {
        let half = |e: &Ellipsoid, axis: usize| {
            let axes = matrix(e.rotation.map(f64::from));
            (0..3).map(|i| (axes[axis][i] * f64::from(e.radii[i])).powi(2)).sum::<f64>().sqrt()
        };
        let reach = |side: f64, axis: usize| self.ellipsoids.iter().map(|e| side * f64::from(e.center[axis]) + half(e, axis)).fold(f64::MIN, f64::max);
        let near = |v: f64, is: f64, off: f64| (v - is).abs() <= off;
        let size = [(1.07, 1.07), (0.01, 1.17), (1.93, 2.15)].iter().enumerate().all(|(a, (low, high))| near(reach(-1.0, a), *low, 0.03) && near(reach(1.0, a), *high, 0.03));
        let solid: f64 = self.ellipsoids.iter().map(|e| e.radii.iter().map(|r| f64::from(*r)).product::<f64>()).sum();
        let b = &self.body;
        let turns = b.inverse_inertia.iter().zip([0.48, 0.48, 1.2]).all(|(v, is)| near(f64::from(*v), is, 0.01));
        let middle = b.center_of_mass.iter().zip([0.0, 0.44, 0.29]).all(|(v, is)| near(f64::from(*v), is, 0.02));
        size && near(solid, 1.63, 0.03) && turns && middle && near(f64::from(b.mass), 1.0, 0.01) && near(f64::from(b.max_angular_speed), 100.0, 1.0)
    }

    /// `None` for values no car has: the outline comes from another computer.
    pub fn shape(&self) -> Option<Shape> {
        let within = |v: &[f32], low: f32, high: f32| v.iter().all(|x| (low..=high).contains(x));
        let part = |e: &Ellipsoid| {
            let turn = e.rotation.iter().map(|x| x * x).sum::<f32>();
            within(&e.center, -4.0, 4.0) && within(&e.radii, 0.05, 4.0) && (0.98..=1.02).contains(&turn)
        };
        let b = &self.body;
        let sound = (1..=Self::MAX_ELLIPSOIDS).contains(&self.ellipsoids.len())
            && self.ellipsoids.iter().all(part)
            && within(&[b.mass], 1.0, 1e5)
            && within(&b.inverse_inertia, 0.0, 10.0)
            && within(&b.center_of_mass, -4.0, 4.0)
            && within(&[b.max_angular_speed], 0.0, 1e4);
        sound.then(|| Shape::new(self.ellipsoids.clone(), self.body))
    }
}

/// Every value that is about the line between the players. How a hit feels is in [`crate::Tuning`]. Server and clients
/// need the same values of both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetTuning {
    /// Time a state takes from player to player (ms) up to which pushes have full strength. For two players that is half
    /// of the sum of their pings, and some 20 ms more for jitter and the 10 ms raster at both ends.
    pub full_until_ms: f64,
    /// From here on the two cars drive through each other. In between the pushes get weaker.
    pub off_from_ms: f64,
    /// Ticks in which a correction is worked in.
    pub blend_ticks: u32,
    /// Most speed one correction changes (m/s).
    pub max_correction: f64,
    /// Stiffness of leaning: natural frequency times delay. Above 1 the cars start to shake.
    pub lean_stiffness: f64,
    /// Damping ratio of leaning.
    pub lean_damping: f64,
    /// Most acceleration leaning gives (m/s²).
    pub lean_limit: f64,
}

impl Default for NetTuning {
    fn default() -> NetTuning {
        NetTuning {
            full_until_ms: 130.0,
            off_from_ms: 200.0,
            blend_ticks: 8,
            max_correction: 60.0,
            lean_stiffness: 0.7,
            lean_damping: 0.6,
            lean_limit: 40.0,
        }
    }
}

impl NetTuning {
    /// Share of the full push for a delay between the two players.
    pub fn strength(&self, delay_ms: f64) -> f64 {
        ((self.off_from_ms - delay_ms) / (self.off_from_ms - self.full_until_ms).max(1.0)).clamp(0.0, 1.0)
    }
}

/// Speed change from which on a contact is a hit (m/s); below it is leaning.
const HIT: f64 = 0.5;
/// Two contacts at most this many ticks apart in the view of two computers are the same one.
const SAME_CONTACT: u64 = 25;
/// A contact is over after this many ticks without touching.
const PARTED: u64 = 12;
