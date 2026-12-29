//! HTTP for OpenTMF and its plugins (docs/PLUGIN-API.md 6.9): one budget per host, shared by every caller in the
//! process (our TMX code and all plugins), URL and address checks, and a single request hop over ureq with system TLS.
//! Redirects are never followed here; callers decide per hop (plugins only to allowed hosts).

mod agent;
pub mod budget;
#[cfg(windows)]
mod connect;
pub mod hop;
pub mod url;

pub use agent::agent;
pub use budget::{Budget, Lane, Permit, Rule};
pub use hop::{Hop, HopError, HopRequest};
