//! Minimal GBX reader for TrackMania United/Nations Forever and texture loading from the packs.
//!
//! - [`gbx`]: header, reference table, body (LZO), chunk iteration
//! - [`ident`]: older class/chunk ids (`0x24003xxx`) and the track identity from the header
//! - [`archive`]: generic node/chunk reader for (encrypted) pack files with decryption feedback
//! - [`feedback`]: bitmap-only feedback parser (kept for [`bitmap`])
//! - [`bitmap`]: CPlugBitmap -> image file -> [`Image`]
//! - [`image`]: DDS (raw BCn), TGA/JPG/PNG -> RGBA8
//! - [`catalog`]: plain names of hashed pack files
//! - [`challenge`]: Stunts time limit and author score from the challenge body
//! - [`mediatracker`]: MediaTracker clips, tracks and blocks in challenges/replays/clips (inventory and decoding)
//! - [`mediatracker_write`]: serialiser for decoded clips (`.Clip.Gbx`, clip nodes of replays)
//! - [`light`]: `CPlugLight` (`*.Light.Gbx`) and the light nodes of vehicle solids
//! - [`weathers`]: day-time light gradients and fog (`CMotionManagerWeathers`/`CFuncWeather`)
//! - [`packlightmap`]: lightmap mood constants (`CHmsPackLightMap`/`CHmsPackLightMapMood`)
//! - [`skin`], [`decoration`]: `CGameSkin` with a mood's remap folder, `CGameCtnDecorationMood`

pub mod archive;
pub mod bitmap;
pub mod catalog;
pub mod challenge;
pub mod collection;
pub mod decoration;
pub mod feedback;
pub mod gbx;
pub mod ident;
pub mod image;
pub mod light;
pub mod mediatracker;
pub mod mediatracker_write;
pub mod packlightmap;
pub mod skin;
pub mod solid;
pub mod weathers;

pub use bitmap::{BitmapLoader, ResolvedBitmap, load_bitmap};
pub use catalog::PathCatalog;
pub use challenge::{ChallengeParameters, CustomMusic, challenge_comments, challenge_parameters, custom_music, scenario_parameters};
pub use gbx::{ChunkCursor, Cursor, ExternalRef, Gbx, Header, RefTable};
pub use image::{Format, Image};
pub use mediatracker::{MediaBlock, MediaClip, MediaClips, MediaInventory, MediaTrack, media_clips, media_inventory};
pub use mediatracker_write::{ClipBytes, write_clip_file, write_clip_node, write_group_node};

/// Error while reading GBX files and images.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Pak(#[from] tmf_pak::Error),
    #[error("data ends prematurely at offset {0}")]
    Truncated(usize),
    #[error("GBX-Format: {0}")]
    Format(String),
    #[error("image: {0}")]
    Image(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("not a CPlugBitmap: {0}")]
    NotBitmap(String),
    #[error("no image: {0}")]
    NoImage(String),
    #[error("image file not found: {0}")]
    ImageNotFound(String),
    #[error("not supported: {0}")]
    Unsupported(String),
}

impl Error {
    /// Coarse error cause, for grouping in statistics.
    pub fn kind(&self) -> &'static str {
        match self {
            Error::Pak(tmf_pak::Error::Decode(_)) => "decrypt/unpack",
            Error::Pak(_) => "pak access",
            Error::Truncated(_) | Error::Format(_) => "GBX-Format",
            Error::Image(_) => "image format",
            Error::NotFound(_) => "bitmap not found",
            Error::NotBitmap(_) => "not a CPlugBitmap",
            Error::NoImage(_) => "no image (procedural/render target)",
            Error::ImageNotFound(_) => "image file neither in the pak nor in GameData",
            Error::Unsupported(_) => "unsupported format",
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
