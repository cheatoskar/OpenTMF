//! Network play in the menus: games of the network (`FrameNetworkLan`), opening one (`FrameNetworkCreate`), the lobby and
//! the page on which a game is put together.
//! The session itself is `net_play`; this file only knows its [`Status`].

use std::net::Ipv4Addr;
use std::path::PathBuf;

use tmf_audio::UiSound;
use tmf_menu::interact::Event;
use tmf_menu::screens::{self, OnlineTab, Screen};
use tmf_mp::details::{self, Details, Look, Page, TrackLine};
use tmf_mp::flow::Mode;
use tmf_mp::game::{Choice, Game, Modes, Pick, clash};
use tmf_mp::invite::Invite;
use tmf_mp::lan::{Found, Search};
use tmf_mp::listing::Standing;
use tmf_mp::{addresses, favourites, refusal};
use tmf_track3d::library;

use super::menu_online::{Online, Server, mode_icon};
use super::{Catalog, MenuFront, Request};
use crate::net_play::{self, HostSetup, NetRequest, STRANGER, Status, game_title, public_list, session_title};
use crate::net_rules::RULES;

const LAN: &str = "FrameNetworkLan";
const CREATE: &str = "FrameNetworkCreate";
const ONLINE: &str = screens::ONLINE_FRAME;
const NEXT_CARD: &str = "CardNetNext";
/// Longest password typed; the protocol sends none, only a proof.
const MAX_PASSWORD: usize = 64;
/// Room for an invitation with the server's key.
const MAX_ADDRESS: usize = 200;
/// Room for a key.
const MAX_KEY: usize = 100;
pub(super) const RACES: [u8; 8] = [1, 2, 3, 4, 5, 6, 8, 12];
const LAPS: [Option<u32>; 7] = [None, Some(1), Some(2), Some(3), Some(5), Some(7), Some(10)];
const MINUTES: [u32; 6] = [3, 5, 7, 10, 15, 30];

/// What an open dialog of the network pages is about.
#[derive(Clone, Debug, PartialEq)]
enum Dialog {
    /// `true`: from the page of the servers, where favourites are kept.
    Join(Server, bool),
    /// Words to search for.
    Search(String),
    /// Take this server out of the favourites.
    Unfavour(String),
    Address(String),
    Password { address: String, text: String, again: bool },
    Connecting,
    Leave,
    /// Another server than last time answers under this address.
    Stranger(String),
    /// Get the track of so many bytes from the server.
    Fetch(u32),
    /// Pass the own tracks on.
    Share,
    /// Put the game on the public list.
    Public,
    /// What the player's key is for, to copy it or to take another one.
    Key,
    /// Pasting one. `wrong`: it was not accepted.
    OtherKey { text: String, wrong: bool },
}

/// What the server in the open window tells about itself, as far as it has answered.
#[derive(Default)]
struct Inside {
    look: Option<Look>,
    comment: String,
    limit: details::Limit,
    /// How many there are, and those of the page; `None`: not known.
    names: Option<(usize, Vec<String>)>,
    tracks: Option<(usize, Vec<TrackLine>)>,
    /// Pages of the two lists.
    at: (usize, usize),
}

impl Inside {
    /// `true`: belongs to what is shown.
    fn learn(&mut self, page: Page, d: Details) -> bool {
        match (page, d) {
            (Page::Players(from), Details::Players { comment, limit, named, names }) if usize::from(from) == self.at.0 * details::PLAYERS => {
                (self.comment, self.limit) = (comment, limit);
                self.names = (named > 0).then_some((usize::from(named), names));
            }
            (Page::Tracks(from), Details::Tracks { total, tracks }) if usize::from(from) == self.at.1 * details::TRACKS => self.tracks = Some((usize::from(total), tracks)),
            _ => return false,
        }
        true
    }

    fn ask(&self, page: Page) {
        if let Some(l) = &self.look {
            l.want(page);
        }
    }
}

/// A line of the page on which a game is put together; a click goes on to the next value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Knob {
    Preset,
    Session,
    Mode(&'static str),
    /// How the modes play: opens the window of the add-ons.
    Options,
    Races,
    Laps,
    Minutes,
    Tracks,
}

pub(super) struct NetMenu {
    setup: HostSetup,
    dialog: Option<Dialog>,
    /// Entry of the create page being typed into, its text, and whether the next key replaces it.
    typing: Option<(String, String, bool)>,
    search: Option<Search>,
    found: Vec<Found>,
    online: Online,
    /// The public list of servers, if there is one.
    list: Option<Invite>,
    page: usize,
    players_page: usize,
    addresses: Vec<String>,
    /// The track choice opens a game.
    pub(super) pick: bool,
    status: Option<Status>,
    /// Addresses of this computer, the best first, and the one of the invitation.
    own: Vec<addresses::Address>,
    own_at: usize,
    copied: bool,
    /// The game being put together, and the page of its tracks.
    pub(super) draft: Game,
    draft_page: usize,
    /// 3D tracks on this computer; the one to open a game with.
    models: Vec<library::Entry>,
    model: Option<usize>,
    inside: Inside,
}

impl Default for NetMenu {
    fn default() -> Self {
        NetMenu {
            setup: HostSetup::default(),
            dialog: None,
            typing: None,
            search: None,
            found: Vec::new(),
            online: Online::default(),
            list: None,
            page: 0,
            players_page: 0,
            addresses: Vec::new(),
            pick: false,
            status: None,
            own: Vec::new(),
            own_at: 0,
            copied: false,
            draft: Game::default(),
            draft_page: 0,
            models: Vec::new(),
            model: None,
            inside: Inside::default(),
        }
    }
}

/// What the lobby waits for, as a msgid.
fn waits_for(st: &Status) -> &'static str {
    let l = &st.lobby;
    if st.track.is_empty() {
        "The server has no track yet."
    } else if l.vote_ends_ms.is_some() {
        "The vote decides what is played"
    } else if l.ready_needed > 0 {
        "Starts when %1 players are ready"
    } else if l.choice == Choice::Rotation && !st.counting {
        "Waiting for more players"
    } else if l.choice != Choice::Host {
        "The game starts by itself soon"
    } else {
        "Waiting for the host to start"
    }
}

/// Page of a pager button (`ButtonNextPage`, ...).
pub(super) fn turn(page: usize, pages: usize, button: &str) -> usize {
    let last = pages.max(1) - 1;
    match button {
        "ButtonFirstPage" => 0,
        "ButtonLastPage" => last,
        "ButtonPrevPage" => page.saturating_sub(1),
        "ButtonFastPrevPage" => page.saturating_sub(super::FAST_PAGES),
        "ButtonFastNextPage" => (page + super::FAST_PAGES).min(last),
        _ => (page + 1).min(last),
    }
}

/// Characters an entry takes, and how many.
fn accepts(field: &str) -> (fn(char) -> bool, usize) {
    match field {
        "EntryServerName" => (|c| !c.is_control(), tmf_mp::name::MAX_NAME_CHARS),
        "EntryPassword" => (|c| !c.is_control(), MAX_PASSWORD),
        "EntryTimeAttackLimit" => (|c| c.is_ascii_digit() || c == ':', 6),
        _ => (|c| c.is_ascii_digit(), 5),
    }
}

fn append(text: &mut String, typed: &str, allowed: fn(char) -> bool, max: usize) {
    let room = max.saturating_sub(text.chars().count());
    text.extend(typed.chars().filter(|c| allowed(*c)).take(room));
}

/// Takes a typed value over; unreadable text keeps the old one.
fn commit(setup: &mut HostSetup, field: &str, text: &str) {
    let number = |lo: u32, hi: u32| text.parse::<u32>().ok().map(|n| n.clamp(lo, hi));
    match field {
        "EntryServerName" => {
            if let Some(n) = tmf_mp::name::clean(text) {
                setup.name = n;
            }
        }
        "EntryPassword" => setup.password = text.to_string(),
        "EntryTimeAttackLimit" => {
            if let Some(ms) = crate::split_mode::parse_limit(text).filter(|ms| *ms > 0) {
                setup.game.time_limit_minutes = (ms / 60_000).clamp(1, 1440);
            }
        }
        "EntryRoundPoints" => setup.game.points_limit = number(1, 9999).unwrap_or(setup.game.points_limit),
        "EntryMaxPlayers" => setup.max_players = number(2, tmf_mp::MAX_PLAYERS as u32).map_or(setup.max_players, |n| n as usize),
        "EntryNetPort" => setup.port = number(1, 65_535).map_or(setup.port, |n| n as u16),
        _ => {}
    }
}

fn value(setup: &HostSetup, field: &str) -> String {
    match field {
        "EntryServerName" => setup.name.clone(),
        "EntryPassword" => setup.password.clone(),
        "EntryTimeAttackLimit" => crate::split_mode::limit_text(setup.game.time_limit_minutes * 60_000),
        "EntryRoundPoints" => setup.game.points_limit.to_string(),
        "EntryMaxPlayers" => setup.max_players.to_string(),
        "EntryNetPort" => setup.port.to_string(),
        _ => String::new(),
    }
}

/// The value after `now`, from the first one again after the last.
pub(super) fn after<T: PartialEq + Copy>(all: &[T], now: T) -> T {
    let i = all.iter().position(|v| *v == now).map_or(0, |i| i + 1);
    all[i % all.len()]
}

fn next_preset(g: &Game) -> Game {
    let all = RULES.presets();
    let i = all.iter().position(|p| p.game.session == g.session && p.game.modes == g.modes).map_or(0, |i| i + 1);
    let p = &all[i % all.len()].game;
    Game { session: p.session, modes: p.modes, ..g.clone() }
}

/// The lines for a game. Only what matters for its session type.
fn knobs(g: &Game) -> Vec<Knob> {
    let mut k = vec![Knob::Session];
    if RULES.mods {
        k.insert(0, Knob::Preset);
        k.extend(Modes::CHOICES.map(Knob::Mode));
    }
    if !g.modes.is_empty() {
        k.push(Knob::Options);
    }
    // A football match has its own clock (`Pitch`).
    match g.session {
        Mode::TimeAttack if g.modes.football => {}
        Mode::TimeAttack => k.push(Knob::Minutes),
        _ => k.push(Knob::Laps),
    }
    if g.pick != Pick::Listed && matches!(g.session, Mode::Cup | Mode::Coop) {
        k.push(Knob::Races);
    }
    k.push(Knob::Tracks);
    k
}

/// The modes of a game that go with its session. The others stay ticked for another session.
fn playable(g: &Game) -> Modes {
    Modes::named(g.modes.names().filter(|m| clash(g.session.into(), m).is_none())).unwrap_or_default()
}

fn turn_knob(g: &mut Game, k: Knob) {
    match k {
        Knob::Preset => *g = next_preset(g),
        Knob::Session => {
            let ours: Vec<Mode> = [Mode::TimeAttack, Mode::Rounds, Mode::Cup, Mode::Coop].into_iter().filter(|m| RULES.session(*m)).collect();
            g.session = after(&ours, g.session);
        }
        Knob::Mode(n) if clash(g.session.into(), n).is_some() => {}
        Knob::Mode(n) => {
            let one = Modes::named([n]).unwrap_or_default();
            g.modes = if g.modes.has(n) { g.modes.without(one) } else { g.modes.and(one) };
        }
        Knob::Options => {}
        Knob::Races => g.races = after(&RACES, g.races),
        Knob::Laps => g.laps = after(&LAPS, g.laps),
        Knob::Minutes => g.time_limit_minutes = after(&MINUTES, g.time_limit_minutes),
        Knob::Tracks => g.pick = after(&[Pick::InTurn, Pick::Random, Pick::Listed], g.pick),
    }
}

/// Puts a track at the end of the chosen ones, or takes it out.
fn choose_track(g: &mut Game, sha256: &str) {
    g.pick = Pick::Listed;
    match g.tracks.iter().position(|t| t == sha256) {
        Some(i) => drop(g.tracks.remove(i)),
        None if g.tracks.len() < usize::from(tmf_mp::admin::MAX_RACES) => g.tracks.push(sha256.into()),
        None => {}
    }
}

impl MenuFront {
    // ---------------------------------------------------------------- pages

    /// Header of the track choice: whose it is.
    pub(super) fn pick_header(&self, s: &mut Screen) {
        let (title, icon) = match self.net.pick {
            true if self.net_home() == ONLINE => ONLINE_HEADER,
            true => ("On a local network", "Lan"),
            false => ("Hot Seat", "Hotseat"),
        };
        screens::mode_header(s, title, icon);
    }

    /// The page the network pages were reached from: the servers or the games of the own network.
    fn net_home(&self) -> &'static str {
        if self.nav.stack.iter().any(|f| f == ONLINE) { ONLINE } else { LAN }
    }

    /// Before a page is built: what does not belong to it ends.
    pub(super) fn net_page_built(&mut self) {
        self.net.dialog = None;
        self.net.typing = None;
        let frame = self.nav.current();
        if !matches!(frame, LAN | ONLINE) {
            self.net.search = None;
            self.net.online.stop();
        }
        if self.net.pick && matches!(frame, "FrameMain" | "FrameMultiLocal" | LAN | ONLINE | CREATE | screens::LOBBY_FRAME | screens::GAME_FRAME) {
            (self.net.pick, self.hotseat_pick) = (false, false);
        }
    }

    pub(super) fn net_screen(&mut self) -> Option<Screen> {
        let set = &self.data.as_ref()?.set;
        match self.nav.current() {
            LAN => {
                let pages = self.net.found.len().div_ceil(screens::SERVER_PAGE).max(1);
                self.net.page = self.net.page.min(pages - 1);
                let rows: Vec<screens::ServerRow> = self.net.found.iter().skip(self.net.page * screens::SERVER_PAGE).take(screens::SERVER_PAGE).map(row).collect();
                screens::network_lan(set, &rows, self.net.found.len(), (self.net.page as u32 + 1, pages as u32), &self.net.addresses)
            }
            ONLINE => {
                let v = self.net.online.values(&self.net.found, self.net.search.is_some());
                screens::network_online(set, &v)
            }
            CREATE => {
                let shown = |field: &str| match &self.net.typing {
                    Some((f, t, _)) if f == field => format!("{t}_"),
                    _ => value(&self.net.setup, field),
                };
                let g = &self.net.setup.game;
                let v = screens::CreateValues {
                    name: shown("EntryServerName"),
                    game: self.translate(&game_title(g.session, g.modes)),
                    limit: match g.session {
                        Mode::TimeAttack => screens::Limit::Time(shown("EntryTimeAttackLimit")),
                        Mode::Rounds => screens::Limit::Points(shown("EntryRoundPoints")),
                        Mode::Cup | Mode::Coop => screens::Limit::None,
                    },
                    models: RULES.mods.then(|| self.net.model.and_then(|i| self.net.models.get(i)).map_or_else(|| self.translate("none"), |e| e.name.clone())),
                    players: shown("EntryMaxPlayers"),
                    password: shown("EntryPassword"),
                    port: shown("EntryNetPort"),
                    public: self.net_may_list().then(|| self.translate(if self.net.setup.public { "Yes" } else { "No" })),
                };
                let mut s = screens::network_create(set, &v)?;
                if self.net_home() == ONLINE {
                    screens::mode_header(&mut s, ONLINE_HEADER.0, ONLINE_HEADER.1);
                }
                Some(s)
            }
            screens::GAME_FRAME => screens::network_lobby(set, &self.game_values(&self.net.status.clone().unwrap_or_default())),
            _ => {
                let v = self.lobby_values(&self.net.status.clone().unwrap_or_default());
                screens::network_lobby(set, &v)
            }
        }
    }

    /// A note of ours, or what the server refuses, in the player's language.
    pub(crate) fn said(&self, note: &str) -> String {
        let word = |m: &str| self.translate(tmf_modes::catalog::info(m).map_or(m, |i| i.title));
        refusal::say(note, &word)
    }

    fn lobby_values(&self, st: &Status) -> screens::LobbyValues {
        let state = match (&st.note, st.online, st.running, st.admin) {
            _ if st.fetched.is_some() => {
                let (have, of) = st.fetched.unwrap_or_default();
                self.translate("Loading the track: %1 %").replace("%1", &(u64::from(have) * 100 / u64::from(of.max(1))).to_string())
            }
            (Some(note), ..) => self.said(note),
            (_, false, ..) => self.translate("The connection is lost, trying again..."),
            (_, _, true, _) => self.translate("The race is running"),
            (_, _, _, true) => self.translate("Everybody can join now. Press Start when all are here."),
            _ => self.translate(waits_for(st)).replace("%1", &st.lobby.ready_needed.to_string()),
        };
        let mut rows = vec![("Track:", st.track.clone()), ("Game:", self.translate(&game_title(st.session, st.modes)))];
        if matches!(st.session, Mode::Cup | Mode::Coop) && st.races.1 > 0 {
            rows.push(("Races:", format!("{}/{}", st.races.0, st.races.1)));
        }
        if let Some(c) = &st.credit {
            rows.push(("3D model:", c.clone()));
        }
        rows.push(("Status:", state));
        let mut clickable = Vec::new();
        if let Some(on) = st.share {
            clickable.push(rows.len());
            rows.push(("Pass tracks on:", self.translate(if on { "on" } else { "off" })));
        }
        let mut notes = Vec::new();
        let mut votes = Vec::new();
        if st.lobby.choice == Choice::Vote && !st.running && !st.lobby.proposals.is_empty() {
            notes.push(self.translate("Proposals, click to vote:"));
            for p in &st.lobby.proposals {
                if RULES.game(&p.game) {
                    votes.push(notes.len());
                }
                notes.push(format!("{} ({})", self.translate(&game_title(p.game.session, p.game.modes)), p.votes.len()));
            }
        }
        if let Some(port) = st.port {
            rows.push(("Port :", format!("UDP {port}")));
            let listed = match st.listed {
                Standing::Off => None,
                Standing::Checking => Some("being checked"),
                Standing::Listed => Some("shown there"),
                Standing::Unreachable => Some("not shown: UDP port %1 is closed"),
                Standing::Refused => Some("not accepted there"),
                Standing::Silent => Some("it does not answer"),
            };
            if let Some(l) = listed {
                rows.push(("Public list:", self.translate(l).replace("%1", &port.to_string())));
            }
            if let Some(a) = self.net.own.get(self.net.own_at) {
                if self.net.own.len() > 1 {
                    clickable.push(rows.len());
                    let adapter: String = a.adapter.chars().take(24).collect();
                    rows.push(("Address:", if adapter.is_empty() { a.ip.to_string() } else { format!("{} ({adapter})", a.ip) }));
                }
                clickable.push(rows.len());
                rows.push(("Invitation:", self.translate(if self.net.copied { "copied" } else { "click to copy" })));
            }
        }
        if let Some(port) = st.port.filter(|_| votes.is_empty()) {
            if let Some(a) = self.net.own.get(self.net.own_at) {
                let line = if a.private_only { "In your VPN: %1" } else { "In your network: %1" };
                notes.push(self.translate(line).replace("%1", &join_text(a.ip, port)));
            }
            for line in ["From the internet: open UDP port %1 in your router", "for this computer. The address to give to others is", "shown in your router."] {
                notes.push(self.translate(line).replace("%1", &port.to_string()));
            }
        }
        let pages = st.players.len().div_ceil(screens::PLAYER_PAGE).max(1);
        let page = self.net.players_page.min(pages - 1);
        let players = st.players.iter().skip(page * screens::PLAYER_PAGE).take(screens::PLAYER_PAGE);
        let players = players
            .map(|p| {
                let mut also = Vec::new();
                if !p.online {
                    also.push(self.translate("lost"));
                } else if p.ready && !st.running {
                    also.push(self.translate("ready"));
                }
                if p.points > 0 {
                    also.push(p.points.to_string());
                }
                if p.ping_ms > 0 {
                    also.push(format!("{} ms", p.ping_ms));
                }
                if also.is_empty() { p.name.clone() } else { format!("{} ({})", p.name, also.join(", ")) }
            })
            .collect();
        // Who sits in the lobby while the others drive can go back in.
        let first = if st.admin && !st.running {
            Some(("Start", "Launch"))
        } else {
            (st.running && st.sitting && st.fetch.is_none()).then_some(("Drive", "Launch"))
        };
        let second = match (st.running, st.lobby.choice) {
            (true, _) => None,
            (_, Choice::Vote) => Some(("Propose a game", "Browse")),
            _ => st.admin.then_some(("Choose the game", "Browse")),
        };
        let mut more = Vec::new();
        if !st.running {
            more.push((screens::READY_CARD, if st.ready { "Not ready yet" } else { "Ready" }, "Launch"));
        } else if st.admin && st.list.len() > 1 {
            more.push((NEXT_CARD, "Next challenge", "Browse"));
        }
        if st.fetch.is_some() && st.fetched.is_none() {
            more.push((screens::FETCH_CARD, "Get the track", "Browse"));
        }
        screens::LobbyValues {
            title: "Waiting room",
            list: "Players",
            server: st.server.clone(),
            rows,
            notes,
            players,
            total: st.players.len(),
            page: (page as u32 + 1, pages as u32),
            cards: [first, second],
            more,
            back: "Quit",
            targets: (clickable, votes, false),
        }
    }

    /// The page on which a game is put together: its lines on the left, the server's tracks on the right.
    fn game_values(&self, st: &Status) -> screens::LobbyValues {
        let g = &self.net.draft;
        let on = |b: bool| self.translate(if b { "on" } else { "off" });
        let rows: Vec<_> = knobs(g)
            .into_iter()
            .map(|k| match k {
                Knob::Preset => ("Game:", self.translate(&game_title(g.session, playable(g)))),
                Knob::Session => ("Session:", self.translate(session_title(g.session))),
                Knob::Mode(n) => (mode_label(n), clash(g.session.into(), n).map_or_else(|| on(g.modes.has(n)), |c| self.translate(super::menu_modes::reason(c)))),
                Knob::Options => ("Settings:", self.translate(if g.race_options().is_default() { "as usual" } else { "changed" })),
                Knob::Races => ("Races:", g.races.to_string()),
                Knob::Laps => ("Laps:", g.laps.map_or_else(|| self.translate("as in the track"), |n| n.to_string())),
                Knob::Minutes => ("Time limit:", crate::split_mode::limit_text(g.time_limit_minutes * 60_000)),
                Knob::Tracks => {
                    let how = match g.pick {
                        Pick::InTurn => "in turn",
                        Pick::Random => "random",
                        Pick::Listed => "by hand",
                    };
                    ("Tracks:", self.translate(how))
                }
            })
            .collect();
        let pages = st.list.len().div_ceil(screens::PLAYER_PAGE).max(1);
        let page = self.net.draft_page.min(pages - 1);
        let tracks = st.list.iter().skip(page * screens::PLAYER_PAGE).take(screens::PLAYER_PAGE).map(|t| {
            let title = tmf_ui::colorcode::strip(&t.title);
            // Its number in the order to play.
            match g.tracks.iter().position(|s| *s == t.sha256).filter(|_| g.pick == Pick::Listed) {
                Some(i) => format!("{}. {title}", i + 1),
                None => title,
            }
        });
        screens::LobbyValues {
            title: if st.lobby.choice == Choice::Vote { "Propose a game" } else { "Choose the game" },
            list: "Tracks of the server",
            server: st.server.clone(),
            targets: ((0..rows.len()).collect(), Vec::new(), true),
            rows,
            notes: Vec::new(),
            players: tracks.collect(),
            total: st.list.len(),
            page: (page as u32 + 1, pages as u32),
            cards: [Some(("Ok", "Launch")), None],
            more: Vec::new(),
            back: "Back",
        }
    }

    fn net_dialog(&mut self, d: Dialog, catalog: &Catalog) {
        self.build(catalog);
        self.net.dialog = Some(d);
        self.paint_net_dialog();
        self.sounds.push(UiSound::DialogShown);
    }

    fn paint_net_dialog(&mut self) {
        let Some(base) = self.net_screen() else { return };
        let Some(set) = self.data.as_ref().map(|d| &d.set) else { return };
        let s = match &self.net.dialog {
            Some(Dialog::Join(s, keep)) => {
                let i = s.info().cloned().unwrap_or_default();
                let inside = &self.net.inside;
                let pages = |n: usize, per: usize, at: usize| (at as u32 + 1, n.div_ceil(per).max(1) as u32);
                let line = |t: &TrackLine| screens::JoinTrack {
                    name: t.title.clone(),
                    gold: t.gold_ms.map(screens::race_clock).unwrap_or_default(),
                    banner: t.environment.and_then(|e| self.banner_tex.get(details::ENVIRONMENTS.get(usize::from(e))?).copied().flatten()),
                };
                let v = screens::JoinValues {
                    name: s.name.clone(),
                    comment: inside.comment.clone(),
                    game: self.translate(&s.modes.map_or_else(|| session_title(i.mode).to_string(), |m| game_title(i.mode, m))),
                    limit: match inside.limit {
                        details::Limit::None => screens::Limit::None,
                        details::Limit::Minutes(m) => screens::Limit::Time(format!("{:02}:{:02}:00", m / 60, m % 60)),
                        details::Limit::Points(p) => screens::Limit::Points(p.to_string()),
                    },
                    players: (usize::from(i.players), usize::from(i.max_players)),
                    names: inside.names.as_ref().map(|(n, names)| (names.clone(), pages(*n, details::PLAYERS, inside.at.0))),
                    said: s.said.is_some(),
                    ping_ms: s.said.as_ref().and_then(|s| s.ping_ms),
                    tracks: match &inside.tracks {
                        Some((_, t)) => t.iter().map(line).collect(),
                        None if i.title.is_empty() => Vec::new(),
                        None => vec![screens::JoinTrack { name: i.title.clone(), ..Default::default() }],
                    },
                    tracks_total: inside.tracks.as_ref().map(|(n, _)| (*n, pages(*n, details::TRACKS, inside.at.1))),
                    favourite: keep.then_some(s.favourite),
                };
                screens::network_join(base, set, &v)
            }
            Some(Dialog::Key) => screens::network_key(base, set),
            Some(Dialog::OtherKey { text, wrong }) => screens::network_other_key(base, set, text.chars().count(), *wrong),
            Some(Dialog::Search(text)) => screens::network_search(base, set, &format!("{text}_")),
            Some(Dialog::Unfavour(_)) => ask(base, set, "Are you sure you want to remove\nthis server from your favorites?"),
            Some(Dialog::Public) => {
                let text = "Show this game to everybody in the list of servers?\nYour internet address will be visible to all,\nand UDP port %1 has to be open in your router.";
                ask(base, set, &self.translate(text).replace("%1", &self.net.setup.port.to_string()))
            }
            Some(Dialog::Address(text)) => screens::network_address(base, set, &format!("{text}_")),
            Some(Dialog::Password { text, again, .. }) => screens::network_password(base, set, text.chars().count(), *again),
            Some(Dialog::Connecting) => screens::network_connecting(base, set),
            Some(Dialog::Leave) => {
                let host = self.net.status.as_ref().is_some_and(|s| s.port.is_some());
                ask(base, set, if host { "End the game for all players?" } else { "Leave the game?" })
            }
            Some(Dialog::Stranger(_)) => ask(base, set, STRANGER),
            Some(Dialog::Fetch(size)) => {
                let mb = format!("{:.1}", f64::from(*size) / 1e6);
                ask(base, set, &self.translate("Get this track from the server (%1 MB)?\nIt goes into your OpenTMF folder.").replace("%1", &mb))
            }
            Some(Dialog::Share) => {
                let mut text = self.translate("Give your tracks to players who lack them?");
                let models: Vec<_> = self.net.status.iter().flat_map(|s| &s.list).filter(|t| t.model).collect();
                if !models.is_empty() {
                    text += "\n";
                    text += &self.translate("These 3D models are by others, check their licence:");
                    for t in models.iter().take(MAX_CREDITS) {
                        text += &format!("\n{}: {}", t.title, t.credit.as_deref().unwrap_or("?"));
                    }
                    if models.len() > MAX_CREDITS {
                        text += "\n...";
                    }
                }
                ask(base, set, &text)
            }
            None => Some(base),
        };
        if let Some(s) = s {
            self.show(s);
        }
    }

    // ---------------------------------------------------------------- input

    /// Handles what happens on the network pages and in their dialogs; `None` = not ours.
    pub(super) fn net_event(&mut self, ev: &Event, catalog: &Catalog) -> Option<Vec<Request>> {
        if self.net.dialog.is_some() {
            return self.net_dialog_event(ev, catalog);
        }
        // A message over the page.
        if self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some()) {
            return None;
        }
        if let Some((field, text, _)) = self.net.typing.take() {
            if *ev == Event::Back {
                self.build(catalog);
                return Some(Vec::new());
            }
            commit(&mut self.net.setup, &field, &text);
        }
        let id = match ev {
            Event::Activated(id) => id.as_str(),
            Event::Back => "CardBack",
        };
        let (base, index) = match id.split_once('#') {
            Some((b, i)) => (b, i.parse::<usize>().ok()),
            None => (id, None),
        };
        match (self.nav.current().to_string().as_str(), base) {
            ("FrameMultiLocal", "CardLan") => {
                self.nav.stack.push(LAN.into());
                self.net_search();
                self.build(catalog);
            }
            (LAN, "CardRefresh") => {
                self.net_search();
                self.build(catalog);
            }
            (ONLINE, "CardRefresh" | "ButtonRefresh") => {
                self.net_search();
                self.build(catalog);
            }
            (ONLINE, tab @ ("CardSuggested" | "CardFavorites" | "CardAll")) => {
                self.net.online.open(match tab {
                    "CardSuggested" => OnlineTab::Suggested,
                    "CardFavorites" => OnlineTab::Favourites,
                    _ => OnlineTab::All,
                });
                self.net_rebuild(catalog);
            }
            (ONLINE, "ButtonFilterGameMode") => {
                self.net.online.next_filter();
                self.net_rebuild(catalog);
            }
            (ONLINE, "ButtonSearch") => self.net_dialog(Dialog::Search(self.net.online.search.clone()), catalog),
            (ONLINE, "ButtonUp") => {
                self.net.online.search.clear();
                self.build(catalog);
            }
            (ONLINE, "CardsGrid") => {
                let (card, cross) = match id.strip_suffix(screens::NOT_FAVOURITE) {
                    Some(c) => (c.trim_end_matches('/'), true),
                    None => (id, false),
                };
                let i = card.split_once('#').and_then(|(_, i)| i.parse::<usize>().ok());
                match i.and_then(|i| self.net.online.at(&self.net.found, i)) {
                    Some(s) if cross => self.net_dialog(Dialog::Unfavour(s.address), catalog),
                    Some(s) if !s.foreign() => self.net_look(s, true, catalog),
                    _ => {}
                }
            }
            (ONLINE, b) if b.ends_with("Page") => {
                self.net.online.page = turn(self.net.online.page, self.net.online.pages(&self.net.found), b);
                self.build(catalog);
            }
            (LAN | ONLINE, "CardCreate") => {
                if self.net.setup.name.is_empty() {
                    let nickname = if self.anonymous { String::new() } else { tmf_ui::colorcode::strip(&self.profile.nickname) };
                    self.net.setup.name = tmf_mp::name::clean(&nickname).unwrap_or_else(|| "OpenTMF".into());
                }
                self.net.models = tmf_paths::tracks3d_dir().filter(|_| RULES.mods).map(|d| library::list(&d)).unwrap_or_default().into_iter().filter(|e| e.finished).collect();
                self.net.model = None;
                self.nav.stack.push(CREATE.into());
                self.build(catalog);
            }
            (LAN | ONLINE, screens::ADDRESS_CARD) => self.net_dialog(Dialog::Address(String::new()), catalog),
            (ONLINE, screens::KEY_CARD) => self.net_dialog(Dialog::Key, catalog),
            (LAN, screens::CLEAR_CARD) => {
                self.net.addresses.clear();
                self.build(catalog);
                return Some(vec![Request::Net(NetRequest::Forget)]);
            }
            (LAN, "GridServers") => {
                let picked = index.and_then(|i| self.net.found.get(self.net.page * screens::SERVER_PAGE + i)).map(Server::from).filter(|s| !s.foreign());
                if let Some(s) = picked {
                    self.net_look(s, false, catalog);
                }
            }
            (LAN, "GridPlayers") => {
                if let Some(a) = index.and_then(|i| self.net.addresses.get(i)).cloned() {
                    return Some(self.net_connect(a, String::new(), catalog));
                }
            }
            (LAN, b) if b.ends_with("Page") => {
                self.net.page = turn(self.net.page, self.net.found.len().div_ceil(screens::SERVER_PAGE), b);
                self.build(catalog);
            }
            (CREATE, "EnumGameMode") => {
                self.net.setup.game = next_preset(&self.net.setup.game);
                self.build(catalog);
            }
            (CREATE, "EntryNetModels") => {
                let next = self.net.model.map_or(0, |i| i + 1);
                self.net.model = (next < self.net.models.len()).then_some(next);
                self.build(catalog);
            }
            (CREATE, "EntryNetPublic") if self.net.setup.public => {
                self.net.setup.public = false;
                self.build(catalog);
            }
            (CREATE, "EntryNetPublic") => self.net_dialog(Dialog::Public, catalog),
            (CREATE, b) if b.starts_with("Entry") => {
                self.net.typing = Some((b.to_string(), value(&self.net.setup, b), true));
                self.paint_net_dialog();
            }
            (CREATE, "CardOk") if self.net.model.is_some() => {
                let file = self.net.model.and_then(|i| self.net.models.get(i)).map(library::Entry::file);
                return Some(self.net_host(file.into_iter().collect(), catalog));
            }
            (CREATE, "CardOk") => {
                (self.net.pick, self.hotseat_pick) = (true, true);
                self.playlist_page = 0;
                self.nav.stack.push("FramePlaylistChoose".into());
                self.build(catalog);
            }
            (screens::LOBBY_FRAME, "CardRefresh") => {
                let running = self.net.status.as_ref().is_some_and(|s| s.running);
                return Some(vec![if running { Request::Net(NetRequest::Drive) } else { Request::Net(NetRequest::Start) }]);
            }
            (screens::LOBBY_FRAME, NEXT_CARD) => return Some(vec![Request::Net(NetRequest::Next)]),
            (screens::LOBBY_FRAME, "CardCreate") => {
                self.net.draft = self.net.status.as_ref().map(|s| s.lobby.game.clone()).unwrap_or_default();
                self.net.draft_page = 0;
                self.nav.stack.push(screens::GAME_FRAME.into());
                self.build(catalog);
            }
            (screens::LOBBY_FRAME, screens::READY_CARD) => {
                let ready = self.net.status.as_ref().is_some_and(|s| s.ready);
                return Some(vec![Request::Net(NetRequest::Ready(!ready))]);
            }
            (screens::LOBBY_FRAME, screens::FETCH_CARD) => {
                if let Some(size) = self.net.status.as_ref().and_then(|s| s.fetch) {
                    self.net_dialog(Dialog::Fetch(size), catalog);
                }
            }
            (screens::LOBBY_FRAME, b) if b.starts_with("EntryLobbyNote") => {
                // The first line is the head of the proposals.
                let proposal = b["EntryLobbyNote".len()..].parse::<u8>().ok().and_then(|n| n.checked_sub(1))?;
                return Some(vec![Request::Net(NetRequest::Vote(proposal))]);
            }
            (screens::LOBBY_FRAME, b) if b.starts_with("EntryLobby") => return Some(self.net_lobby_row(b, catalog)),
            (screens::GAME_FRAME, "CardRefresh") => {
                let g = &self.net.draft;
                if g.pick == Pick::Listed && g.tracks.is_empty() {
                    self.show_note("Choose at least one track.", catalog);
                } else {
                    let mut g = Game { modes: playable(g), ..g.clone() };
                    if g.pick == Pick::Listed {
                        g.races = g.tracks.len() as u8;
                    } else {
                        g.tracks.clear();
                    }
                    self.back_to_frame(screens::LOBBY_FRAME, catalog);
                    return Some(vec![Request::Net(NetRequest::Choose(g))]);
                }
            }
            (screens::GAME_FRAME, "GridPlayers") => {
                let track = index.and_then(|i| self.net.status.as_ref()?.list.get(self.net.draft_page * screens::PLAYER_PAGE + i)).map(|t| t.sha256.clone());
                if let Some(t) = track {
                    choose_track(&mut self.net.draft, &t);
                    self.net_rebuild(catalog);
                }
            }
            (screens::GAME_FRAME, b) if b.starts_with("EntryLobby") => {
                let knob = b["EntryLobby".len()..].parse::<usize>().ok().and_then(|n| knobs(&self.net.draft).get(n).copied())?;
                if knob == Knob::Options {
                    self.open_picker(super::menu_modes::Purpose::Server, catalog);
                } else {
                    turn_knob(&mut self.net.draft, knob);
                    self.net_rebuild(catalog);
                }
            }
            (screens::GAME_FRAME, b) if b.ends_with("Page") => {
                let tracks = self.net.status.as_ref().map_or(0, |s| s.list.len());
                self.net.draft_page = turn(self.net.draft_page, tracks.div_ceil(screens::PLAYER_PAGE), b);
                self.build(catalog);
            }
            (screens::LOBBY_FRAME, "CardBack") => self.net_dialog(Dialog::Leave, catalog),
            (screens::LOBBY_FRAME, b) if b.ends_with("Page") => {
                let players = self.net.status.as_ref().map_or(0, |s| s.players.len());
                self.net.players_page = turn(self.net.players_page, players.div_ceil(screens::PLAYER_PAGE), b);
                self.build(catalog);
            }
            _ => return None,
        }
        Some(Vec::new())
    }

    /// A line of the lobby that does something: passing tracks on, copying the invitation.
    fn net_lobby_row(&mut self, id: &str, catalog: &Catalog) -> Vec<Request> {
        let Some(st) = self.net.status.clone() else { return Vec::new() };
        let label = id["EntryLobby".len()..].parse::<usize>().ok().and_then(|n| self.lobby_values(&st).rows.get(n).map(|r| r.0));
        match (label, st.share) {
            (Some("Pass tracks on:"), Some(true)) => return vec![Request::Net(NetRequest::Share(false))],
            (Some("Pass tracks on:"), _) => self.net_dialog(Dialog::Share, catalog),
            (Some("Address:"), _) => {
                self.net.own_at = (self.net.own_at + 1) % self.net.own.len().max(1);
                self.net.copied = false;
                self.net_rebuild(catalog);
            }
            (Some("Invitation:"), _) => {
                if let (Some(a), Some(port)) = (self.net.own.get(self.net.own_at), st.port) {
                    tmf_shell::clipboard::set_text(&Invite { host: a.ip.to_string(), port, server: st.key }.to_string());
                    self.net.copied = true;
                    self.net_rebuild(catalog);
                }
            }
            _ => {}
        }
        Vec::new()
    }

    /// Builds the page again with the focus where it was.
    pub(super) fn net_rebuild(&mut self, catalog: &Catalog) {
        let focus = self.state.focused().map(|t| t.id.clone());
        self.build(catalog);
        if let Some(f) = focus {
            self.state.focus_id(&f);
        }
    }

    fn net_dialog_event(&mut self, ev: &Event, catalog: &Catalog) -> Option<Vec<Request>> {
        let id = match ev {
            Event::Activated(id) => id.as_str(),
            Event::Back => "ButtonCancel",
        };
        match (self.net.dialog.clone()?, id) {
            (Dialog::Join(s, _), "ButtonJoin") => {
                if s.info().is_some_and(|i| i.password) {
                    self.net_dialog(Dialog::Password { address: s.address, text: String::new(), again: false }, catalog);
                } else {
                    return Some(self.net_connect(s.address, String::new(), catalog));
                }
            }
            (Dialog::Join(..), b) if b.ends_with("PagePlayers") || b.ends_with("PageChallenges") => {
                let inside = &mut self.net.inside;
                let pages = |list: Option<usize>, per: usize| list.unwrap_or(0).div_ceil(per).max(1);
                if let Some(b) = b.strip_suffix("Players") {
                    inside.at.0 = turn(inside.at.0, pages(inside.names.as_ref().map(|n| n.0), details::PLAYERS), b);
                    inside.ask(Page::Players((inside.at.0 * details::PLAYERS) as u16));
                } else {
                    inside.at.1 = turn(inside.at.1, pages(inside.tracks.as_ref().map(|t| t.0), details::TRACKS), b.trim_end_matches("Challenges"));
                    inside.ask(Page::Tracks((inside.at.1 * details::TRACKS) as u16));
                }
            }
            (Dialog::Key, "ButtonNo") => self.net_dialog(Dialog::OtherKey { text: String::new(), wrong: false }, catalog),
            (Dialog::Key, "ButtonYes") => {
                let copied = net_play::copy_own_key(self.anonymous || self.scripted);
                self.build(catalog);
                match copied {
                    Ok(()) => self.show_note("Your key is copied.\nPaste it on the other computer under \"My key\".", catalog),
                    Err(e) => {
                        eprintln!("Network: {e}");
                        self.show_note("The key could not be read.", catalog);
                    }
                }
            }
            (Dialog::OtherKey { .. }, "ButtonCancel") => self.net_dialog(Dialog::Key, catalog),
            (Dialog::OtherKey { text, .. }, "ButtonOk") => match tmf_mp::key_text::parse(&text) {
                Some(key) => match net_play::take_key(&key, self.anonymous || self.scripted) {
                    Ok(()) => {
                        self.build(catalog);
                        self.show_note("This is your key now. The old one is kept beside it.", catalog);
                    }
                    Err(e) => {
                        eprintln!("Network: {e}");
                        self.show_note("The key could not be saved.", catalog);
                    }
                },
                None => {
                    self.net.dialog = Some(Dialog::OtherKey { text, wrong: true });
                    self.paint_net_dialog();
                }
            },
            (Dialog::Join(mut s, true), screens::FAVOURITE_BUTTON) => {
                s.favourite = !s.favourite;
                if self.net_favour(&s, catalog) {
                    self.net_dialog(Dialog::Join(s, true), catalog);
                }
            }
            (Dialog::Unfavour(address), "ButtonYes") => {
                let s = Server { address, name: String::new(), said: None, modes: None, favourite: false };
                if self.net_favour(&s, catalog) {
                    self.build(catalog);
                }
            }
            (Dialog::Search(text), "ButtonOk") => {
                (self.net.online.search, self.net.online.page) = (text.trim().to_string(), 0);
                self.build(catalog);
            }
            (Dialog::Address(text), "ButtonOk") => {
                if Invite::parse(&text).is_ok() {
                    return Some(self.net_connect(text.trim().to_string(), String::new(), catalog));
                }
                self.show_note("This is not a valid address.", catalog);
            }
            (Dialog::Password { address, text, .. }, "ButtonOk") => return Some(self.net_connect(address, text, catalog)),
            (Dialog::Connecting, "ButtonAbort" | "ButtonCancel") => {
                self.build(catalog);
                return Some(vec![Request::Net(NetRequest::Leave)]);
            }
            (Dialog::Stranger(address), "ButtonYes") => {
                self.net_dialog(Dialog::Connecting, catalog);
                return Some(vec![Request::Net(NetRequest::Join { address, password: String::new(), trust: true })]);
            }
            (Dialog::Fetch(_), "ButtonYes") => {
                self.build(catalog);
                return Some(vec![Request::Net(NetRequest::Fetch)]);
            }
            (Dialog::Share, "ButtonYes") => {
                self.build(catalog);
                return Some(vec![Request::Net(NetRequest::Share(true))]);
            }
            (Dialog::Public, "ButtonYes") => {
                self.net.setup.public = true;
                self.build(catalog);
            }
            (Dialog::Leave, "ButtonYes") => {
                self.net_closed(None, catalog);
                return Some(vec![Request::Net(NetRequest::Leave)]);
            }
            (_, "ButtonCancel" | "ButtonNo") => self.build(catalog),
            // The bar at the top stays usable over dialogs.
            _ => return None,
        }
        Some(Vec::new())
    }

    /// Keeps a server or lets go of it; `false`: that failed, a message says so.
    fn net_favour(&mut self, s: &Server, catalog: &Catalog) -> bool {
        // Automated runs leave the player's list alone.
        let Some(dir) = tmf_paths::shared_dir().filter(|_| !self.anonymous && !self.scripted) else { return true };
        let list = if s.favourite { favourites::add(&dir, favourites::Favourite { name: s.name.clone(), address: s.address.clone() }) } else { favourites::remove(&dir, &s.address) };
        match list {
            Ok(l) => self.net.online.set_favourites(l),
            Err(e) => {
                eprintln!("Network: {e}");
                self.show_note("The favourites could not be saved.", catalog);
                return false;
            }
        }
        true
    }

    /// "Play Online" of the main menu.
    pub(super) fn net_open_online(&mut self, catalog: &Catalog) {
        self.nav.stack.push(ONLINE.into());
        self.net_search();
        self.build(catalog);
    }

    fn net_connect(&mut self, address: String, password: String, catalog: &Catalog) -> Vec<Request> {
        self.net_go(NetRequest::Join { address, password, trust: false }, catalog)
    }

    /// Joins or opens a game.
    fn net_go(&mut self, r: NetRequest, catalog: &Catalog) -> Vec<Request> {
        if matches!(r, NetRequest::Join { .. }) {
            self.net_dialog(Dialog::Connecting, catalog);
        }
        vec![Request::Net(r)]
    }

    /// Opens the window of a server and asks it for what the window shows.
    fn net_look(&mut self, s: Server, keep: bool, catalog: &Catalog) {
        // Automated runs never ask the network.
        let quiet = self.anonymous || self.scripted;
        let to = Invite::parse(&s.address).ok().filter(|to| !quiet || to.host == HERE);
        let look = to.and_then(|to| Look::start(to).inspect_err(|e| eprintln!("Network: {e}")).ok());
        self.net.inside = Inside { look, ..Default::default() };
        self.net.inside.ask(Page::Players(0));
        self.net.inside.ask(Page::Tracks(0));
        self.net_dialog(Dialog::Join(s, keep), catalog);
    }

    fn net_look_poll(&mut self) {
        if !matches!(self.net.dialog, Some(Dialog::Join(..))) {
            self.net.inside = Inside::default();
            return;
        }
        let new: Vec<_> = self.net.inside.look.iter().flat_map(|l| std::iter::from_fn(|| l.poll())).collect();
        let mut news = false;
        for (page, d) in new {
            if let Details::Tracks { tracks, .. } = &d {
                let of = tracks.iter().filter_map(|t| details::ENVIRONMENTS.get(usize::from(t.environment?)).copied()).collect::<Vec<_>>();
                of.into_iter().for_each(|c| {
                    self.banner_texture(Some(c));
                });
            }
            news |= self.net.inside.learn(page, d);
        }
        if news {
            let focus = self.state.focused().map(|t| t.id.clone());
            self.paint_net_dialog();
            if let Some(f) = focus {
                self.state.focus_id(&f);
            }
        }
    }

    /// The tracks for a game were chosen (`start_series`).
    pub(super) fn net_host(&mut self, tracks: Vec<PathBuf>, catalog: &Catalog) -> Vec<Request> {
        self.back_to_frame(CREATE, catalog);
        // The way there led over the pages of the track choice, not away from the servers.
        let public = self.net.setup.public && self.net_may_list();
        self.net_go(NetRequest::Host(HostSetup { tracks, public, ..self.net.setup.clone() }), catalog)
    }

    /// Only a game opened from the page of the servers can be put on the public list.
    fn net_may_list(&self) -> bool {
        self.net.list.is_some() && self.net_home() == ONLINE
    }

    /// The list from the settings.
    pub(super) fn net_list(&mut self, setting: Option<&str>) {
        self.net.list = public_list(setting);
    }

    pub(crate) fn net_typing_open(&self) -> bool {
        self.net.typing.is_some() || matches!(self.net.dialog, Some(Dialog::Address(_) | Dialog::Search(_) | Dialog::Password { .. } | Dialog::OtherKey { .. }))
    }

    /// `false`: nothing of ours takes text.
    pub(crate) fn net_type(&mut self, typed: &str) -> bool {
        if let Some((field, text, fresh)) = self.net.typing.as_mut() {
            if std::mem::take(fresh) {
                text.clear();
            }
            let (allowed, max) = accepts(field);
            append(text, typed, allowed, max);
        } else {
            match self.net.dialog.as_mut() {
                Some(Dialog::Address(text)) => append(text, typed, |c| c.is_ascii_graphic(), MAX_ADDRESS),
                Some(Dialog::Search(text)) => append(text, typed, |c| !c.is_control(), tmf_mp::name::MAX_NAME_CHARS),
                Some(Dialog::Password { text, .. }) => append(text, typed, |c| !c.is_control(), MAX_PASSWORD),
                Some(Dialog::OtherKey { text, wrong }) => {
                    *wrong = false;
                    append(text, typed, |c| c.is_ascii_graphic(), MAX_KEY);
                }
                _ => return false,
            }
        }
        self.paint_net_dialog();
        true
    }

    pub(super) fn net_backspace(&mut self) -> bool {
        if let Some((_, text, fresh)) = self.net.typing.as_mut() {
            *fresh = false;
            text.pop();
        } else {
            match self.net.dialog.as_mut() {
                Some(Dialog::Address(text) | Dialog::Search(text) | Dialog::Password { text, .. }) => {
                    text.pop();
                }
                Some(Dialog::OtherKey { text, wrong }) => {
                    *wrong = false;
                    text.pop();
                }
                _ => return false,
            }
        }
        self.paint_net_dialog();
        true
    }

    /// Enter while text is typed.
    pub(super) fn net_confirm(&mut self, catalog: &Catalog) -> Option<Vec<Request>> {
        if let Some((field, text, _)) = self.net.typing.take() {
            commit(&mut self.net.setup, &field, &text);
            self.build(catalog);
            return Some(Vec::new());
        }
        self.net_typing_open().then(|| self.net_dialog_event(&Event::Activated("ButtonOk".into()), catalog)).flatten()
    }

    // ---------------------------------------------------------------- search and session

    fn net_search(&mut self) {
        self.net.found.clear();
        self.net.page = 0;
        // Automated runs never ask the network.
        let quiet = self.anonymous || self.scripted;
        let started = if quiet { Search::here() } else { Search::network() };
        self.net.search = started.inspect_err(|e| eprintln!("Network: no search ({e})")).ok();
        if self.nav.current() == ONLINE {
            let dir = tmf_paths::shared_dir().filter(|_| !quiet);
            self.net.online.ask(dir.map(|d| favourites::load(&d)).unwrap_or_default());
            // Asked only now that the player looks at the servers.
            self.net.online.ask_list(self.net.list.clone().filter(|l| !quiet || l.host == HERE));
        }
    }

    /// Once per frame: games found since the last one.
    pub(super) fn net_poll(&mut self, catalog: &Catalog) {
        self.net_look_poll();
        let mut news = self.net.online.poll();
        if let Some(search) = &self.net.search {
            let before = self.net.found.len();
            let ours = |f: &Found| Server::from(f).is_ours();
            self.net.found.extend(std::iter::from_fn(|| search.poll()).filter(ours));
            if !search.running() {
                // It may have found something between the two calls.
                self.net.found.extend(std::iter::from_fn(|| search.poll()).filter(ours));
                self.net.search = None;
                // The page says "searching" until then.
                news |= self.net.found.is_empty();
            }
            news |= self.net.found.len() != before;
        }
        let modal = self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some());
        if news && matches!(self.nav.current(), LAN | ONLINE) && !modal {
            self.net_rebuild(catalog);
        }
    }

    pub(super) fn net_addresses(&mut self, list: &[String]) {
        if self.net.addresses != list {
            self.net.addresses = list.to_vec();
        }
    }

    /// State of the session while the menus are shown; opens the lobby once connected.
    pub fn net_status(&mut self, status: Status, catalog: &Catalog) {
        if !status.connected || self.net.status.as_ref() == Some(&status) {
            return;
        }
        // Another page may lie over the lobby (options, profile).
        if !self.nav.stack.iter().any(|f| f == screens::LOBBY_FRAME) {
            self.net.own = if status.port.is_some() { addresses::own() } else { Vec::new() };
            self.net.own_at = 0;
            (self.net.players_page, self.net.copied) = (0, false);
            let home = self.net_home();
            if let Some(k) = self.nav.stack.iter().position(|f| f == home) {
                self.nav.stack.truncate(k + 1);
            }
            self.nav.stack.push(screens::LOBBY_FRAME.into());
            self.net.status = Some(status);
            self.build(catalog);
            return;
        }
        self.net.status = Some(status);
        let modal = self.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some());
        if self.nav.current() != screens::LOBBY_FRAME || modal && self.net.dialog.is_none() {
            return;
        }
        match &self.net.dialog {
            Some(_) => self.paint_net_dialog(),
            None => self.net_rebuild(catalog),
        }
    }

    /// The session is over: back to the list of games, with the reason.
    pub fn net_closed(&mut self, why: Option<&str>, catalog: &Catalog) {
        self.net.status = None;
        if self.nav.stack.iter().any(|f| f == screens::LOBBY_FRAME) {
            self.back_to_frame(self.net_home(), catalog);
        } else {
            self.build(catalog);
        }
        if let Some(why) = why {
            self.show_note(why, catalog);
        }
    }

    /// Another server than last time answers under the address: only a deliberate yes joins it.
    pub fn net_stranger(&mut self, address: String, catalog: &Catalog) {
        self.net_closed(None, catalog);
        self.net_dialog(Dialog::Stranger(address), catalog);
    }

    /// The game wants a password, or another one than was given.
    pub fn net_password(&mut self, address: String, again: bool, catalog: &Catalog) {
        self.net_closed(None, catalog);
        self.net_dialog(Dialog::Password { address, text: String::new(), again }, catalog);
    }
}

/// Header of the pages reached from "Play Online".
const ONLINE_HEADER: (&str, &str) = ("Play Online", "Multiplayer");

/// The only list automated runs ask.
const HERE: &str = "127.0.0.1";

/// 3D models named in the question before tracks are passed on.
const MAX_CREDITS: usize = 6;

fn ask(mut base: Screen, set: &tmf_menu::set::MenuSet, text: &str) -> Option<Screen> {
    base.overlay_screen(screens::ask_yes_no(set, text)?);
    Some(base)
}

pub(super) fn mode_label(name: &str) -> &'static str {
    tmf_modes::catalog::info(name).map_or("", |i| i.title)
}

/// How others reach the port; the usual one may be left out.
fn join_text(ip: Ipv4Addr, port: u16) -> String {
    if port == tmf_mp::DEFAULT_PORT { ip.to_string() } else { format!("{ip}:{port}") }
}

fn row(f: &Found) -> screens::ServerRow {
    let s = Server::from(f);
    match s.info() {
        Some(i) => screens::ServerRow {
            name: i.server.clone(),
            players: usize::from(i.players),
            locked: i.password,
            mode: mode_icon(i.mode),
            foreign: false,
        },
        None => screens::ServerRow { name: s.name, foreign: true, ..Default::default() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_values_are_limited_and_nonsense_is_ignored() {
        let mut s = HostSetup::default();
        let old = s.clone();
        for (field, text) in [("EntryMaxPlayers", ""), ("EntryNetPort", ""), ("EntryServerName", "..."), ("EntryTimeAttackLimit", "0"), ("EntryTimeAttackLimit", "x")] {
            commit(&mut s, field, text);
        }
        assert_eq!(s, old);
        for (field, text) in [("EntryMaxPlayers", "99"), ("EntryNetPort", "99999"), ("EntryServerName", " Mein  Spiel "), ("EntryTimeAttackLimit", "2:30"), ("EntryRoundPoints", "0")] {
            commit(&mut s, field, text);
        }
        assert_eq!((s.max_players, s.port, s.name.as_str(), s.game.time_limit_minutes, s.game.points_limit), (tmf_mp::MAX_PLAYERS, 65_535, "Mein Spiel", 2, 1));
        commit(&mut s, "EntryMaxPlayers", "1");
        assert_eq!(s.max_players, 2, "a game for one is no network game");
    }

    #[test]
    fn typing_stops_at_the_limit_of_the_entry() {
        let mut t = String::new();
        let (allowed, max) = accepts("EntryNetPort");
        append(&mut t, "2a3:600", allowed, max);
        append(&mut t, "99", allowed, max);
        assert_eq!(t, "23600");
    }

    #[test]
    fn the_lobby_says_what_it_waits_for() {
        use tmf_mp::game::Lobby;
        let st = |choice, vote_ends_ms, ready_needed| Status { track: "A".into(), lobby: Lobby { choice, vote_ends_ms, ready_needed, ..Default::default() }, ..Default::default() };
        assert_eq!(waits_for(&st(Choice::Host, None, 0)), "Waiting for the host to start");
        assert_eq!(waits_for(&st(Choice::Host, None, 2)), "Starts when %1 players are ready");
        assert_eq!(waits_for(&st(Choice::Vote, None, 0)), "The game starts by itself soon");
        assert_eq!(waits_for(&st(Choice::Rotation, None, 0)), "Waiting for more players");
        assert_eq!(waits_for(&Status { counting: true, ..st(Choice::Rotation, None, 0) }), "The game starts by itself soon");
        assert_eq!(waits_for(&st(Choice::Vote, Some(5), 0)), "The vote decides what is played");
        assert_eq!(waits_for(&Status::default()), "The server has no track yet.");
    }

    #[test]
    fn pages_stay_in_range() {
        assert_eq!((turn(0, 0, "ButtonNextPage"), turn(0, 3, "ButtonPrevPage"), turn(1, 3, "ButtonLastPage"), turn(2, 3, "ButtonNextPage")), (0, 0, 2, 2));
    }

    #[test]
    #[cfg(not(feature = "mods"))]
    fn only_the_games_of_the_original_are_put_together() {
        let mut g = Game::default();
        assert_eq!(knobs(&g), [Knob::Session, Knob::Minutes, Knob::Tracks]);
        turn_knob(&mut g, Knob::Session);
        assert_eq!((g.session, knobs(&g)), (Mode::Rounds, vec![Knob::Session, Knob::Laps, Knob::Tracks]));
        turn_knob(&mut g, Knob::Session);
        assert_eq!(g, Game::default());
        assert_eq!((next_preset(&g).session, next_preset(&next_preset(&g))), (Mode::Rounds, g));
    }

    #[test]
    #[cfg(feature = "mods")]
    fn a_game_is_put_together_line_by_line() {
        use tmf_mp::game::presets;
        let mut g = Game::default();
        for _ in 0..presets().len() {
            turn_knob(&mut g, Knob::Preset);
            assert!(presets().iter().any(|p| p.game.session == g.session && p.game.modes == g.modes));
        }
        let mut g = Game { session: Mode::Cup, ..Game::default() };
        assert!(knobs(&g).contains(&Knob::Races) && !knobs(&g).contains(&Knob::Minutes));
        let timed = |football| knobs(&Game { session: Mode::TimeAttack, modes: Modes { football, ..Default::default() }, ..Default::default() }).contains(&Knob::Minutes);
        assert_eq!([false, true].map(timed), [true, false], "a football match ends by its own clock");
        for session in [Mode::TimeAttack, Mode::Rounds, Mode::Cup, Mode::Coop] {
            (g.session, g.modes) = (session, Modes::default());
            for name in Modes::NAMES {
                turn_knob(&mut g, Knob::Mode(name));
                assert_eq!(g.modes.has(name), clash(session.into(), name).is_none(), "{session:?} {name}");
            }
        }
        assert_eq!(g.modes, Modes::ALL);
        g.session = Mode::Cup;
        assert!(!playable(&g).coop && playable(&g).items && g.modes.coop);
        turn_knob(&mut g, Knob::Mode("items"));
        assert!(!g.modes.items && g.modes.portal);
        for t in ["a", "b", "a", "c"] {
            choose_track(&mut g, t);
        }
        assert_eq!((g.pick, g.tracks.clone()), (Pick::Listed, vec!["b".to_string(), "c".to_string()]));
        assert!(!knobs(&g).contains(&Knob::Races), "as many races as tracks chosen");
        g.races = 7;
        turn_knob(&mut g, Knob::Races);
        assert_eq!(g.races, RACES[0], "a value of another page starts the list anew");
    }

    /// Clicks through "Play Online" with the menus of the installed game; nothing leaves this computer.
    #[test]
    #[cfg(feature = "mods")]
    #[ignore = "needs the game's packs"]
    fn the_page_of_the_servers_leads_everywhere() {
        use std::time::{Duration, Instant};
        use tmf_mp::msg::GameInfo;
        let packs = tmf_paths::find_packs(None).expect("Packs folder");
        let catalog = Catalog::empty();
        let mut m = MenuFront::start(Some(packs), "de".into(), Some("wait"), true);
        let end = Instant::now() + Duration::from_secs(120);
        while m.screen.is_none() {
            assert!(Instant::now() < end && m.error.is_none(), "{:?}", m.error);
            m.poll(&catalog);
            std::thread::sleep(Duration::from_millis(20));
        }
        let run = |m: &mut MenuFront, steps: &str| {
            m.script = super::super::parse_script(steps);
            let mut asked = Vec::new();
            while !m.script.is_empty() {
                asked.extend(m.step_script(&catalog, false));
            }
            assert!(!m.script_failed, "{steps} on {}", m.nav.current());
            asked
        };
        let joined = |r: Vec<Request>| match r.as_slice() {
            [Request::Net(NetRequest::Join { address, password, trust: false })] => (address.clone(), password.clone()),
            _ => panic!("{} requests", r.len()),
        };
        run(&mut m, "go:CardMultiplayer");
        assert_eq!(m.nav.current(), ONLINE);
        let found = |n: u8, name: &str, password| Found {
            address: format!("10.0.0.{n}:23600").parse().unwrap(),
            server: tmf_mp::secure::Id([n; 32]),
            info: Some(GameInfo { players: n, max_players: 8, mode: Mode::Cup, password, server: name.into(), title: String::new(), physics: crate::net_play::physics() }),
            ping_ms: 5,
        };
        (m.net.search, m.net.found) = (None, vec![found(2, "Eins", false), found(1, "Zwei", true)]);
        m.build(&catalog);

        run(&mut m, &format!("go:CardsGrid#0,go:{}", screens::FAVOURITE_BUTTON));
        assert!(matches!(&m.net.dialog, Some(Dialog::Join(s, true)) if s.name == "Eins" && s.favourite), "{:?}", m.net.dialog);
        run(&mut m, "back");
        assert!(m.net.dialog.is_none() && m.nav.current() == ONLINE);
        let (address, password) = joined(run(&mut m, "go:CardsGrid#0,go:ButtonJoin"));
        assert!(address.contains("10.0.0.2") && address.contains('#') && password.is_empty(), "{address}");
        m.net_closed(None, &catalog);
        assert_eq!(m.nav.current(), ONLINE, "back to where the player came from");
        assert_eq!(joined(run(&mut m, "go:CardsGrid#1,go:ButtonJoin,type:secret,confirm")).1, "secret");
        m.net_closed(None, &catalog);

        let window = |m: &MenuFront, id: &str| m.screen.as_ref().and_then(|s| s.runtime.texts.get(id).cloned());
        run(&mut m, "go:CardsGrid#0");
        let players = Details::Players { comment: "Hallo".into(), limit: details::Limit::Minutes(8), named: 9, names: vec!["Ada".into(); 8] };
        assert!(m.net.inside.learn(Page::Players(0), players.clone()));
        assert!(m.net.inside.learn(Page::Tracks(0), Details::Tracks { total: 1, tracks: vec![TrackLine { title: "A & B".into(), gold_ms: Some(25_000), environment: Some(0) }] }));
        m.paint_net_dialog();
        for (id, text) in [("/EntryComment", "Hallo"), ("/EntryTimeLimit", "00:08:00"), ("/LabelPageCounterPlayers", "1 / 2"), ("GridChallenges#0/EntryName", "A & B"), ("GridChallenges#0/EntryGoldTime", "0:25.00")] {
            assert_eq!(window(&m, id).as_deref(), Some(text), "{id}");
        }
        run(&mut m, "go:ButtonNextPagePlayers");
        assert!(m.net.inside.at == (1, 0) && !m.net.inside.learn(Page::Players(0), players), "an answer for the page before");
        run(&mut m, "back");
        m.net_look_poll();
        assert!(m.net.inside.comment.is_empty());

        // The own key: copied without being shown, or another one in its place.
        assert!(run(&mut m, &format!("go:{}", screens::KEY_CARD)).is_empty());
        assert!(matches!(m.net.dialog, Some(Dialog::Key)));
        assert!(run(&mut m, "go:ButtonNo,type:opentmf-secret-abc,confirm").is_empty());
        assert!(matches!(&m.net.dialog, Some(Dialog::OtherKey { wrong: true, text }) if text == "opentmf-secret-abc"), "nothing typed is lost");
        run(&mut m, "back,go:ButtonNo");
        assert!(m.net_type(&tmf_mp::key_text::of(&tmf_mp::secure::Identity::new())));
        assert!(run(&mut m, "confirm").is_empty());
        run(&mut m, "back");
        assert!(run(&mut m, &format!("go:{},go:ButtonYes", screens::KEY_CARD)).is_empty() && m.net.dialog.is_none());

        // The message that it is copied.
        run(&mut m, "go:ButtonOk");
        run(&mut m, "go:ButtonSearch,type:zwei,confirm");
        assert_eq!(m.net.online.shown(&m.net.found).len(), 1);
        run(&mut m, "go:ButtonUp,go:ButtonFilterGameMode");
        assert!(m.net.online.shown(&m.net.found).is_empty(), "no time attack here");
        run(&mut m, "go:CardFavorites");
        assert_eq!(m.net.online.tab, OnlineTab::Favourites);
        run(&mut m, "go:CardSuggested");
        assert_eq!(m.net.online.shown(&m.net.found).len(), 2);
        assert_eq!(joined(run(&mut m, &format!("go:{},type:127.0.0.1:5,confirm", screens::ADDRESS_CARD))).0, "127.0.0.1:5");
        m.net_closed(None, &catalog);

        run(&mut m, "go:CardCreate");
        assert_eq!(m.nav.current(), CREATE);
        run(&mut m, "back");
        assert_eq!(m.nav.current(), ONLINE);
        run(&mut m, "go:CardBack");
        assert_eq!(m.nav.current(), "FrameMain");
    }

    #[test]
    fn the_usual_port_is_left_out() {
        let ip = Ipv4Addr::new(192, 168, 0, 5);
        assert_eq!((join_text(ip, tmf_mp::DEFAULT_PORT).as_str(), join_text(ip, 5000).as_str()), ("192.168.0.5", "192.168.0.5:5000"));
    }
}
