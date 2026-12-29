//! Every number that decides how car football feels, in one place. Metres, seconds and ticks of 10 ms. The server and all
//! players have to compute with the same ones: raise the version of the mode in `tmf_mp::modes::DEFS` with every change.

use super::Feat;

// ---- the tank

/// A full tank, in ticks of thrust: 3 s.
pub const TANK: u16 = 300;
/// What everybody has at a kickoff.
pub const TANK_AT_KICKOFF: u16 = 100;

// ---- the pads on the ground

/// 12 % of the tank.
pub const SMALL_PAD: u16 = 36;
pub const SMALL_PAD_BACK: u32 = 400;
/// How far from its middle the middle of a car takes it.
pub const SMALL_PAD_REACH: f32 = 2.6;
/// A large one fills the tank.
pub const BIG_PAD_BACK: u32 = 1000;
pub const BIG_PAD_REACH: f32 = 3.6;
/// Who jumps over a pad does not take it.
pub const PAD_REACH_UP: f32 = 1.8;

// ---- thrust and jumps

/// Speed per second along the nose. The game pulls a car down with about 25 m/s².
pub const THRUST: f32 = 44.0;
/// Above this speed the thrust only turns the way of the car.
pub const THRUST_TOP: f32 = 68.0;
/// Speed upwards of the first jump and of the second one in the air. The first alone lasts for a second: time to find the
/// brake, lift the nose and go up on the thrust before the wheels are down again.
pub const JUMP: f32 = 12.5;
pub const SECOND_JUMP: f32 = 10.0;
/// The second one is lost after so long.
pub const SECOND_JUMP_WITHIN: u32 = 150;

// ---- on the walls and under the roof

/// Slower than this along a face a car is not held on it, and from the other speed on with all of its weight.
pub const HELD_FROM: f32 = 7.0;
pub const HELD_FULL: f32 = 15.0;
/// Share of the weight that still pulls it down along the face.
pub const HELD_DOWN: f32 = 0.35;
/// Nobody stays under the roof: from the tick on which a face looks down more than aside a car is held for so long, then
/// less and less, and not at all after the other time. It falls when half of it is gone. Only ground or a wall below its
/// wheels gives it back.
pub const ROOF_HELD: u32 = 45;
pub const ROOF_GONE: u32 = 90;
/// The height of the way off a face from which on it is a roof, and from which on it is a wall.
pub const ROOF_FROM: f32 = -0.7;
pub const WALL_FROM: f32 = -0.3;
/// Ticks for which all wheels may be off the face, and how far the car may be from it.
pub const HELD_ON: u32 = 10;
pub const HELD_NEAR: f32 = 1.5;

// ---- turning in the air, in radians per second

pub const PITCH: f32 = 4.2;
pub const YAW: f32 = 2.4;
pub const ROLL: f32 = 4.5;
/// How fast the car gets there, per second.
pub const TURN_GAIN: f32 = 22.0;
/// Share of the turning that is left after a tick once nobody steers.
pub const TURN_FADE: f32 = 0.93;

// ---- upside down

/// A car that lies on its roof or side for so long is set upright.
pub const ROOF_TICKS: u32 = 100;
/// Slower than this it lies.
pub const ROOF_SPEED: f32 = 6.0;
pub const RIGHTING_HOP: f32 = 9.0;
pub const RIGHTING_TURN: f32 = 5.5;

// ---- the ball

/// It falls slower than a car, so there is time to get under it.
pub const BALL_GRAVITY: f32 = 17.0;
pub const BALL_TOP_SPEED: f32 = 75.0;
pub const GROUND_BOUNCE: f32 = 0.62;
pub const WALL_BOUNCE: f32 = 0.75;
/// Share of the speed that is left after a tick in the air and on the ground.
pub const AIR: f32 = 0.9994;
pub const ROLLING: f32 = 0.9965;
pub const CAR_BOUNCE: f32 = 0.45;
/// Every hit also lifts the ball a little.
pub const LIFT: f32 = 0.08;
/// The ball is round and higher than a car: pushed straight away from where they touch it would always go up.
pub const FLAT: f32 = 0.3;

// ---- the match

/// The ball hangs in the air above the middle until it drops.
pub const KICKOFF_TICKS: u32 = 200;
pub const KICKOFF_HEIGHT: f32 = 9.0;
/// After a goal, before everyone is put back.
pub const CHEER_TICKS: u32 = 250;

// ---- points

/// A shot counts if the ball would be in the goal so soon, and is at least this fast.
pub const SHOT_TICKS: u32 = 300;
pub const SHOT_SPEED: f32 = 12.0;
/// The same player gets the next shot or save after so long.
pub const FEAT_AGAIN: u64 = 200;
/// A goal still belongs to the last attacker if a defender touched the ball so long after.
pub const DEFLECTED: u64 = 300;
/// The pass before a goal.
pub const ASSIST: u64 = 800;

pub const fn points(f: Feat) -> u32 {
    match f {
        Feat::Goal => 10,
        Feat::Assist => 5,
        Feat::Save => 5,
        Feat::Shot => 2,
    }
}
