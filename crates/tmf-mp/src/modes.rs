//! What a mode needs from a server, in one place: [`Def`]. A new mode adds an entry to [`DEFS`] and a file here; packets,
//! session and client stay as they are, because everything a mode has to say goes through one channel as bytes that only
//! the mode itself reads.
//!
//! - From every client the server gets the car states ([`Stamped`]) and, if the mode has any, its own messages.
//! - The mode answers through [`Out`]: to everybody, to one player, or as a picture of which only the newest counts.
//! - Who joins later gets [`ServerMode::news`].
//!
//! Everything that arrives is untrusted, on both sides. A message is at most [`MAX_BYTES`] long; the server limits how
//! many a player may send. Two sides only play together with the same [`Def::version`]: raise it whenever a byte, a rule
//! or a number both sides compute with changes. An older client is told so when the track is announced.

pub mod collision;
pub mod portal;
pub mod rules;

use crate::MAX_PLAYERS;
use crate::flow::Mode;
use crate::state::Stamped;
use crate::walls::Solid;
use crate::wire::{Reader, Wire, Writer};
use std::sync::Arc;
use tmf_modes::cubes::Placed;
use tmf_modes::objects::Course;
use tmf_modes::options::Options;

/// One message of a mode.
pub const MAX_BYTES: usize = 1000;
/// Modes in one game.
pub const MAX_MODES: usize = 8;
pub const MAX_NAME: usize = 16;

/// What a mode is started with, once per race.
pub struct Setup<'a> {
    pub session: Mode,
    pub course: &'a Course,
    pub options: Options,
    /// Session time of the start signal.
    pub start_ms: u64,
    pub seed: u64,
    /// A track in Stadium, whose car the server knows.
    pub stadium: bool,
    /// The faces of the track, if the server knows them.
    pub walls: Option<Arc<Solid>>,
    /// Who plays for whom and who only watches, of every seat, where that is drawn ([`crate::lineup`]).
    pub teams: Option<Teams>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Teams {
    pub of: [Option<u8>; MAX_PLAYERS],
    pub sits: [bool; MAX_PLAYERS],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Out {
    pub all: Vec<Vec<u8>>,
    pub one: Vec<(u8, Vec<u8>)>,
    /// Only the newest counts; may get lost.
    pub latest: Option<Vec<u8>>,
}

/// The server's half of a mode. Lives for one race; players are their session numbers (below [`crate::MAX_PLAYERS`]).
pub trait ServerMode: Send {
    /// Takes part from now on, or again.
    fn enter(&mut self, _player: u8, _out: &mut Out) {}
    /// Watches, has lost the connection or is gone for good.
    fn leave(&mut self, _player: u8, _gone: bool, _out: &mut Out) {}
    /// Newer than all before from this player, already checked for its time.
    fn state(&mut self, _player: u8, _s: &Stamped, _now_ms: u64) {}
    /// The clock of a player's run starts at `_start_ms` (session time), which may lie ahead. The low byte of `_run` is
    /// [`Stamped::run`].
    fn run_started(&mut self, _player: u8, _run: u16, _start_ms: u64, _out: &mut Out) {}
    fn finished(&mut self, _player: u8, _time_ms: u32) {}
    /// Goes to the spectators by their own wish, or wants to play again.
    fn sits(&mut self, _player: u8, _sits: bool) {}
    /// Of a match that [`ServerMode::is_over`]: the team that has won, and the points of a player.
    fn result(&self) -> Option<(Option<u8>, [u32; MAX_PLAYERS])> {
        None
    }
    /// `Err` counts as a broken packet of that player.
    fn message(&mut self, _player: u8, _data: &[u8], _now_ms: u64, _out: &mut Out) -> Wire<()> {
        Ok(())
    }
    /// Every few milliseconds.
    fn tick(&mut self, _now_ms: u64, _out: &mut Out) {}
    /// The match is decided and has been looked at: the race may end.
    fn is_over(&mut self, _now_ms: u64) -> bool {
        false
    }
    /// The portals, if this mode keeps them; the others are given them before the race.
    fn board(&self) -> Option<Placed> {
        None
    }
    fn set_board(&mut self, _: &Placed) {}
    /// Everything a player has to know who sees nothing yet.
    fn news(&self) -> Vec<Vec<u8>> {
        Vec::new()
    }
}

pub struct Def {
    /// As in track files and in [`crate::game::Modes`].
    pub name: &'static str,
    pub version: u8,
    /// Cars are moved by it, so a finish cannot be driven again from its inputs alone.
    pub moves_cars: bool,
    /// Numbers both sides compute with, as text; part of the digest a client confirms before the start.
    pub numbers: fn() -> String,
    pub start: fn(&Setup) -> Box<dyn ServerMode>,
}

pub static DEFS: [Def; 6] = [
    // Boxes, projectiles, traps and hits are decided by the server from the states of all cars at one common time.
    Def { name: "items", version: 3, moves_cars: true, numbers: String::new, start: rules::items },
    // The same for plates, gates and joins.
    Def { name: "coop", version: 1, moves_cars: true, numbers: String::new, start: rules::coop },
    // Every client pushes its own car at once, the server settles each hit.
    Def { name: "collision", version: 1, moves_cars: true, numbers: collision::numbers, start: collision::start },
    // The server keeps the board of placed gates; going through one is the own client's business.
    Def { name: "portal", version: 1, moves_cars: true, numbers: String::new, start: portal::start },
    // The server alone moves the ball, from the states of all cars at one common time.
    Def { name: "football", version: 4, moves_cars: true, numbers: String::new, start: rules::football },
    // The server says when a gate or lift starts to move; every client moves its own by whole numbers, for its own car.
    Def { name: "machines", version: 2, moves_cars: true, numbers: String::new, start: rules::machines },
];

/// Before the race: one mode keeps the portals, others let things go through them.
pub fn share_board<'a>(all: impl Iterator<Item = &'a mut Box<dyn ServerMode>>) {
    let mut all: Vec<_> = all.collect();
    if let Some(b) = all.iter().find_map(|m| m.board()) {
        all.iter_mut().for_each(|m| m.set_board(&b));
    }
}

pub fn def(name: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.name == name)
}

/// A mode as the server announces it with a track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub version: u8,
}

impl Tag {
    pub fn of(d: &Def) -> Tag {
        Tag { name: d.name.into(), version: d.version }
    }

    /// Whether this program can take part.
    pub fn is_known(&self) -> bool {
        def(&self.name).is_some_and(|d| d.version == self.version)
    }

    pub(crate) fn write(&self, w: &mut Writer) {
        w.text(&self.name, MAX_NAME).u8(self.version);
    }

    pub(crate) fn read(r: &mut Reader) -> Wire<Tag> {
        Ok(Tag { name: r.text(MAX_NAME)?, version: r.u8()? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Modes;

    #[test]
    fn every_mode_that_can_be_chosen_has_its_entry() {
        for name in Modes::NAMES {
            assert!(def(name).is_some(), "{name}");
        }
        assert!(DEFS.iter().all(|d| Modes::NAMES.contains(&d.name) && d.name.len() <= MAX_NAME));
    }

    #[test]
    fn another_version_is_another_mode() {
        let t = Tag::of(&DEFS[0]);
        assert!(t.is_known());
        assert!(!Tag { version: t.version + 1, ..t.clone() }.is_known() && !Tag { name: "chess".into(), ..t }.is_known());
    }

    /// Whatever arrives: an error or not, but never a panic, and the mode goes on.
    #[test]
    fn garbage_for_every_mode() {
        let course = Course::parse("opentmf-mode 2\nitembox 0 0 0\nplate 0 0 9 0 8 4 1 hold\ngate 0 0 90 0 8 4 1 iris\nlift 0 0 50 0 8 8 0 5 0 5 beat 1 1").unwrap();
        for d in &DEFS {
            let mut m = (d.start)(&Setup { session: Mode::Cup, course: &course, options: Options::default(), start_ms: 1000, seed: 1, stadium: false, walls: None, teams: None });
            let mut out = Out::default();
            (0..3).for_each(|p| m.enter(p, &mut out));
            let mut x = 77u32;
            for n in 0..20_000u64 {
                let bytes: Vec<u8> = (0..x % 90)
                    .map(|_| {
                        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                        (x >> 16) as u8 % if n % 2 == 0 { 255 } else { 5 }
                    })
                    .collect();
                x = x.wrapping_add(1);
                let _ = m.message((n % 3) as u8, &bytes, 1000 + n, &mut out);
                m.tick(1000 + n, &mut out);
                assert!(out.all.iter().chain(out.one.iter().map(|(_, b)| b)).chain(&out.latest).all(|b| !b.is_empty() && b.len() <= MAX_BYTES), "{}", d.name);
                out = Out::default();
            }
        }
    }
}
