//! Chat and ballots in words both sides share. They travel as [`crate::admin::Request`] and [`crate::admin::Reply`], and
//! only to who has asked with [`crate::admin::Request::Listen`]: programs from before there was a chat end the
//! connection at a reply they do not know.

use crate::game::Game;
use crate::modes::Tag;
use crate::name::is_visible;
use serde::{Deserialize, Serialize};

/// Longest line, format codes included.
pub const MAX_CHARS: usize = 120;

const CHAT: &str = "chat";
const BALLOT: &str = "ballot";
const PANEL: &str = "panel";
const VERSION: u8 = 1;

/// Refusals of the server ([`crate::admin::Reply::Error`]); the first three are the original's words.
pub const NO_BALLOTS: &str = "this vote is disabled.";
pub const BALLOT_ON: &str = "Already waiting for a vote";
pub const NOT_NOW: &str = "Callvote not allowed";
pub const NO_BALLOT: &str = "there is no vote on";
pub const TOO_SOON: &str = "only one vote in three minutes";
pub const JUST_ENDED: &str = "the last vote has only just ended";
pub const NO_CHAT: &str = "there is no chat on this server";
pub const TOO_FAST: &str = "too many lines, wait a moment";
pub const NO_LINE: &str = "a line has 1 to 120 visible characters";
/// The whole line; in turn out of the matches and in again.
pub const AFK: &str = "/afk";
pub const NO_TEAMS: &str = "nobody is drawn into teams here";
pub const NO_BUTTON: &str = "there is no such button any more";
pub const TOO_MANY_CLICKS: &str = "too many clicks, wait a moment";

pub fn refuses_line(text: &str) -> bool {
    [NO_CHAT, TOO_FAST, NO_LINE].contains(&text)
}

pub fn refuses_ballot(text: &str) -> bool {
    [NO_BALLOTS, BALLOT_ON, NOT_NOW, NO_BALLOT, TOO_SOON, JUST_ENDED].contains(&text)
}

/// Nothing the player has to read about.
pub fn refuses_click(text: &str) -> bool {
    [NO_BUTTON, TOO_MANY_CLICKS].contains(&text)
}

/// What is switched on, told in [`crate::msg::Welcome::modes`] besides the modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Switches {
    pub chat: bool,
    pub ballots: bool,
    /// The server shows something at the edge of the screen ([`crate::panel`]).
    pub panels: bool,
}

impl Switches {
    pub fn tags(self) -> impl Iterator<Item = Tag> {
        [(self.chat, CHAT), (self.ballots, BALLOT), (self.panels, PANEL)].into_iter().filter(|(on, _)| *on).map(|(_, name)| Tag { name: name.into(), version: VERSION })
    }

    pub fn of(tags: &[Tag]) -> Switches {
        let has = |name: &str| tags.iter().any(|t| t.name == name && t.version == VERSION);
        Switches { chat: has(CHAT), ballots: has(BALLOT), panels: has(PANEL) }
    }

    pub fn any(self) -> bool {
        self.chat || self.ballots || self.panels
    }
}

/// One line of visible characters; may be empty or longer than [`MAX_CHARS`].
pub fn clean(raw: &str) -> String {
    let kept: String = raw.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| is_visible(*c)).collect();
    kept.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// What a ballot is about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    /// The next track now.
    Next,
    /// Another game after this one.
    Game(Game),
}

/// A ballot that is on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ballot {
    pub what: Motion,
    /// Who called it; `None`: gone since.
    pub by: Option<u8>,
    pub yes: u8,
    pub no: u8,
    /// On the server's clock.
    pub ends_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_visible_text() {
        assert_eq!(clean(" Hi\r\n$f00there \u{202e}\u{200b}\t! "), "Hi $f00there !");
        assert_eq!(clean("\u{feff}\u{2066}\u{3164}\u{e0041}\u{7} "), "");
        assert_eq!(clean("5 € – „gut“, 語"), "5 € – „gut“, 語");
    }

    #[test]
    fn switches_travel_as_tags() {
        for n in 0..8 {
            let s = Switches { chat: n & 1 != 0, ballots: n & 2 != 0, panels: n & 4 != 0 };
            assert_eq!(Switches::of(&s.tags().collect::<Vec<_>>()), s);
        }
        assert!(!Switches::of(&[Tag { name: CHAT.into(), version: VERSION + 1 }]).any(), "another version is another chat");
    }
}
