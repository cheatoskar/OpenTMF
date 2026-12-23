//! Collisions between cars, and with boxes, for races in which every player has an own simulation (split screen).
//!
//! * [`solver`]: the collisions as a pure function; [`Tuning`] holds every value that decides how a push feels.
//! * [`arena`]: brings the cars of all simulation threads to the same tick.
//! * [`blocks`]: boxes that stop the cars, such as a closed gate, solid for each car on its own.
//! * [`clock`]: the common raster those ticks lie on.
//! * [`share_track`]: wraps the simulations so that the rest of the program sees no difference.
//! * [`net`]: the same between players on different computers.

pub mod arena;
pub mod blocks;
pub mod clock;
mod math;
pub mod net;
mod sim;
pub mod solver;

pub use blocks::Blocks;
pub use sim::{outline, share_track};
pub use solver::{Block, Tuning};
