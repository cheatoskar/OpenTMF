//! What a program without the additional modes takes part in over the network: games and tracks as the original has them.
//! A server may go over to any other game after a vote or with its next track, so this is asked again for each of them.

use std::path::Path;

use tmf_mp::flow::Mode;
use tmf_mp::game::{Game, Modes, Preset, Sessions, presets};
use tmf_mp::msg::TrackOffer;
use tmf_mp::track::Track;

pub const NEEDS_MODS: &str = "This game needs OpenTMF with mods.";
pub const TRACK_NEEDS_MODS: &str = "This track needs OpenTMF with mods.";

/// The session types of the original.
pub const SESSIONS: Sessions = Sessions { timeattack: true, rounds: true, cup: false, coop: false };

/// `mods`: the program has the additional modes.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub mods: bool,
}

/// Of this program.
pub const RULES: Rules = Rules { mods: cfg!(feature = "mods") };

impl Rules {
    pub fn session(self, m: Mode) -> bool {
        self.mods || SESSIONS.has(m)
    }

    /// A server as far as it is known before joining. `None`: it does not say which modes it plays.
    pub fn server(self, session: Mode, modes: Option<Modes>) -> bool {
        self.mods || self.session(session) && modes.is_none_or(|m| m.is_empty())
    }

    pub fn game(self, g: &Game) -> bool {
        self.mods || self.session(g.session) && g.modes.is_empty() && g.race_options().is_default()
    }

    /// The game with this track, in the server's words: also modes nobody here knows count.
    pub fn offer(self, o: &TrackOffer) -> bool {
        self.mods || self.session(o.mode) && o.modes.is_empty() && !o.model && o.options.is_default()
    }

    /// A track to open a game with. The others drive on its own blocks and with its modes.
    pub fn track(self, t: &Track) -> bool {
        self.mods || t.needed_modes().is_empty() && !t.model && !self.has_own_blocks(&t.path)
    }

    /// The original leaves the own blocks of a track out: alone that is the track as the game has it, among others not.
    pub fn has_own_blocks(self, track: &Path) -> bool {
        !self.mods && std::fs::read(track).is_ok_and(|f| !matches!(tmf_editor::pieces_chunk::read(&f), Ok(None)))
    }

    pub fn presets(self) -> Vec<Preset> {
        presets().into_iter().filter(|p| self.game(&p.game)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: Rules = Rules { mods: false };
    const MODS: Rules = Rules { mods: true };

    #[test]
    fn the_original_plays_only_its_own_games() {
        let names: Vec<String> = ORIGINAL.presets().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Time Attack", "Rounds"]);
        assert_eq!(MODS.presets().len(), presets().len());
        for n in Modes::NAMES {
            let g = Game { modes: Modes::named([n]).unwrap(), ..Game::default() };
            assert!(!ORIGINAL.game(&g) && MODS.game(&g), "{n}");
        }
        let mut g = Game::default();
        assert!(ORIGINAL.game(&g));
        g.items = Some(String::new());
        assert!(!ORIGINAL.game(&g), "changed options are no plain game");
    }

    #[test]
    fn servers_are_shown_by_the_game_they_play_now() {
        let items = Modes { items: true, ..Modes::default() };
        for (session, modes, shown) in [(Mode::TimeAttack, Some(Modes::default()), true), (Mode::Rounds, None, true), (Mode::Rounds, Some(items), false), (Mode::Cup, None, false), (Mode::Coop, Some(Modes::default()), false)] {
            assert_eq!(ORIGINAL.server(session, modes), shown, "{session:?} {modes:?}");
            assert!(MODS.server(session, modes));
        }
    }
}
