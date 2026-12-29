//! Map and replay library for the Rust client.
//!
//! Reads only the GBX header chunks (never the body) of maps and replays, keeps them in an
//! incremental binary cache and answers menu queries in memory. Goal: start in
//! milliseconds, because only new or changed files (path, size, mtime) are read.
//!
//! ```no_run
//! use tmf_library::{Library, MapQuery, Environment, default_roots, default_cache_path};
//! let lib = Library::open(&default_roots(), &default_cache_path());
//! let q = MapQuery { environment: Some(Environment::Stadium), text: Some("tech".into()), ..Default::default() };
//! for m in lib.query_maps(&q).iter().take(10) {
//!     println!("{} ({} Replays)", m.name_clean, lib.replays_for_map(&m.uid).len());
//! }
//! ```

pub mod autosaves;
pub mod bests;
mod cache;
mod campaign;
#[cfg(feature = "campaign-folders")]
pub mod campaign_folders;
pub mod cups;
mod extract;
pub mod gbx;
mod library;
mod model;
pub mod records;
mod scan;
pub mod search;
mod text;
mod tree;

pub use campaign::{
    Campaign, CampaignFile, CampaignScan, Group, GroupIdents, Series, TrackRef, campaigns, campaigns_in, campaigns_whole_in,
    default_campaign_cache_path, official_campaigns_dir, parse_campaign,
};
pub use cache::{FORMAT_VERSION, default_cache_path};
pub use extract::{challenge_name, file_stem, is_autosave, is_try, read_record, record_from_window};
pub use library::{
    Autosaves, Library, MapQuery, MapSort, OpenOptions, ReplayQuery, ReplaySort, default_roots,
};
pub use model::*;
pub use scan::{CacheStatus, ScanReport};
pub use text::{strip_format_codes, url_decode};
pub use tree::{DirListing, FolderEntry, ListOptions, MapRow, display_path};
