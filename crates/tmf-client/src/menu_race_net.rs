//! Race menu of a network race: `FrameDialogInGameMenu`, its second page and what opens from them. The race goes on
//! behind it.

use tmf_menu::interact::Event;
use tmf_menu::screens::{self, NetMenuValues, Screen};
use tmf_mp::admin::Settings;
use tmf_mp::favourites::{self, Favourite};
use tmf_mp::flow::Mode;
use tmf_mp::game::{Choice, Game, Modes};
use tmf_mp::invite::Invite;
use tmf_mp::secure::Id;
use tmf_mp::addresses;

use super::{MenuFront, RaceKind, Request};
use crate::net_play::{NetRequest, session_title};
use crate::net_talk::Asked;

/// The race the menu is opened over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetRace {
    pub mode: Mode,
    pub modes: Modes,
    /// The modes play in another way than usual.
    pub changed: bool,
    /// The game that is on; `None` without a lobby.
    pub game: Option<Game>,
    /// This race and how many there are; 0 = no end.
    pub races: (u8, u8),
    pub laps: Option<u32>,
    pub admin: bool,
    pub host: bool,
    pub port: Option<u16>,
    pub key: Option<Id>,
    /// The others; names without colours.
    pub players: Vec<(Id, String)>,
    /// Known a moment after the menu opened, and only to who runs the server.
    pub settings: Option<Settings>,
    /// What the server refused last.
    pub refused: Option<String>,
    /// The players may call a vote; the one that is on.
    pub ballots: bool,
    pub asked: Option<Asked>,
    /// The server shows panels at the edge of the screen; `true`: the player wants them.
    pub panels: Option<bool>,
    /// See [`NetMenuValues::sits`].
    pub sits: Option<bool>,
    pub copied: bool,
    pub server: String,
    /// Address joined; `None` for the own server.
    pub address: Option<String>,
}

const MANAGE: [&str; 4] = ["Next challenge", "End the race", "Remove a player", "Server settings"];
/// The row after them while there is a vote.
const STOP_VOTE: &str = "Stop the vote";
/// Name and password need typing: they are changed where the server is set up.
const SETTINGS: usize = 10;

fn after<T: Copy + PartialOrd>(all: &[T], now: T) -> T {
    all.iter().copied().find(|v| *v > now).unwrap_or(all[0])
}

/// The next value of line `i` of the settings.
fn turn(s: &mut Settings, i: usize) {
    match i {
        0 => s.max_players = after(&[2, 4, 6, 8, 12, 16, 24, tmf_mp::MAX_PLAYERS], s.max_players),
        1 => s.visible_in_lan ^= true,
        2 => s.friends_only ^= true,
        3 => {
            s.choice = match s.choice {
                Choice::Host => Choice::Vote,
                Choice::Vote => Choice::Rotation,
                Choice::Rotation => Choice::Host,
            }
        }
        4 => s.vote_seconds = after(&[15, 30, 60, 120], s.vote_seconds),
        5 => s.start_when_ready = after(&[0, 1, 2, 3, 4, 6, 8], s.start_when_ready),
        6 => s.start_after_seconds = after(&[0, 15, 30, 60, 120], s.start_after_seconds),
        8 => s.chat ^= true,
        9 => s.ballots ^= true,
        _ => s.max_ping_ms = after(&[0, 100, 150, 200, 300], s.max_ping_ms),
    }
    s.start_when_ready = s.start_when_ready.min(s.max_players as u8);
}

fn setting(s: &Settings, i: usize, tr: &dyn Fn(&str) -> String) -> String {
    let or = |v: u32, zero: &str, unit: &str| if v == 0 { tr(zero) } else { format!("{v}{unit}") };
    let on = |v: bool| tr(if v { "on" } else { "off" });
    let (line, value) = match i {
        0 => ("Players at most: %1", s.max_players.to_string()),
        1 => ("Visible in the network: %1", on(s.visible_in_lan)),
        2 => ("Only friends may join: %1", on(s.friends_only)),
        3 => {
            let who = match s.choice {
                Choice::Host => "the operator",
                Choice::Vote => "all by vote",
                Choice::Rotation => "nobody, always the same",
            };
            ("Who chooses the game: %1", tr(who))
        }
        4 => ("Time to vote: %1 s", s.vote_seconds.to_string()),
        5 => ("Start when ready: %1", or(s.start_when_ready.into(), "off", "")),
        6 => ("Start after: %1", or(s.start_after_seconds, "off", " s")),
        8 => ("Chat: %1", on(s.chat)),
        9 => ("Votes in the race: %1", on(s.ballots)),
        _ => ("Longest delay: %1", or(s.max_ping_ms, "no limit", " ms")),
    };
    tr(line).replace("%1", &value)
}

/// What the server set for this race, then its extensions.
fn rules(r: &NetRace, tr: &dyn Fn(&str) -> String) -> String {
    let with = |m: &str, v: String| tr(m).replace("%1", &v);
    let mut lines = Vec::new();
    match (r.mode, &r.game) {
        (Mode::TimeAttack, Some(g)) if r.sits.is_some() => match g.options.football.minutes {
            0 => {}
            m => lines.push(with("A match lasts %1 minutes. After a draw the next goal wins.", m.to_string())),
        },
        (Mode::TimeAttack, Some(g)) => lines.push(with("Every track lasts %1 minutes.", g.time_limit_minutes.to_string())),
        (Mode::Rounds, Some(g)) if g.points_limit > 0 => lines.push(with("The track ends at %1 points.", g.points_limit.to_string())),
        (Mode::Cup | Mode::Coop, _) if r.races.1 > 0 => lines.push(with("Race %1 of %2", r.races.0.min(r.races.1).to_string()).replace("%2", &r.races.1.to_string())),
        _ => {}
    }
    if let Some(n) = r.laps {
        lines.push(with("Laps on every track: %1", n.to_string()));
    }
    if !lines.is_empty() {
        lines.push(String::new());
    }
    if r.modes.is_empty() {
        lines.push(tr("No extensions: the race is as in the original."));
        return lines.join("\n");
    }
    lines.push(tr("Extensions:") + &if r.changed { format!(" ({})", tr("changed")) } else { String::new() });
    for m in r.modes.names().filter_map(tmf_modes::catalog::info) {
        lines.push(format!("$f00{}$fff\n{}", tr(m.title), tr(m.about)));
    }
    lines.join("\n")
}

/// The original's explanation of a mode. Its cup is won in another way than ours, and it knows no co-op.
fn help(mode: Mode) -> Option<&'static str> {
    match mode {
        Mode::TimeAttack => Some("FrameTimeAttack"),
        Mode::Rounds => Some("FrameRounds"),
        Mode::Cup | Mode::Coop => None,
    }
}

impl MenuFront {
    pub fn open_net_menu(&mut self, race: NetRace) -> bool {
        self.net_race = Some(race);
        self.net_menu_page(RaceKind::NetMenu)
    }

    pub fn net_menu_open(&self) -> bool {
        self.race.as_ref().is_some_and(|r| r.kind.is_net())
    }

    /// While the menu is open: what has changed in the race or on the server.
    pub fn net_race_news(&mut self, mut new: NetRace) {
        let (Some(old), Some(kind)) = (&self.net_race, self.race.as_ref().map(|r| r.kind)) else { return };
        new.copied = old.copied;
        if *old == new {
            return;
        }
        let refused = new.refused.clone().filter(|_| old.refused != new.refused);
        // Whoever lost the right to it does not keep the page.
        let lost = old.admin && !new.admin;
        let seen = match kind {
            RaceKind::NetPlayers => old.players != new.players,
            RaceKind::NetSettings => old.settings != new.settings,
            RaceKind::NetManage => old.asked != new.asked,
            _ => false,
        };
        let gone = matches!(kind, RaceKind::NetPlayer(id) | RaceKind::NetBan(id) if new.players.iter().all(|p| p.0 != id));
        let vote = (old.ballots, &old.asked, old.panels) != (new.ballots, &new.asked, new.panels);
        self.net_race = Some(new);
        if let Some(text) = refused {
            let text = self.said(&text);
            self.net_note(&text);
        } else if lost {
            self.net_menu_page(RaceKind::NetMenu);
        } else if gone {
            self.net_rows(RaceKind::NetPlayers);
        } else if seen {
            self.net_rows(kind);
        } else if vote && kind == RaceKind::NetVote {
            self.net_vote();
        } else if vote && kind == RaceKind::NetAdvanced {
            let focus = self.race.as_ref().and_then(|r| r.state.focused().map(|t| t.id.clone()));
            self.net_menu_page(kind);
            if let (Some(f), Some(r)) = (focus, self.race.as_mut()) {
                r.state.focus_id(&f);
            }
        }
    }

    fn net_note(&mut self, text: &str) {
        let s = self.data.as_ref().and_then(|d| screens::message(&d.set, text));
        self.show_net(s, RaceKind::NetNote);
    }

    fn net_ask(&mut self, text: &str, kind: RaceKind) {
        let s = self.data.as_ref().and_then(|d| screens::ask_yes_no(&d.set, text));
        self.show_net(s, kind);
    }

    /// The vote that is on; without one back to the menu.
    fn net_vote(&mut self) {
        let what = self.net_race.as_ref().and_then(|r| r.asked.as_ref()).map(|a| self.translate(&a.what));
        match what {
            Some(w) => {
                let s = self.data.as_ref().and_then(|d| screens::net_race_vote(&d.set, &w));
                self.show_net(s, RaceKind::NetVote);
            }
            None => drop(self.net_menu_page(RaceKind::NetAdvanced)),
        }
    }

    /// The pages of who runs the server.
    fn net_rows(&mut self, kind: RaceKind) {
        let (Some(race), Some(d)) = (&self.net_race, &self.data) else { return };
        let tr = |m: &str| self.translate(m);
        let (title, rows): (&str, Vec<String>) = match (kind, &race.settings) {
            (RaceKind::NetPlayers, _) if race.players.is_empty() => return self.net_note("Nobody else is here."),
            (RaceKind::NetPlayers, _) => (MANAGE[2], race.players.iter().map(|p| p.1.clone()).collect()),
            (RaceKind::NetPlayer(id), _) => {
                let Some(p) = race.players.iter().find(|p| p.0 == id) else { return };
                (&p.1, ["Kick from the server", "Ban from the server"].map(tr).to_vec())
            }
            (RaceKind::NetSettings, None) => {
                // The rows take its place once they are here.
                let s = screens::message(&d.set, "The settings are being fetched...");
                self.show_net(s, kind);
                return;
            }
            (RaceKind::NetSettings, Some(s)) => (MANAGE[3], (0..SETTINGS).map(|i| setting(s, i, &tr)).collect()),
            _ => ("Manage the server", MANAGE.into_iter().chain(race.asked.as_ref().map(|_| STOP_VOTE)).map(tr).collect()),
        };
        let s = screens::net_race_list(&d.set, title, &rows);
        let focus = self.race.as_ref().filter(|r| r.kind == kind).and_then(|r| r.state.focused().map(|t| t.id.clone()));
        self.show_net(s, kind);
        if let (Some(f), Some(r)) = (focus, self.race.as_mut()) {
            r.state.focus_id(&f);
        }
    }

    fn net_help(&mut self, own: bool) {
        let (Some(race), Some(d)) = (&self.net_race, &self.data) else { return };
        let frame = help(race.mode);
        let own = own || frame.is_none();
        let (title, text) = (self.translate(session_title(race.mode)), rules(race, &|m| self.translate(m)));
        let s = screens::net_race_help(&d.set, frame, own.then_some((&title, &text)));
        self.show_net(s, if own { RaceKind::NetRules } else { RaceKind::NetHelp });
    }

    /// The address goes to the clipboard and nowhere else.
    fn copy_invitation(&mut self) {
        let Some(race) = self.net_race.as_mut() else { return };
        let to = match (&race.address, race.port) {
            (Some(a), _) => Invite::parse(a).ok(),
            (None, Some(port)) => addresses::own().first().map(|a| Invite { host: a.ip.to_string(), port, server: None }),
            _ => None,
        };
        if let Some(to) = to {
            tmf_shell::clipboard::set_text(&Invite { server: race.key.or(to.server), ..to }.to_string());
            race.copied = true;
        }
    }

    fn net_wish(&mut self, r: NetRequest) -> Option<Vec<Request>> {
        self.close_race_menu();
        Some(vec![Request::Net(r), Request::Resume])
    }

    fn net_favourite(&self) -> Option<bool> {
        let address = self.net_race.as_ref()?.address.as_ref()?;
        // Automated runs leave the player's list alone.
        let list = tmf_paths::shared_dir().filter(|_| !self.anonymous && !self.scripted).map(|d| favourites::load(&d)).unwrap_or_default();
        Some(list.iter().any(|f| favourites::same(&f.address, address)))
    }

    fn show_net(&mut self, s: Option<Screen>, kind: RaceKind) -> bool {
        let Some(mut s) = s else { return false };
        if let Some(frame) = &s.runtime.modal {
            s.runtime.backdrops.insert(format!("{frame}>QuadBg"));
        }
        self.show_race(s);
        if let Some(r) = self.race.as_mut() {
            r.kind = kind;
        }
        true
    }

    fn net_menu_page(&mut self, kind: RaceKind) -> bool {
        let (Some(race), Some(d)) = (&self.net_race, &self.data) else { return false };
        let v = NetMenuValues {
            favourite: self.net_favourite(),
            admin: race.admin,
            host: race.host,
            lobby: race.game.is_some(),
            invitation: (race.address.is_some() || race.port.is_some()).then_some(race.copied),
            ballots: race.ballots,
            ballot: race.asked.is_some(),
            panels: race.panels,
            sits: race.sits,
        };
        let s = if kind == RaceKind::NetAdvanced { screens::net_race_menu_advanced(&d.set, &v) } else { screens::net_race_menu(&d.set, &v) };
        self.show_net(s, kind)
    }

    /// From a dialog back to the menu it was opened from.
    pub(super) fn back_to_race_menu(&mut self) {
        self.close_race_menu();
        if self.net_race.is_some() {
            self.net_menu_page(RaceKind::NetAdvanced);
        } else {
            self.open_race_menu_again();
        }
    }

    fn ask_favourite(&mut self) {
        let text = match self.net_favourite() {
            Some(true) => "Are you sure you want to remove\nthis server from your favorites?",
            Some(false) => "Are you sure you want to add\nthis server to your favorites?",
            None => return,
        };
        self.net_ask(text, RaceKind::NetFavourite);
    }

    /// `false`: it could not be written.
    fn switch_favourite(&mut self) -> bool {
        let (Some(on), Some(dir)) = (self.net_favourite(), tmf_paths::shared_dir().filter(|_| !self.anonymous && !self.scripted)) else { return true };
        let Some(NetRace { server, address: Some(address), .. }) = self.net_race.clone() else { return true };
        let done = if on { favourites::remove(&dir, &address) } else { favourites::add(&dir, Favourite { name: server, address }) };
        done.map_err(|e| eprintln!("Network: {e}")).is_ok()
    }

    /// `None`: not a dialog of a network race.
    pub(super) fn net_race_event(&mut self, ev: &Event) -> Option<Vec<Request>> {
        let kind = self.race.as_ref()?.kind;
        let id = match ev {
            Event::Activated(id) => id.as_str(),
            Event::Back => "",
        };
        let row = id.strip_prefix("GridContainer#").and_then(|n| n.parse::<usize>().ok());
        match (kind, id) {
            (RaceKind::NetMenu, "ButtonAdvanced") => drop(self.net_menu_page(RaceKind::NetAdvanced)),
            (RaceKind::NetMenu, "ButtonMakeFavourite") => self.ask_favourite(),
            (RaceKind::NetMenu, "ButtonHelp") | (RaceKind::NetRules, "ButtonIsDisplayRaceHelp") => self.net_help(false),
            (RaceKind::NetHelp, "ButtonIsDisplayRaceHelp") => self.net_help(true),
            (RaceKind::NetMenu, "ButtonInvitation") => {
                self.copy_invitation();
                self.net_menu_page(RaceKind::NetMenu);
                if let Some(r) = self.race.as_mut() {
                    r.state.focus_id("ButtonInvitation");
                }
            }
            (RaceKind::NetMenu, "ButtonSpectator") => {
                let on = !self.net_race.as_ref()?.sits?;
                return self.net_wish(NetRequest::Sit(on));
            }
            (RaceKind::NetMenu, "ButtonManage") => self.net_rows(RaceKind::NetManage),
            (RaceKind::NetAdvanced, "ButtonNext") if self.net_race.as_ref().is_some_and(|r| r.admin) => return self.net_wish(NetRequest::Next),
            (RaceKind::NetAdvanced, "ButtonNext") => self.net_ask("Do you really want to callvote to go to next track?", RaceKind::NetCall),
            (RaceKind::NetAdvanced, "ButtonRestart") => return self.net_wish(NetRequest::Restart),
            (RaceKind::NetAdvanced, "ButtonVote") => self.net_vote(),
            // The page stays; its words change with the news of the race.
            (RaceKind::NetAdvanced, screens::PANELS_BUTTON) => return Some(vec![Request::Net(NetRequest::SwitchPanels)]),
            (RaceKind::NetCall, "ButtonYes") => return self.net_wish(NetRequest::CallNext),
            (RaceKind::NetVote, "ButtonVoteYes" | "ButtonVoteNo") => return self.net_wish(NetRequest::Ballot(id == "ButtonVoteYes")),
            (RaceKind::NetCall, "ButtonNo" | "") | (RaceKind::NetVote, "ButtonCancel" | "") => drop(self.net_menu_page(RaceKind::NetAdvanced)),
            (RaceKind::NetManage, _) if row.is_some() => match row {
                Some(0) => return self.net_wish(NetRequest::Next),
                Some(1) => self.net_ask("End the race for all players?", RaceKind::NetEnd),
                Some(2) => self.net_rows(RaceKind::NetPlayers),
                Some(4) => return self.net_wish(NetRequest::CancelBallot),
                _ => {
                    self.net_rows(RaceKind::NetSettings);
                    return Some(vec![Request::Net(NetRequest::AskSettings)]);
                }
            },
            (RaceKind::NetEnd, "ButtonYes") => return self.net_wish(NetRequest::End),
            (RaceKind::NetPlayers, _) if row.is_some() => {
                if let Some(id) = row.and_then(|i| self.net_race.as_ref()?.players.get(i)).map(|p| p.0) {
                    self.net_rows(RaceKind::NetPlayer(id));
                }
            }
            (RaceKind::NetPlayer(id), _) if row == Some(0) => {
                self.net_rows(RaceKind::NetPlayers);
                return Some(vec![Request::Net(NetRequest::Kick(id))]);
            }
            (RaceKind::NetPlayer(id), _) if row.is_some() => {
                let name = self.net_race.as_ref().and_then(|r| r.players.iter().find(|p| p.0 == id)).map(|p| p.1.clone())?;
                let text = self.translate("Ban %1 from this server?").replace("%1", &name);
                self.net_ask(&text, RaceKind::NetBan(id));
            }
            (RaceKind::NetBan(id), "ButtonYes") => {
                self.net_rows(RaceKind::NetPlayers);
                return Some(vec![Request::Net(NetRequest::Ban(id))]);
            }
            (RaceKind::NetSettings, _) if row.is_some() => {
                let mut s = self.net_race.as_ref().and_then(|r| r.settings.clone())?;
                turn(&mut s, row?);
                return Some(vec![Request::Net(NetRequest::Settings(Box::new(s)))]);
            }
            (RaceKind::NetPlayer(_), "ButtonCancel" | "") | (RaceKind::NetBan(_), "ButtonNo" | "") => self.net_rows(RaceKind::NetPlayers),
            (RaceKind::NetPlayers | RaceKind::NetSettings, "ButtonCancel" | "ButtonOk" | "") | (RaceKind::NetEnd, "ButtonNo" | "") => self.net_rows(RaceKind::NetManage),
            (RaceKind::NetMenu, "ButtonResume" | "") => {
                self.close_race_menu();
                return Some(vec![Request::Resume]);
            }
            (RaceKind::NetMenu, "ButtonLobby") => {
                self.close_race_menu();
                return Some(vec![Request::LeaveRace]);
            }
            (RaceKind::NetMenu, "ButtonExit") if self.net_race.as_ref().is_some_and(|r| r.host && !r.players.is_empty()) => {
                self.net_ask("Stop the server? The other players are disconnected.", RaceKind::NetStop);
            }
            (RaceKind::NetMenu, "ButtonExit") | (RaceKind::NetStop, "ButtonYes") => {
                self.close_race_menu();
                return Some(vec![Request::Net(NetRequest::Leave)]);
            }
            (RaceKind::NetAdvanced, "ButtonInputSettings") => self.open_input_settings(),
            (RaceKind::NetAdvanced, "ButtonStereoscopySettings") => self.open_stereoscopy(),
            (RaceKind::NetAdvanced, "ButtonCancel" | "") | (RaceKind::NetFavourite | RaceKind::NetStop, "ButtonNo" | "") | (RaceKind::NetHelp | RaceKind::NetRules | RaceKind::NetNote, "ButtonOk" | "") | (RaceKind::NetManage, "ButtonCancel" | "") => {
                self.net_menu_page(RaceKind::NetMenu);
            }
            (RaceKind::NetFavourite, "ButtonYes") => {
                if self.switch_favourite() {
                    self.net_menu_page(RaceKind::NetMenu);
                } else {
                    self.net_note("The favourites could not be saved.");
                }
            }
            (k, _) if k.is_net() => {}
            _ => return None,
        }
        Some(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;
    use tmf_mp::secure::Identity;

    /// Every window of the menu goes away by its own buttons, clicked as a player does, and by Escape.
    #[test]
    #[ignore = "needs the game's packs"]
    fn every_window_closes() {
        use std::time::{Duration, Instant};
        let packs = tmf_paths::find_packs(None).expect("Packs folder");
        let catalog = Catalog::empty();
        let mut m = MenuFront::start(Some(packs), "de".into(), Some("wait"), true);
        let end = Instant::now() + Duration::from_secs(120);
        while m.screen.is_none() {
            assert!(Instant::now() < end && m.error.is_none(), "{:?}", m.error);
            m.poll(&catalog);
            std::thread::sleep(Duration::from_millis(20));
        }
        let run = |m: &mut MenuFront, steps: &str| -> Vec<Request> {
            m.script = super::super::parse_script(steps);
            let mut out = Vec::new();
            while !m.script.is_empty() {
                out.extend(m.step_script(&catalog, true));
            }
            assert!(!m.script_failed, "{steps}");
            out
        };
        let kind = |m: &MenuFront| m.race.as_ref().map(|r| r.kind);
        let friend = Identity::new().id();
        let race = |asked: bool| NetRace {
            game: Some(Game::default()),
            admin: true,
            host: true,
            port: Some(23600),
            players: vec![(friend, "Player 2".into())],
            settings: Some(Settings::default()),
            ballots: true,
            panels: Some(true),
            asked: asked.then(|| Asked { what: "Next challenge".into() }),
            ..Default::default()
        };
        // Way there from the first page, the window, its buttons and where they lead.
        use RaceKind::*;
        let windows: [(&str, RaceKind, &[&str], RaceKind); 11] = [
            ("go:ButtonHelp", NetHelp, &["ButtonOk"], NetMenu),
            ("go:ButtonHelp,go:ButtonIsDisplayRaceHelp", NetRules, &["ButtonOk"], NetMenu),
            ("go:ButtonAdvanced", NetAdvanced, &["ButtonCancel"], NetMenu),
            ("go:ButtonAdvanced,go:ButtonVote", NetVote, &["ButtonCancel"], NetAdvanced),
            ("go:ButtonManage", NetManage, &["ButtonCancel"], NetMenu),
            ("go:ButtonManage,go:GridContainer#1", NetEnd, &["ButtonNo"], NetManage),
            ("go:ButtonManage,go:GridContainer#2", NetPlayers, &["ButtonCancel"], NetManage),
            ("go:ButtonManage,go:GridContainer#2,go:GridContainer#0", NetPlayer(friend), &["ButtonCancel"], NetPlayers),
            ("go:ButtonManage,go:GridContainer#2,go:GridContainer#0,go:GridContainer#1", NetBan(friend), &["ButtonNo", "ButtonYes"], NetPlayers),
            ("go:ButtonManage,go:GridContainer#3", NetSettings, &["ButtonCancel"], NetManage),
            ("go:ButtonExit", NetStop, &["ButtonNo"], NetMenu),
        ];
        for (way, window, buttons, to) in windows {
            for step in buttons.iter().map(|b| format!("go:{b}")).chain(["back".into()]) {
                assert!(m.open_net_menu(race(true)));
                run(&mut m, way);
                assert_eq!(kind(&m), Some(window), "{way}");
                run(&mut m, &step);
                assert_eq!(kind(&m), Some(to), "{way},{step}");
            }
        }
        // Without rights Next asks first; a message and settings still on their way close too.
        assert!(m.open_net_menu(NetRace { admin: false, host: false, ..race(false) }));
        run(&mut m, "go:ButtonAdvanced,go:ButtonNext");
        assert_eq!(kind(&m), Some(NetCall));
        run(&mut m, "go:ButtonNo");
        assert_eq!(kind(&m), Some(NetAdvanced));
        m.net_note("Nobody else is here.");
        run(&mut m, "go:ButtonOk");
        assert_eq!(kind(&m), Some(NetMenu));
        assert!(m.open_net_menu(NetRace { settings: None, ..race(false) }));
        run(&mut m, "go:ButtonManage,go:GridContainer#3");
        assert_eq!(kind(&m), Some(NetSettings));
        run(&mut m, "go:ButtonOk");
        assert_eq!(kind(&m), Some(NetManage));
        assert_ne!(m.said("'football' is not allowed on this server"), "'football' is not allowed on this server");
        // Who runs the server starts the race again at once.
        assert!(m.open_net_menu(race(false)));
        let asked = run(&mut m, "go:ButtonAdvanced,go:ButtonRestart");
        assert!(asked.iter().any(|r| matches!(r, Request::Net(NetRequest::Restart))) && kind(&m).is_none());
        assert!(m.open_net_menu(race(false)));
        assert!(matches!(run(&mut m, "go:ButtonAdvanced,go:ButtonServerPanels")[..], [Request::Net(NetRequest::SwitchPanels)]));
        assert_eq!(kind(&m), Some(NetAdvanced), "the page stays");
        // Leaving: asked with others on the own server, at once else.
        let leaves = |r: Vec<Request>| r.iter().any(|r| matches!(r, Request::Net(NetRequest::Leave)));
        assert!(m.open_net_menu(race(false)));
        assert!(!leaves(run(&mut m, "go:ButtonExit")) && leaves(run(&mut m, "go:ButtonYes")));
        for alone in [NetRace { players: Vec::new(), ..race(false) }, NetRace { host: false, ..race(false) }] {
            assert!(m.open_net_menu(alone));
            assert!(leaves(run(&mut m, "go:ButtonExit")));
        }
    }

    #[test]
    fn every_value_of_the_settings_is_allowed() {
        for i in 0..SETTINGS {
            let mut s = Settings::default();
            for _ in 0..12 {
                turn(&mut s, i);
                assert_eq!(s.check(), Ok(()), "{}", setting(&s, i, &|m| m.into()));
            }
        }
        // Fewer places than players that have to be ready.
        let mut s = Settings { max_players: tmf_mp::MAX_PLAYERS, start_when_ready: 8, ..Default::default() };
        turn(&mut s, 0);
        assert_eq!((s.max_players, s.start_when_ready, s.check()), (2, 2, Ok(())));
    }

    #[test]
    fn rules_name_the_extensions() {
        let r = NetRace { game: Some(Game::default()), modes: Modes::named(["items", "coop"]).unwrap(), changed: true, laps: Some(3), ..Default::default() };
        let text = rules(&r, &|m| m.into());
        for part in ["lasts 5 minutes", "Laps on every track: 3", "Extensions: (changed)", "Kart Items", "Co-op"] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert!(!text.contains("Portals"));
        assert!(rules(&NetRace::default(), &|m| m.into()).starts_with("No extensions"));
    }
}
