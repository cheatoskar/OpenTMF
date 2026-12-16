use std::fmt;
use std::io;

#[derive(Debug)]
pub enum VideoError {
    Settings(String),
    /// No usable ffmpeg; `searched` lists what was tried.
    FfmpegMissing { searched: Vec<String> },
    FfmpegFailed { exit: Option<i32>, log_tail: String },
    EncoderUnavailable(String),
    Source(String),
    Encode(String),
    Io(io::Error),
    Cancelled,
}

impl fmt::Display for VideoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Settings(s) => write!(f, "invalid export settings: {s}"),
            Self::FfmpegMissing { searched } => write!(
                f,
                "ffmpeg not found (searched: {}). Install ffmpeg or set TMF_FFMPEG / the ffmpeg path in the export settings; \
                 the PNG sequence + WAV export works without it",
                searched.join(", ")
            ),
            Self::FfmpegFailed { exit, log_tail } => {
                write!(f, "ffmpeg failed (exit {exit:?}): {log_tail}")
            }
            Self::EncoderUnavailable(s) => write!(f, "encoder not available: {s}"),
            Self::Source(s) => write!(f, "frame source: {s}"),
            Self::Encode(s) => write!(f, "encoding: {s}"),
            Self::Io(e) => write!(f, "i/o: {e}"),
            Self::Cancelled => write!(f, "export cancelled"),
        }
    }
}

impl std::error::Error for VideoError {}

impl From<io::Error> for VideoError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, VideoError>;
