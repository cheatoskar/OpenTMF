//! Track editor core (no UI): block catalog from the packs, map model with placement rules, and a
//! `.Challenge.Gbx` reader/writer.
//!
//! - [`catalog`]: every `CGameCtnBlockInfo` of an environment (editor folder, footprint, clips,
//!   waypoint type, spawn location).
//! - [`challenge`]: complete file model of a challenge; `parse` / `write`.
//! - [`map`]: editing model on top of [`challenge::Challenge`]: placement, validation, completeness.
//! - [`ids`]: lookback strings and file references.
//! - [`mode_chunk`]: text of the added game modes inside the track file.
//! - [`pieces_chunk`]: own blocks (3D models) inside the track file.
//! - [`terrain`]: painted terrain and its border blocks.
//! - [`puzzle`]: block stock of Puzzle maps and its counters.
//! - [`demo`]: tracks built with the API (probe, tests).

pub mod catalog;
pub mod challenge;
pub mod clips;
pub mod demo;
pub mod ids;
pub mod map;
pub mod mode_chunk;
pub mod pieces_chunk;
pub mod puzzle;
pub mod terrain;

pub use catalog::{BlockCatalog, BlockInfo, WaypointType};
pub use challenge::{Block, Challenge, Dir};
pub use map::{Issue, Map};
pub use puzzle::{Inventory, Puzzle};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Format(String),
    Unsupported(String),
    /// A preserved raw tail (MediaTracker) no longer matches the strings or nodes written before it.
    TailInvalidated,
    Io(String),
    Context(String, Box<Error>),
}

impl Error {
    pub fn context(self, what: impl Into<String>) -> Error {
        Error::Context(what.into(), Box::new(self))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Format(m) => write!(f, "format: {m}"),
            Error::Unsupported(m) => write!(f, "unsupported: {m}"),
            Error::TailInvalidated => f.write_str("MediaTracker data cannot be kept after this edit"),
            Error::Io(m) => write!(f, "io: {m}"),
            Error::Context(c, e) => write!(f, "{c}: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<tmf_replay::gbx::FormatError> for Error {
    fn from(e: tmf_replay::gbx::FormatError) -> Self {
        Error::Format(e.0)
    }
}

impl From<tmf_gbx::Error> for Error {
    fn from(e: tmf_gbx::Error) -> Self {
        Error::Format(e.to_string())
    }
}

impl From<tmf_pak::Error> for Error {
    fn from(e: tmf_pak::Error) -> Self {
        Error::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
