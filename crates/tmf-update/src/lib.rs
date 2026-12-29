//! Update check of OpenTMF against the latest GitHub release of its repository (own feature, not from the original
//! game). Shared by the Android app (`tmf-client/src/update.rs`); the PC launcher has the same logic in
//! `tmf-launcher/src/update` and can move onto this crate.

pub mod net;
pub mod packages;
pub mod release;
pub mod semver;
pub mod sums;

pub use release::{Asset, Release, Source};
pub use semver::Version;
