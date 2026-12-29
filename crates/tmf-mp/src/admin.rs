//! Running a server: one interface for the launcher, the command line and a web page.
//!
//! [`Request`] and [`Reply`] are plain data and travel as JSON ([`Request::from_json`], [`Reply::to_json`]), whichever
//! way they come:
//! - over the encrypted game connection, from a key with the role owner or admin,
//! - from inside the program through [`Admin`]: launcher, command line and web page. They establish the role themselves:
//!   only the parent process or a logged-in session may reach it, and that is the owner.
//!
//! A track file is no part of a request. Whoever takes it in parts (a web page, JSON lines) collects it first, at most
//! [`MAX_UPLOAD`] bytes, and hands it over whole with [`Admin::upload`]. What has to outlive the program goes through
//! [`Store`]; the caller supplies it.
//!
//! What is played ([`crate::game`]) is chosen inside the frame of the [`Settings`], by the owner or by a vote.
//!
//! Everything in a request is untrusted, also from an admin: [`Settings::check`] and the track reader decide.

use crate::game::{Choice, Frame, Game, Lobby, MAX_PRESETS, Modes, Needs, Obstacle, Preset, Sessions, obstacle};
use crate::name::{MAX_COMMENT_CHARS, MAX_NAME_BYTES};
use crate::panel::{Click, Panel};
use crate::records::Records;
use crate::talk::{Ballot, Motion};
use crate::track::Track;
use crate::MAX_PLAYERS;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Longest request or reply as JSON.
pub const MAX_JSON: usize = 1024 * 1024;
/// Largest track file.
pub const MAX_UPLOAD: usize = 32 * 1024 * 1024;
/// Lines and bytes per line of [`Status::log`].
pub const LOG_LINES: usize = 40;
pub const LOG_LINE_BYTES: usize = 200;
pub const MAX_TRACKS: usize = 500;
/// All tracks of a server together, for uploads; the owner can put more into the folder.
pub const MAX_TRACKS_BYTES: u64 = 2 << 30;
/// Known people (roles, bans, names, friends).
pub const MAX_PEOPLE: usize = 4096;
pub const MAX_RACES: u8 = 32;
pub const MAX_PASSWORD_BYTES: usize = 64;

/// What a key may do on this server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Banned,
    #[default]
    Player,
    /// Everything but roles.
    Admin,
    Owner,
}

/// Who sees the names of the players before joining.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayerNames {
    Nobody,
    /// Only computers of the same network.
    #[default]
    Lan,
    Everybody,
}

fn usual<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

fn yes(on: &bool) -> bool {
    *on
}

/// Lines and characters of [`Panels::welcome_text`].
pub const WELCOME_LINES: usize = 5;
pub const WELCOME_CHARS: usize = 300;

/// What the server shows at the edge of the players' screens ([`crate::panel`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Panels {
    /// The players by time or points.
    pub live: bool,
    /// The best checked times on the track; kept from the moment this is on.
    pub records: bool,
    /// This track and the next one.
    pub track: bool,
    /// A button that calls a vote for the next track, while [`Settings::ballots`] is on.
    pub vote: bool,
    /// The owner's own, from `panels.json` or [`Request::SetPanels`].
    pub own: bool,
    /// The text below, for a while after a player has come.
    pub welcome: bool,
    pub welcome_text: String,
}

impl Panels {
    pub fn any(&self) -> bool {
        self.live || self.records || self.track || self.vote || self.own || self.welcome
    }

    fn check(&self) -> Result<(), String> {
        let t = &self.welcome_text;
        let clean = t.chars().all(|c| c == '\n' || crate::name::is_visible(c));
        let short = t.lines().count() <= WELCOME_LINES && t.chars().count() <= WELCOME_CHARS && t.lines().all(|l| l.chars().count() <= crate::panel::MAX_TEXT);
        if clean && short { Ok(()) } else { Err(format!("welcome_text: at most {WELCOME_LINES} lines of {} visible characters, together {WELCOME_CHARS}", crate::panel::MAX_TEXT)) }
    }
}

/// Everything about a server that can be changed while it runs; `server.toml` holds the same.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub name: String,
    /// `None` in a reply: see `has_password`. In a request `None` keeps the password, an empty one removes it.
    pub password: Option<String>,
    /// Only in replies.
    pub has_password: bool,
    /// Only people on the list ([`Request::Allow`]), admins and the owner get in.
    pub friends_only: bool,
    pub max_players: usize,
    pub visible_in_lan: bool,
    /// Shown to everybody in the public list of servers ([`crate::listing`]), with its internet address. Left out when it
    /// is off: programs from before there was a list refuse a field they do not know.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub public: bool,
    /// One line about the server, with format codes, seen before joining. Left out like `public`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comment: String,
    #[serde(skip_serializing_if = "usual")]
    pub player_names: PlayerNames,
    /// Passes on tracks a player lacks.
    pub share_tracks: bool,
    /// Session types that may be chosen.
    pub sessions: Sessions,
    /// Modes that may be chosen or that a track may need.
    pub modes: Modes,
    /// Allows tracks made of a 3D model.
    pub track3d: bool,
    /// Who chooses the game in the lobby.
    pub choice: Choice,
    /// Time to vote, counted from the first proposal.
    pub vote_seconds: u32,
    /// The game the server starts with, and always plays with [`Choice::Rotation`].
    pub game: Game,
    /// Own presets, besides [`crate::game::presets`].
    pub presets: Vec<Preset>,
    /// Longest round trip of a player in ms; 0 = no limit. Collisions lose their force above 100 ms from player to player.
    pub max_ping_ms: u32,
    /// The lobby waits for [`Request::Start`], or until so many players are ready; 0 = not by itself.
    pub start_when_ready: u8,
    /// Or until so many seconds after the first player came; 0 = not by itself.
    pub start_after_seconds: u32,
    /// The seconds count only while so many players are there, at most `max_players`; 0 = one is enough. This and the next
    /// one are left out while they are 0, like `public`.
    #[serde(skip_serializing_if = "usual")]
    pub start_min_players: u8,
    /// A race of a cup, a round and a match of football end after so many minutes even if nobody has finished or won; 0 = never.
    #[serde(skip_serializing_if = "usual")]
    pub longest_race_minutes: u8,
    /// Whoever drives so many minutes without touching anything only watches until they do, where others wait for them
    /// (everything but time attack); 0 = never. Left out like the ones above.
    #[serde(skip_serializing_if = "usual")]
    pub idle_minutes: u8,
    /// Players write to each other. This and `ballots` are left out while they are on: programs from before there was a
    /// chat refuse a field they do not know.
    #[serde(skip_serializing_if = "yes")]
    pub chat: bool,
    /// Players vote on the next track, and with [`Choice::Vote`] on another game, while one is on.
    #[serde(skip_serializing_if = "yes")]
    pub ballots: bool,
    /// Left out while all are off, like `public`.
    #[serde(skip_serializing_if = "usual")]
    pub panels: Panels,
    /// Fields of a newer version, kept as they are. A server never takes them from a request.
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            name: "OpenTMF".into(),
            password: None,
            has_password: false,
            friends_only: false,
            max_players: 8,
            visible_in_lan: true,
            public: false,
            comment: String::new(),
            player_names: PlayerNames::default(),
            share_tracks: false,
            sessions: Sessions::default(),
            modes: Modes::ALL,
            track3d: true,
            choice: Choice::Host,
            vote_seconds: 30,
            game: Game::default(),
            presets: Vec::new(),
            max_ping_ms: 0,
            start_when_ready: 0,
            start_after_seconds: 0,
            start_min_players: 0,
            longest_race_minutes: 0,
            idle_minutes: 0,
            chat: true,
            ballots: true,
            panels: Panels::default(),
            other: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// The first mistake, for display.
    pub fn check(&self) -> Result<(), String> {
        let range = |name: &str, v: usize, lo: usize, hi: usize| if (lo..=hi).contains(&v) { Ok(()) } else { Err(format!("{name}: {v} is not between {lo} and {hi}")) };
        if crate::name::clean(&self.name).as_deref() != Some(self.name.as_str()) {
            return Err(format!("name: 1 to {MAX_NAME_BYTES} bytes of visible characters"));
        }
        if crate::name::clean_comment(&self.comment) != self.comment {
            return Err(format!("comment: one line of at most {MAX_COMMENT_CHARS} letters, digits and signs"));
        }
        range("password", self.password.as_ref().map_or(0, String::len), 0, MAX_PASSWORD_BYTES)?;
        range("max_players", self.max_players, 1, MAX_PLAYERS)?;
        range("start_when_ready", usize::from(self.start_when_ready), 0, self.max_players)?;
        range("start_after_seconds", self.start_after_seconds as usize, 0, 3600)?;
        range("start_min_players", usize::from(self.start_min_players), 0, MAX_PLAYERS)?;
        range("longest_race_minutes", usize::from(self.longest_race_minutes), 0, 120)?;
        range("idle_minutes", usize::from(self.idle_minutes), 0, 120)?;
        range("max_ping_ms", self.max_ping_ms as usize, 0, 2000)?;
        range("vote_seconds", self.vote_seconds as usize, 5, 600)?;
        range("presets", self.presets.len(), 0, MAX_PRESETS)?;
        self.panels.check()?;
        self.presets.iter().try_for_each(Preset::check)?;
        self.game.check()?;
        match obstacle(&self.frame(), self.game.session, self.game.modes, Needs::default()) {
            Some(o) => Err(format!("game: {}", o.text())),
            None => Ok(()),
        }
    }

    /// Car football that could be on the large arena, on a server with too few places for 5 against 5: how many can play
    /// in each team, for a hint.
    pub fn few_places(&self) -> Option<usize> {
        let football = self.game.modes.football && self.game.options.football.arena != 1;
        (football && self.max_players < 2 * crate::lineup::TEAM_MOST).then_some(self.max_players / 2)
    }

    pub fn frame(&self) -> Frame {
        Frame { sessions: self.sessions, modes: self.modes, track3d: self.track3d }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// The one-time code the server printed on its first start makes the sender the owner. The only request open to
    /// everybody.
    Pair { code: String },
    Status,
    /// Everybody the server has a note about.
    People,
    Kick { player: u8 },
    /// `id` here and below: [`Person::id`].
    Ban { id: String },
    Unban { id: String },
    /// Owner only; the last owner cannot be removed.
    SetRole { id: String, role: Role },
    /// Name, role and place on the list of friends go from one key to another, for a player who lost the key. The new one
    /// must have been here. A key with a role needs the owner.
    Transfer { from: String, to: String },
    /// List for [`Settings::friends_only`].
    Allow { id: String },
    Disallow { id: String },
    /// Open to every player.
    Tracks,
    /// `sha256`: [`TrackRow::sha256`].
    RemoveTrack { sha256: String },
    /// All tracks in the new order.
    OrderTracks { sha256: Vec<String> },
    /// Looks into the folder of the tracks again: new files join the list, those that are gone leave it. The answer comes
    /// at once, what was found stands in the log.
    ReadTracks,
    Settings,
    /// Takes effect with the next track where the current race depends on it.
    ChangeSettings { settings: Settings },
    /// What is played next, from the lobby on. For the owner and admins, whoever else may choose.
    Choose { game: Game },
    /// Open to every player with [`Choice::Vote`]; replaces their proposal before.
    Propose { game: Game },
    /// Open to every player: number in [`Lobby::proposals`].
    Vote { proposal: u8 },
    /// Open to every player. Answer: [`Reply::Lobby`], then again with every change.
    Lobby,
    /// This and the next three are open to every player. Only for servers that say so ([`crate::talk::Switches`]).
    /// Answer: [`Reply::Listening`], then [`Reply::Chat`] and [`Reply::Ballot`] with everything new.
    Listen,
    /// A line for everybody.
    Chat { text: String },
    /// Asks the players; the caller's own vote is a yes. Alone on the server it is done at once.
    Call { what: Motion },
    /// May be changed until the end.
    Ballot { yes: bool },
    CancelBallot,
    /// Open to every player where teams are drawn ([`crate::lineup`]): only watches from now on, or plays again from the
    /// next match on. Answer: [`Reply::Sits`]. The line "/afk" in the chat does the same, in turn. Elsewhere it only
    /// brings back who was idle ([`Settings::idle_minutes`]).
    Sit { on: bool },
    /// This and the next one are open to every player. Only for servers that say so ([`crate::talk::Switches::panels`]).
    /// [`Reply::Panels`] comes by itself from then on, first with all of them, then with what has changed.
    Watch,
    /// A button of a panel was clicked.
    Press { panel: String, action: u16 },
    /// The panels of one source, in place of its last ones; an empty list takes them away. `from`: any name but "server"
    /// ([`crate::panel::is_name`]). `seconds`: they go by themselves when nothing new comes for so long.
    SetPanels { from: String, panels: Vec<Panel>, #[serde(default)] seconds: Option<u32> },
    /// The clicks on the panels of a source since the last time. Answer: [`Reply::Clicks`].
    TakeClicks { from: String },
    /// Starts from the lobby.
    Start,
    /// Next track now.
    Next,
    /// The race that is on starts again, on the same track. It does not count.
    Restart,
    /// Ends the race that is on.
    End,
    /// Owner only: a new one-time code for [`Request::Pair`] or a web login, valid for ten minutes; an older one is void.
    NewCode,
    /// Owner only: says goodbye to the players and ends the server.
    Stop,
}

impl Request {
    pub fn needs(&self) -> Role {
        match self {
            Request::Pair { .. } | Request::Tracks | Request::Lobby | Request::Propose { .. } | Request::Vote { .. } => Role::Player,
            Request::Listen | Request::Chat { .. } | Request::Call { .. } | Request::Ballot { .. } => Role::Player,
            Request::Watch | Request::Press { .. } | Request::Sit { .. } => Role::Player,
            Request::SetRole { .. } | Request::NewCode | Request::Stop => Role::Owner,
            _ => Role::Admin,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Reply {
    Done,
    Error { why: Refusal, text: String },
    Status(Status),
    People { people: Vec<Person> },
    Tracks { tracks: Vec<TrackRow> },
    Settings { settings: Settings },
    Code { code: String },
    Lobby { lobby: Lobby },
    /// What is switched on; comes again when that changes. `panels` is left out while there are none.
    Listening { chat: bool, ballots: bool, #[serde(default, skip_serializing_if = "std::ops::Not::not")] panels: bool },
    Chat { player: u8, text: String },
    /// The sender only watches, or plays again from the next match on. `idle`: comes by itself
    /// ([`Settings::idle_minutes`]); the program answers the first touch with [`Request::Sit`].
    Sits { on: bool, #[serde(default, skip_serializing_if = "std::ops::Not::not")] idle: bool },
    /// `None`: there is none any more. `passed`: how the last one ended; `None`: it was called off.
    Ballot { ballot: Option<Ballot>, passed: Option<bool> },
    /// New and changed panels, and the names of those that are gone. `whole`: there are no others.
    Panels {
        #[serde(default)]
        whole: bool,
        #[serde(deserialize_with = "crate::panel::readable")]
        set: Vec<Panel>,
        #[serde(default)]
        gone: Vec<String>,
    },
    Clicks { clicks: Vec<Click> },
}

/// For a page that has own words for it; [`Reply::Error`] also carries an English text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// Not with this role.
    Role,
    /// Wrong or used up pairing code.
    Code,
    /// No such player, person or track.
    Unknown,
    /// Value out of its limits, or not possible right now.
    Value,
    /// The file is no playable track.
    Track,
    /// Too many or too large.
    Limit,
    /// Could not be written to disk; nothing was changed.
    Store,
    /// Not understood.
    Request,
}

impl Reply {
    pub fn error(why: Refusal, text: impl Into<String>) -> Reply {
        Reply::Error { why, text: text.into() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub version: String,
    pub name: String,
    /// "host:port" is not known to the server; a page puts its own address in front of this.
    pub port: u16,
    pub server_id: String,
    pub uptime_s: u64,
    /// "lobby", "loading", "countdown", "race", "results" or "over".
    pub phase: String,
    /// Until the start in the countdown, until the end in a race with a limit.
    pub left_ms: Option<u32>,
    /// Since the start of the race.
    pub race_ms: Option<u32>,
    pub race: u16,
    pub races: u8,
    /// Checksum of the current track, see [`TrackRow`]; empty while there is none to play.
    pub track: String,
    pub max_players: usize,
    pub players: Vec<PlayerRow>,
    /// Finishes are driven again by the server. Never with a mode that moves cars: then only its clock counts.
    pub checks_times: bool,
    /// Since the start somebody has joined over the internet, so it can be reached from there.
    pub from_outside: bool,
    /// How the server stands in the public list ([`crate::listing::Standing::name`]); empty: not asked for, or no list.
    pub listed: String,
    /// Bytes from and to all players since the start.
    pub received: u64,
    pub sent: u64,
    /// The last lines, oldest first; without addresses.
    pub log: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerRow {
    /// For [`Request::Kick`].
    pub player: u8,
    pub id: String,
    pub short_id: String,
    pub name: String,
    pub role: Role,
    pub online: bool,
    /// In the race, not only watching.
    pub racing: bool,
    /// Marked as ready in the lobby.
    pub ready: bool,
    pub points: u32,
    pub best_ms: Option<u32>,
    pub last_ms: Option<u32>,
    /// Round trip, 0 = not measured yet.
    pub ping_ms: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    /// The public key as text.
    pub id: String,
    pub short_id: String,
    /// The name this key owns on the server.
    pub name: String,
    pub role: Role,
    pub friend: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackRow {
    /// 64 hex digits; names the track in requests.
    pub sha256: String,
    pub uid: String,
    pub title: String,
    pub size: u64,
    /// Made of a 3D model.
    pub model: bool,
    /// Author and licence of the model.
    pub credit: Option<String>,
    /// Modes it cannot do without, see [`TrackRow::needed`].
    pub needs: Modes,
    /// Those of them that came after version 0.4: it refuses a whole list with a name it does not know.
    #[serde(skip_serializing_if = "Modes::is_empty")]
    pub needs_new: Modes,
    /// Why it cannot be played on this server at all.
    pub obstacle: Option<Obstacle>,
    pub start_places: u8,
    pub item_boxes: u16,
    pub laps: u32,
    pub current: bool,
}

impl TrackRow {
    pub fn needed(&self) -> Modes {
        self.needs.and(self.needs_new)
    }
}

/// A running server, for the parts of the program around it. Neither method waits for a player or the network, only for
/// the server's own thread.
pub trait Admin: Send + Sync {
    /// `role` was established by the caller; [`Request::needs`] is checked against it here.
    fn handle(&self, role: Role, request: Request) -> Reply;
    /// `name` only tells the kind of file (its ending).
    fn upload(&self, role: Role, name: &str, bytes: Vec<u8>) -> Reply;
    /// Whether this is the open one-time code ([`crate::pairing`]); uses it up. All callers share one limit on tries.
    fn check_code(&self, code: &str) -> bool;
    /// The picture of a track ([`Track::picture`]); `sha256`: [`TrackRow::sha256`].
    fn picture(&self, _sha256: &str) -> Option<Vec<u8>> {
        None
    }
}

/// Finds the tracks of a folder and says what is wrong with the files left out; runs beside the server's thread.
pub type Scan = Box<dyn FnOnce() -> Result<(Vec<Track>, Vec<String>), String> + Send>;

/// Keeps what an admin changed. Every method is all or nothing: on an error the old state stays, on disk too.
pub trait Store: Send {
    fn save_settings(&mut self, settings: &Settings) -> Result<(), String>;
    fn save_people(&mut self, people: &[Person]) -> Result<(), String>;
    /// Stores a file that was already read in full as this track. The name on disk comes from the checksum, never from
    /// the sender. Returns the track with its place on disk.
    fn add_track(&mut self, track: &Track, bytes: &[u8]) -> Result<Track, String>;
    fn remove_track(&mut self, track: &Track) -> Result<(), String>;
    fn save_order(&mut self, tracks: &[Track]) -> Result<(), String>;
    fn save_records(&mut self, _: &Records) -> Result<(), String> {
        Ok(())
    }
    /// For [`Request::ReadTracks`]; `None`: there is no folder.
    fn scan(&self) -> Option<Scan> {
        None
    }
    /// The list after a scan; only for a store that names every track it uses.
    fn save_found(&mut self, _tracks: &[Track]) -> Result<(), String> {
        Ok(())
    }
}

/// Changes last until the end of the program; a server without a folder.
pub struct Forgetful;

impl Store for Forgetful {
    fn save_settings(&mut self, _: &Settings) -> Result<(), String> {
        Ok(())
    }
    fn save_people(&mut self, _: &[Person]) -> Result<(), String> {
        Ok(())
    }
    fn add_track(&mut self, _: &Track, _: &[u8]) -> Result<Track, String> {
        Err("this server has no folder for tracks".into())
    }
    fn remove_track(&mut self, _: &Track) -> Result<(), String> {
        Ok(())
    }
    fn save_order(&mut self, _: &[Track]) -> Result<(), String> {
        Ok(())
    }
}

fn from_json<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, String> {
    if bytes.len() > MAX_JSON {
        return Err("too long".into());
    }
    serde_json::from_slice(bytes).map_err(|e| e.to_string())
}

impl Request {
    pub fn from_json(bytes: &[u8]) -> Result<Request, String> {
        from_json(bytes)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

impl Reply {
    pub fn from_json(bytes: &[u8]) -> Result<Reply, String> {
        from_json(bytes)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{GridOrder, Mode};

    #[test]
    fn requests_read_as_a_page_would_write_them() {
        assert_eq!(Request::from_json(br#"{"do":"status"}"#), Ok(Request::Status));
        assert_eq!(Request::from_json(br#"{"do":"kick","player":3}"#), Ok(Request::Kick { player: 3 }));
        let change = Request::from_json(br#"{"do":"change_settings","settings":{"name":"Kart","choice":"vote","game":{"session":"cup","modes":{"items":true},"start_order":"standings","points":[9,7]}}}"#).unwrap();
        let Request::ChangeSettings { settings: s } = change else { panic!() };
        assert_eq!((s.choice, s.game.session, s.game.start_order, s.game.points.as_slice(), s.game.races), (Choice::Vote, Mode::Cup, GridOrder::Standings, &[9, 7][..], 4));
        assert!(s.game.modes.items && !s.game.modes.portal);
        for bad in [&b"{}"[..], br#"{"do":"explode"}"#, br#"{"do":"kick","player":300}"#, br#"{"do":"kick","player":1,"all":true}"#, b"[[[["] {
            assert!(Request::from_json(bad).is_err());
        }
        assert!(Request::from_json(&vec![b' '; MAX_JSON + 1]).is_err());
    }

    #[test]
    fn settings_of_a_newer_version_stay_whole() {
        let s = br#"{"name":"Kart","chat":false,"weather":{"rain":[1,2]}}"#;
        let s: Settings = serde_json::from_slice(s).unwrap();
        assert!(s.name == "Kart" && !s.chat && s.ballots && s.check().is_ok());
        let again = serde_json::to_value(&s).unwrap();
        assert_eq!((&again["weather"]["rain"][1], &again["chat"]), (&2.into(), &false.into()));
        assert_eq!(serde_json::from_value::<Settings>(again).unwrap(), s);
        let usual = serde_json::to_value(Settings::default()).unwrap();
        assert!(["chat", "ballots", "panels", "start_min_players", "longest_race_minutes", "idle_minutes"].iter().all(|k| usual.get(k).is_none()), "version 0.4.1 would refuse them");
    }

    #[test]
    fn ballots_read_as_a_page_would_write_them() {
        assert_eq!(Request::from_json(br#"{"do":"call","what":"next"}"#), Ok(Request::Call { what: Motion::Next }));
        let game = Request::Call { what: Motion::Game(Game::default()) };
        assert_eq!(Request::from_json(&game.to_json()), Ok(game));
        assert_eq!(Request::from_json(br#"{"do":"ballot","yes":true}"#), Ok(Request::Ballot { yes: true }));
    }

    #[test]
    fn replies_round_trip() {
        let all = [
            Reply::Done,
            Reply::error(Refusal::Code, "used up"),
            Reply::Status(Status { players: vec![PlayerRow::default()], ..Default::default() }),
            Reply::Tracks { tracks: vec![TrackRow { credit: Some("A, CC BY 4.0".into()), needs_new: Modes { football: true, ..Default::default() }, ..Default::default() }] },
            Reply::Settings { settings: Settings::default() },
            Reply::Listening { chat: true, ballots: false, panels: true },
            Reply::Panels { whole: true, set: Vec::new(), gone: vec!["file:club".into()] },
            Reply::Clicks { clicks: vec![Click { panel: "club".into(), action: 7, player: 1, id: "k".into(), name: "Ada".into() }] },
            Reply::Chat { player: 3, text: "Hi".into() },
            Reply::Ballot { ballot: Some(Ballot { what: Motion::Next, by: None, yes: 1, no: 2, ends_ms: 5 }), passed: None },
            Reply::Ballot { ballot: None, passed: Some(true) },
        ];
        for r in all {
            assert_eq!(Reply::from_json(&r.to_json()), Ok(r));
        }
    }

    #[test]
    fn five_against_five_needs_ten_places() {
        let mut s = Settings::default();
        assert_eq!((s.max_players, s.few_places()), (8, None), "only football asks for them");
        s.game.modes.football = true;
        assert_eq!(s.few_places(), Some(4));
        s.game.options.football.arena = 1;
        assert_eq!(s.few_places(), None);
        (s.game.options.football.arena, s.max_players) = (2, 9);
        assert_eq!(s.few_places(), Some(4));
        s.max_players = 10;
        assert_eq!(s.few_places(), None);
    }

    #[test]
    fn settings_out_of_their_limits_are_refused() {
        assert_eq!(Settings::default().check(), Ok(()));
        let bad: [fn(&mut Settings); 11] = [
            |s| s.panels.welcome_text = "1\n2\n3\n4\n5\n6".into(),
            |s| s.panels.welcome_text = "Hi\u{202e}".into(),
            |s| s.panels.welcome_text = "x".repeat(81),
            |s| s.name = "\n".into(),
            |s| s.max_players = 33,
            |s| s.game.races = 0,
            |s| s.game.points = vec![1; 17],
            |s| s.vote_seconds = 0,
            |s| s.sessions.timeattack = false,
            |s| s.presets = vec![Preset { name: "\n".into(), game: Game::default() }],
            |s| s.password = Some("x".repeat(MAX_PASSWORD_BYTES + 1)),
        ];
        for change in bad {
            let mut s = Settings::default();
            change(&mut s);
            assert!(s.check().is_err());
        }
    }
}
