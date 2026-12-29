//! Chat and votes of a network race: what the server passes on, and the keys for it. The line of a vote is built as in
//! analysis of the original executable, its result stays for the 4 s of `CallVoteMessage_Show`. No line of the chat goes to the output.

use std::collections::VecDeque;
use std::time::{Duration, Instant};
use tmf_menu::screens::ChatHud;
use tmf_mp::admin::{Reply, Request};
use tmf_mp::talk::{self, Ballot, MAX_CHARS, Motion, Switches};
use tmf_ui::Screen;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::App;
use crate::input::Action;
use crate::net_play::{NetRequest, game_title};
use crate::net_rules::RULES;

/// As many as the original keeps.
const LINES: usize = 40;
const RESULT: Duration = Duration::from_millis(4000);

struct Line {
    /// `None`: the program itself, a text to translate.
    name: Option<String>,
    text: String,
}

struct Vote {
    ballot: Ballot,
    caller: String,
    /// The own vote.
    mine: Option<bool>,
}

impl Vote {
    /// Whether this program plays what is voted on; about anything else it has no say.
    fn is_ours(&self) -> bool {
        match &self.ballot.what {
            Motion::Next => true,
            Motion::Game(g) => RULES.game(g),
        }
    }
}

#[derive(Default)]
pub struct Talk {
    pub on: Switches,
    lines: VecDeque<Line>,
    entry: Option<String>,
    open: bool,
    vote: Option<Vote>,
    /// How a vote ended or why there is none: good news, a msgid, since when.
    result: Option<(bool, String, Instant)>,
}

/// The vote that is on, for the race menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    /// A msgid.
    pub what: String,
}

fn title(what: &Motion) -> String {
    match what {
        Motion::Next => "Next challenge".into(),
        Motion::Game(g) => game_title(g.session, g.modes),
    }
}

impl Talk {
    /// A connection begins. `again`: the numbers of the players are new.
    pub fn connected(&mut self, on: Switches, again: bool) -> Option<Request> {
        self.on = on;
        if again {
            self.vote = None;
        }
        on.any().then_some(Request::Listen)
    }

    /// Another track comes: a line left open would take the first keys of its race.
    pub fn new_track(&mut self) {
        self.entry = None;
    }

    fn add(&mut self, name: Option<String>, text: String) {
        if self.lines.len() >= LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(Line { name, text });
    }

    /// `false`: not for the chat.
    pub fn take(&mut self, r: &Reply, me: u8, now: Instant, name: impl Fn(u8) -> String) -> bool {
        match r {
            Reply::Listening { chat, ballots, panels } => self.on = Switches { chat: *chat, ballots: *ballots, panels: *panels },
            Reply::Chat { player, text } => {
                // Nor does the own program trust what comes.
                let text: String = talk::clean(text).chars().take(MAX_CHARS).collect();
                if !text.is_empty() {
                    self.add(Some(name(*player)), text);
                }
            }
            Reply::Ballot { ballot: Some(b), .. } => {
                let mine = b.by == Some(me);
                match self.vote.as_mut().filter(|v| v.ballot.ends_ms == b.ends_ms) {
                    Some(v) => v.ballot = b.clone(),
                    None => self.vote = Some(Vote { ballot: b.clone(), caller: b.by.map(name).unwrap_or_default(), mine: mine.then_some(true) }),
                }
                self.result = None;
            }
            Reply::Ballot { ballot: None, passed } => {
                self.result = self.vote.take().and(*passed).map(|p| (p, if p { "Vote passed" } else { "Vote failed" }.into(), now));
            }
            Reply::Error { text, .. } if talk::refuses_line(text) => self.add(None, text.clone()),
            // Also with the chat switched off.
            Reply::Error { text, .. } if talk::refuses_ballot(text) => self.result = Some((false, text.clone(), now)),
            _ => return false,
        }
        true
    }

    /// The large window is open.
    pub fn is_large(&self) -> bool {
        self.open
    }

    pub fn asked(&self) -> Option<Asked> {
        self.vote.as_ref().filter(|v| v.is_ours()).map(|v| Asked { what: title(&v.ballot.what) })
    }

    pub fn may_vote(&self) -> bool {
        self.vote.as_ref().is_none_or(Vote::is_ours)
    }

    pub fn voted(&mut self, yes: bool) {
        if let Some(v) = self.vote.as_mut() {
            v.mine = Some(yes);
        }
    }

    /// `shown`: the player has the chat enabled.
    pub fn hud(&self, shown: bool, tr: &dyn Fn(&str) -> String) -> Option<ChatHud> {
        let lines = self.lines.iter().map(|l| match &l.name {
            Some(n) => format!("$z$s[$<{n}$>] {}", l.text),
            None => format!("$z$s{}", tr(&l.text)),
        });
        (shown && self.on.chat).then(|| ChatHud { text: lines.collect::<Vec<_>>().join("\n"), open: self.open, entry: self.entry.clone() })
    }

    pub fn vote_line(&self, server_ms: Option<f64>, now: Instant, tr: &dyn Fn(&str) -> String) -> Option<String> {
        if let Some((good, text, _)) = self.result.as_ref().filter(|(.., t)| now.saturating_duration_since(*t) < RESULT) {
            return Some(format!("{}{}", if *good { "$0F0" } else { "$F00" }, tr(text)));
        }
        let v = self.vote.as_ref()?;
        let what = title(&v.ballot.what);
        let head = format!("$0F0{}", tr("$<%1$> asks: %2 ?").replace("%2", &tr(&what)).replace("%1", &v.caller));
        let side = |yes: bool, key: &str, word: &str, n: u8| match v.mine {
            None if v.is_ours() => format!("{key}{}={n}", tr(word)),
            None => format!("{}={n}", tr(word)),
            Some(m) if m == yes => format!("$<$0FF{}={n}$>", tr(word)),
            Some(_) => format!("{}={n}", tr(word)),
        };
        let left = server_ms.map_or(0, |t| (v.ballot.ends_ms as f64 - t).max(0.0) as u64 / 1000);
        Some(format!("{head} {}, {}, {{{left}s}}", side(true, "[F1]", "Yes", v.ballot.yes), side(false, "[F2]", "No", v.ballot.no)))
    }

    /// A key while a line is written; `None`: not one of the entry.
    fn key(&mut self, code: Option<KeyCode>, text: Option<&str>) -> Option<Option<String>> {
        let entry = self.entry.as_mut()?;
        match code {
            Some(KeyCode::Escape) => self.entry = None,
            Some(KeyCode::Enter | KeyCode::NumpadEnter) => {
                let line = talk::clean(&self.entry.take().unwrap_or_default());
                return Some((!line.is_empty()).then_some(line));
            }
            Some(KeyCode::Backspace) => drop(entry.pop()),
            // Bound to driving, but here it belongs to the letter that follows.
            Some(KeyCode::ShiftLeft | KeyCode::ShiftRight) => {}
            _ => {
                let typed: String = text?.chars().filter(|c| !c.is_control()).collect();
                if typed.is_empty() {
                    return None;
                }
                for c in typed.chars() {
                    // The key that opened the entry may still be held.
                    if entry.chars().count() < MAX_CHARS && !(c == ' ' && entry.is_empty()) {
                        entry.push(c);
                    }
                }
            }
        }
        Some(None)
    }
}

impl App {
    fn talking(&mut self) -> Option<&mut Talk> {
        let shown = self.ui.settings.profile.chat && self.ui.screen == Screen::Race && !self.race_menu_active();
        self.net.as_mut().map(|n| &mut n.talk).filter(|t| shown && t.on.chat)
    }

    /// The line being written takes its keys before the race does; the others still drive.
    pub(super) fn chat_event(&mut self, event: &WindowEvent) -> bool {
        let WindowEvent::KeyboardInput { event, .. } = event else { return false };
        if event.state != ElementState::Pressed {
            return false;
        }
        let code = if let PhysicalKey::Code(c) = event.physical_key { Some(c) } else { None };
        let Some(line) = self.talking().and_then(|t| t.key(code, event.text.as_deref())) else { return false };
        if let Some(text) = line {
            self.net_request(NetRequest::Chat(text));
        }
        true
    }

    pub(super) fn talk_key(&mut self, action: Action) {
        // In a race with portals the key for the large chat is the one that looks closer.
        let zooms = self.sicht.captured;
        match action {
            Action::Chat => {
                if let Some(t) = self.talking() {
                    t.entry = Some(String::new());
                }
            }
            Action::ToggleChat if !zooms => {
                if let Some(t) = self.talking() {
                    t.open = !t.open;
                }
            }
            Action::VoteYes | Action::VoteNo => {
                if self.net.as_ref().is_some_and(|n| n.talk.vote.as_ref().is_some_and(|v| v.mine.is_none() && v.is_ours())) {
                    self.net_request(NetRequest::Ballot(action == Action::VoteYes));
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tr(m: &str) -> String {
        m.into()
    }

    fn name(id: u8) -> String {
        format!("$f00P{id}")
    }

    fn talk() -> Talk {
        let mut t = Talk::default();
        assert_eq!(t.connected(Switches { chat: true, ballots: true, panels: false }, true), Some(Request::Listen));
        t
    }

    fn ballot(by: u8, yes: u8, no: u8) -> Reply {
        Reply::Ballot { ballot: Some(Ballot { what: Motion::Next, by: Some(by), yes, no, ends_ms: 30_000 }), passed: None }
    }

    #[test]
    fn an_older_server_hears_nothing() {
        let mut t = Talk::default();
        assert_eq!(t.connected(Switches::default(), true), None);
        assert!(t.hud(true, &tr).is_none());
    }

    #[test]
    fn lines_are_cleaned_and_the_oldest_go() {
        let mut t = talk();
        let now = Instant::now();
        for i in 0..LINES + 1 {
            assert!(t.take(&Reply::Chat { player: 2, text: format!("li\nne\u{202e} {i}") }, 0, now, name));
        }
        assert!(t.take(&Reply::Chat { player: 2, text: "\u{200b}".into() }, 0, now, name));
        let h = t.hud(true, &tr).unwrap();
        assert_eq!((h.text.lines().count(), h.text.lines().next()), (LINES, Some("$z$s[$<$f00P2$>] li ne 1")));
        assert!(t.hud(false, &tr).is_none(), "switched off in the profile");
        assert!(!t.take(&Reply::Done, 0, now, name));
        assert!(!t.take(&Reply::error(tmf_mp::admin::Refusal::Role, "not allowed with this role"), 0, now, name));
        assert!(t.take(&Reply::error(tmf_mp::admin::Refusal::Limit, talk::TOO_FAST), 0, now, name));
    }

    #[test]
    fn the_entry_takes_letters_and_leaves_the_rest_to_the_car() {
        let mut t = talk();
        assert_eq!(t.key(Some(KeyCode::KeyA), Some("a")), None, "nobody writes");
        t.entry = Some(String::new());
        assert_eq!(t.key(Some(KeyCode::Space), Some(" ")), Some(None));
        for c in ["H", "i", "x"] {
            assert_eq!(t.key(Some(KeyCode::KeyA), Some(c)), Some(None));
        }
        assert_eq!(t.key(Some(KeyCode::Backspace), Some("\u{8}")), Some(None));
        assert_eq!(t.key(Some(KeyCode::ArrowUp), None), None);
        assert_eq!(t.key(Some(KeyCode::Enter), Some("\r")), Some(Some("Hi".into())));
        assert!(t.entry.is_none());
        t.entry = Some("x".repeat(MAX_CHARS));
        t.key(None, Some("y"));
        assert_eq!(t.entry.as_ref().map(String::len), Some(MAX_CHARS));
        assert_eq!(t.key(Some(KeyCode::Escape), None), Some(None));
        assert!(t.entry.is_none());
        t.entry = Some("half a wo".into());
        t.new_track();
        assert_eq!(t.key(Some(KeyCode::KeyW), Some("w")), None);
    }

    #[test]
    fn no_say_in_a_vote_on_a_game_of_the_mods() {
        let mut t = talk();
        let game = tmf_mp::game::Game { modes: tmf_mp::game::Modes { items: true, ..Default::default() }, ..Default::default() };
        t.take(&Reply::Ballot { ballot: Some(Ballot { what: Motion::Game(game), by: Some(2), yes: 1, no: 0, ends_ms: 30_000 }), passed: None }, 0, Instant::now(), name);
        assert_eq!((t.asked().is_some(), t.may_vote()), (RULES.mods, RULES.mods));
        let line = t.vote_line(Some(4_500.0), Instant::now(), &tr).unwrap();
        assert_eq!((line.contains("Yes=1, "), line.contains("[F1]")), (true, RULES.mods), "{line}");
    }

    #[test]
    fn the_line_of_a_vote() {
        let mut t = talk();
        let now = Instant::now();
        t.take(&ballot(2, 1, 0), 0, now, name);
        assert_eq!(t.vote_line(Some(4_500.0), now, &tr).unwrap(), "$0F0$<$f00P2$> asks: Next challenge ? [F1]Yes=1, [F2]No=0, {25s}");
        t.voted(false);
        t.take(&ballot(2, 1, 1), 0, now, name);
        assert!(t.vote_line(Some(31_000.0), now, &tr).unwrap().ends_with("Yes=1, $<$0FFNo=1$>, {0s}"));
        t.take(&Reply::Ballot { ballot: None, passed: Some(false) }, 0, now, name);
        assert_eq!(t.vote_line(None, now, &tr).as_deref(), Some("$F00Vote failed"));
        assert_eq!(t.vote_line(None, now + RESULT, &tr), None);
        t.take(&ballot(0, 1, 0), 0, now, name);
        assert_eq!(t.vote.as_ref().and_then(|v| v.mine), Some(true), "the caller has voted");
        t.take(&Reply::Ballot { ballot: None, passed: None }, 0, now, name);
        assert_eq!(t.vote_line(None, now, &tr), None, "called off");
        assert!(t.take(&Reply::error(tmf_mp::admin::Refusal::Limit, talk::TOO_SOON), 0, now, name));
        assert_eq!(t.vote_line(None, now, &tr), Some(format!("$F00{}", talk::TOO_SOON)));
    }
}
