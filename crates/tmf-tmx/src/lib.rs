//! TrackMania Exchange client: search and download tracks and replays, mod packs and music a track points to.
//!
//! Read only (nothing is ever uploaded), neutral `User-Agent`, a pause between requests, answers and files
//! cached under our own data folder (`tmf-paths`), never below `Documents\TrackMania`.

pub mod api;
pub mod cache;
pub mod http;
pub mod maniacode;
pub mod modpack;
pub mod site;
#[cfg(feature = "textures")]
pub mod textures;

pub use api::{Environment, Page, ReplayInfo, Search, TrackInfo, Tmx};
pub use cache::Dirs;
pub use http::{Http, HttpError, Response, UreqHttp};
pub use modpack::{ModPack, ModPackRef, Prepared, fetch_skins, fetch_track_files, mod_pack_ref, prepare, prepare_music};
pub use site::{PageLink, Site, TrackRef};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Http(HttpError),
    /// The server answered, but not with what the API promises.
    Protocol(String),
    /// The track or replay does not exist (HTTP 404, empty answer).
    NotFound(String),
    Io(String),
    /// The input is not a track id, a TMX link or a known address.
    BadInput(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Http(e) => write!(f, "{e}"),
            Error::Protocol(s) | Error::NotFound(s) | Error::Io(s) | Error::BadInput(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Error {}

impl From<HttpError> for Error {
    fn from(e: HttpError) -> Self {
        Error::Http(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}
