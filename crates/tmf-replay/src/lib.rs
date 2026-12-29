//! Ghosts, checkpoint splits and own replays for the Rust client.
//!
//! - [`ghost`]: [`GhostTrack`] per tick from a replay (re-simulated, background [`GhostLoader`]) or
//!   from the replay's recorded samples; `pose_at` interpolates.
//! - [`splits`]: split differences to a reference run for the HUD.
//! - [`writer`]: `.Replay.Gbx` from a live run's inputs; [`recorder`]: [`RunRecorder`] + autosave.
//! - [`records`]: local best times per track ([`RecordStore`]).
//! - [`imported`]: ghosts of other replays inside a clip
//! - [`clip`]: a replay's own MediaTracker clip (read, write back)
//! - [`file`], [`gbx`], [`samples`]: replay format (read/write); [`conformance`]: shape and
//!   consistency checks against the game's files.
//!
//! Feature `physics` (default) enables everything that needs the ForeverValidator shim: re-simulated
//! ghosts ([`GhostLoader`], `GhostTrack::from_replay`), [`writer`] and [`recorder`].

pub mod clip;
pub mod conformance;
pub mod extract;
pub mod file;
pub mod gbx;
pub mod ghost;
pub mod imported;
pub mod legacy;
pub mod mod_run;
#[cfg(feature = "physics")]
pub mod recorder;
#[cfg(feature = "physics")]
pub mod recorded;
pub mod records;
#[cfg(feature = "physics")]
pub mod roundtrip;
pub mod samples;
pub mod splits;
#[cfg(feature = "physics")]
pub mod tries;
#[cfg(feature = "physics")]
pub mod writer;

pub use file::{MapInfo, ReplayFile};
#[cfg(feature = "physics")]
pub use ghost::GhostLoader;
pub use ghost::{GhostPose, GhostSource, GhostTick, GhostTrack, Progress, SplitRecorder};
#[cfg(feature = "physics")]
pub use recorder::{FinishedRun, RecorderError, ReplayStore, RunRecorder};
pub use records::{RecordStore, RecordUpdate, RunRecord};
pub use splits::{SplitComparer, SplitDelta};
#[cfg(feature = "physics")]
pub use writer::{
    GAME_EXE_VERSION, Player, ReplayOrigin, RunData, TOOL_NAME, TOOL_VERSION, WriteOptions,
    default_vehicle, write_mod_replay, write_replay, write_replay_with, write_replay_with_checkpoint_stunts,
};
