//! Network play between OpenTMF clients, own protocol over UDP (docs/netzspiel.md).
//!
//! - [`server::Server`] and [`client::Client`]: session logic without sockets, clocks or threads; the caller passes
//!   packets and the time in.
//! - [`udp`]: threads and sockets around both.
//! - [`flow::Flow`]: lobby, countdown, race, results; the scoring itself is `tmf_rules::match_rules`.
//! - [`game::Game`]: what is played: session type, modes, conditions, tracks; presets, vote, what goes together.
//! - [`modes`]: what items, collisions, portals and co-op need from the server; a new mode is an entry there.
//! - [`secure`], [`identity`], [`people`], [`invite`], [`known`]: keys instead of accounts, encryption, roles.
//! - [`cup::Table`]: points of several races, also for split screen.
//! - [`interp::RemoteCar`]: what is shown of another player's car.
//! - [`admin`]: running a server from the launcher, the command line or a web page.
//! - [`lan`]: finding open games in the own network. [`ask`]: how servers with a known address are doing.
//! - [`favourites`]: servers the player keeps.
//!
//! Everything received is untrusted: decoding never panics, every buffer has a fixed upper bound.

pub mod addresses;
pub mod admin;
pub mod ask;
pub mod client;
pub mod clock;
pub mod crypto;
pub mod cup;
pub mod favourites;
pub mod flow;
pub mod game;
pub mod identity;
pub mod inputs;
pub mod interp;
pub mod invite;
pub mod known;
pub mod lan;
pub mod limit;
pub mod modes;
pub mod msg;
pub mod name;
pub mod pairing;
pub mod people;
pub mod refusal;
pub mod reliable;
pub mod secure;
pub mod server;
pub mod state;
pub mod stream;
pub mod talk;
pub mod track;
pub mod udp;
pub mod verify;
pub mod walls;
pub mod wire;

/// Raised with every change of the wire format or of the physics (a re-simulated time must come out the same).
pub const PROTOCOL: u16 = 3;
/// Not the original's 2350, so both can run on one machine.
pub const DEFAULT_PORT: u16 = 23600;
/// Below every common path MTU (IPv6 minimum 1280, less inside tunnels such as WireGuard).
pub const MAX_PACKET: usize = 1200;
pub const MAX_PLAYERS: usize = 32;
/// Start places of a cup.
pub const MAX_RACERS: usize = tmf_modes::objects::MAX_GRID;
