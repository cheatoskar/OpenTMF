//! Data model of the library (everything serde-capable for the binary cache).

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Environment {
    Stadium,
    Desert,
    Snow,
    Rally,
    Island,
    Coast,
    Bay,
    /// TM2 environment (occurs in old autosave replays).
    Highlands,
    Unknown,
}

impl Environment {
    pub const ALL: [Environment; 9] = [
        Environment::Stadium,
        Environment::Desert,
        Environment::Snow,
        Environment::Rally,
        Environment::Island,
        Environment::Coast,
        Environment::Bay,
        Environment::Highlands,
        Environment::Unknown,
    ];

    /// From the environment name in the header (also the old TMO names Speed/Alpine).
    pub fn from_name(s: &str) -> Environment {
        match s.trim().to_ascii_lowercase().as_str() {
            "stadium" => Environment::Stadium,
            "desert" | "speed" => Environment::Desert,
            "snow" | "alpine" => Environment::Snow,
            "rally" => Environment::Rally,
            "island" => Environment::Island,
            "coast" => Environment::Coast,
            "bay" => Environment::Bay,
            "highlands" => Environment::Highlands,
            _ => Environment::Unknown,
        }
    }

    /// ForeverValidator rejects every Highlands track (docs/INVENTUR.md): nothing offers them.
    pub fn can_be_raced(self) -> bool {
        self != Environment::Highlands
    }

    pub fn name(self) -> &'static str {
        match self {
            Environment::Stadium => "Stadium",
            Environment::Desert => "Desert",
            Environment::Snow => "Snow",
            Environment::Rally => "Rally",
            Environment::Island => "Island",
            Environment::Coast => "Coast",
            Environment::Bay => "Bay",
            Environment::Highlands => "Highlands",
            Environment::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MapType {
    Race,
    Platform,
    Stunts,
    Puzzle,
    Other,
}

impl MapType {
    pub fn from_name(s: &str) -> MapType {
        match s.trim().to_ascii_lowercase().as_str() {
            "race" => MapType::Race,
            "platform" => MapType::Platform,
            "stunts" | "stunt" => MapType::Stunts,
            "puzzle" => MapType::Puzzle,
            _ => MapType::Other,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            MapType::Race => "Race",
            MapType::Platform => "Platform",
            MapType::Stunts => "Stunts",
            MapType::Puzzle => "Puzzle",
            MapType::Other => "Other",
        }
    }
}

/// File metadata with which the incremental index detects changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMeta {
    pub path: String,
    pub size: u64,
    /// Modification time in nanoseconds since 1970 (negative before).
    pub mtime_ns: i64,
}

impl FileMeta {
    pub fn modified(&self) -> SystemTime {
        if self.mtime_ns >= 0 {
            UNIX_EPOCH + Duration::from_nanos(self.mtime_ns as u64)
        } else {
            UNIX_EPOCH - Duration::from_nanos(self.mtime_ns.unsigned_abs())
        }
    }

    pub fn path(&self) -> &Path {
        Path::new(&self.path)
    }

    /// File name without directory.
    pub fn file_name(&self) -> &str {
        self.path.rsplit(['\\', '/']).next().unwrap_or(&self.path)
    }
}

pub fn system_time_to_ns(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos().min(i64::MAX as u128) as i64,
        Err(e) => -(e.duration().as_nanos().min(i64::MAX as u128) as i64),
    }
}

/// Location of the preview JPEG in the file (loaded lazily).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thumbnail {
    pub offset: u64,
    pub len: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapEntry {
    pub file: FileMeta,
    pub uid: String,
    /// Name with TM format codes, as in the file.
    pub name_raw: String,
    /// Name without format codes.
    pub name_clean: String,
    pub environment: Environment,
    pub author: String,
    pub map_type: MapType,
    pub laps: u32,
    /// Raw header thresholds (`Some(0)` is kept). Unit by `map_type`: ms (Race, Puzzle), respawns (Platform),
    /// points (Stunts, higher is better). `None` = attribute absent.
    pub bronze_ms: Option<u32>,
    pub silver_ms: Option<u32>,
    pub gold_ms: Option<u32>,
    /// Author time in ms; `None` when absent or 0.
    pub author_ms: Option<u32>,
    /// Raw `authorscore`: author points (Stunts), respawns (Platform, 0 is valid), time (Puzzle), meaningless on Race.
    pub author_score: Option<u32>,
    pub thumbnail: Option<Thumbnail>,
    /// With own blocks (`<opentmf blocks="own"/>`): times on it are no records.
    pub own_blocks: bool,
}

/// A race with game modes (`<opentmf>` in the header, `tmf_replay::mod_run`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModRun {
    /// Names of the modes with spaces between them.
    pub modes: String,
    /// To show only: it compares with no other time.
    pub time_ms: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayEntry {
    pub file: FileMeta,
    pub map_uid: String,
    /// Time in ms; `None` for replays without a finish and for all with `mods`.
    pub time_ms: Option<u32>,
    /// Player name with format codes (nickname), empty if unknown.
    pub player_raw: String,
    pub player_clean: String,
    pub login: String,
    pub environment: Environment,
    pub map_author: String,
    /// Lies in an `Autosaves` folder.
    pub autosave: bool,
    pub mods: Option<ModRun>,
}

/// Valid GBX file of another class (ghost, clip, campaign ...); not indexed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherEntry {
    pub file: FileMeta,
    pub class_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ErrorKind {
    /// File could not be opened or read.
    Io,
    /// 0 bytes.
    Empty,
    /// Shorter than the header table promises.
    Truncated,
    /// No GBX magic.
    NotGbx,
    /// GBX in text format.
    TextFormat,
    /// GBX version other than 6.
    UnsupportedVersion,
    /// Chunk table implausible.
    BadChunkTable,
    /// Class matches, but the required header chunks are missing or unreadable.
    MissingData,
    /// Path is not valid UTF-8.
    BadPath,
}

impl ErrorKind {
    pub fn label(self) -> &'static str {
        match self {
            ErrorKind::Io => "file unreadable (I/O error)",
            ErrorKind::Empty => "empty file (0 bytes)",
            ErrorKind::Truncated => "truncated (shorter than the header requires)",
            ErrorKind::NotGbx => "not a GBX file (wrong magic)",
            ErrorKind::TextFormat => "GBX in text format",
            ErrorKind::UnsupportedVersion => "GBX version other than 6",
            ErrorKind::BadChunkTable => "chunk table implausible",
            ErrorKind::MissingData => "header chunks missing or unreadable",
            ErrorKind::BadPath => "path not UTF-8",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedEntry {
    pub file: FileMeta,
    pub kind: ErrorKind,
    pub detail: String,
}

/// One record in the cache, one per file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Record {
    Map(MapEntry),
    Replay(ReplayEntry),
    Other(OtherEntry),
    Failed(FailedEntry),
}

impl Record {
    pub fn file(&self) -> &FileMeta {
        match self {
            Record::Map(e) => &e.file,
            Record::Replay(e) => &e.file,
            Record::Other(e) => &e.file,
            Record::Failed(e) => &e.file,
        }
    }
}
