//! System integration of the client: `tmtp://` links, the original's startup parameters, opening `.Gbx`
//! files from the shell, and the per-user registration of both (with backup).
//!
//! Sources:.

pub mod clipboard;
pub mod launch;
pub mod link;
pub mod register;
pub mod registry;
pub mod xdg;

pub use launch::{Launch, Open};
pub use link::{JoinRole, TmtpLink};
