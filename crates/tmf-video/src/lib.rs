#![allow(clippy::chunks_exact_to_as_chunks)]
//! Video export for the Rust client: the game's "Shoot video" with MP4 instead of AVI.
//!
//! GPU-agnostic core: a [`FrameSource`] (implemented by the renderer) renders sub-frames at
//! deterministic times; they are summed in f32, converted once and encoded on a worker thread
//! by an external ffmpeg (MP4, AAC) or written as PNG + WAV. See `NOTIZEN.md`.

pub mod accum;
pub mod audio;
pub mod encoder;
pub mod error;
pub mod export;
pub mod ffmpeg;
pub mod half;
pub mod params;
pub mod prefs;
pub mod settings;
pub mod source;
pub mod timing;
pub mod worker;

pub use accum::{Accumulator, OutputFormat};
pub use audio::{AudioTrack, WavFormat, write_wav};
pub use encoder::{EncodeSummary, PngSequenceEncoder, VideoEncoder, open_encoder, open_encoder_or_fallback};
pub use error::{Result, VideoError};
pub use export::{Export, ExportControl, ExportReport, Progress, run_export};
pub use ffmpeg::{FfmpegEncoder, FfmpegInfo};
pub use params::{VideoParams, free_output};
pub use prefs::{PackVideo, UsePreset, VideoPrefs};
pub use settings::{
    BitDepth, Codec, Container, EncoderChoice, ExportSettings, MotionBlur, Preset, Rational, RateControl, ShutterPhase,
};
pub use source::{ConvertSpec, Encoding, FrameBuffer, FrameFormat, FrameSource, PixelFormat};
pub use timing::{FramePlan, SubFrame};
