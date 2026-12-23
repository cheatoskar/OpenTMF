//! Between a page and the server it manages. The requests, their limits and everything about games are `tmf_mp::admin`
//! and `tmf_mp::game`; here are only the ways they travel and what the forms have in common.
//!
//! - [`Link`]: a page speaks to a server through this, wherever the server runs.
//! - [`lines`]: the way to a server the launcher runs itself, over the standard streams: no port is open for it, and the
//!   server ends when the launcher is gone.
//! - [`form`]: words and checks for the fields.

pub mod form;
pub mod lines;

use tmf_mp::admin::{Reply, Request};

/// `Err`: the way is broken; what the server refuses is a [`Reply::Error`].
pub trait Link: Send {
    fn call(&mut self, request: &Request) -> Result<Reply, String>;
    /// `step` hears how many bytes are on their way.
    fn upload(&mut self, name: &str, bytes: &[u8], step: &mut dyn FnMut(usize)) -> Result<Reply, String>;
}
