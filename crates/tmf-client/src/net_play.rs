//! Network play (docs/netzspiel.md): from the menu (`menu_net`), or `--host` and `--join`. The own car is driven by the own
//! simulation as always (`net_sim`); the other cars are drawn from the states the server passes on. What is played,
//! with which modes, is the server's word, not the add-ons of this computer.

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use glam::{Mat4, Quat, Vec3};
use tmf_menu::screens::{NetHud, PositionCard, RANK_ROWS, RaceHudValues, RankRow, race_clock, race_delta};
use tmf_modes::View;
use tmf_modes::football::Pitch;
use tmf_modes::items::Flight;
use tmf_modes::options::RaceModes;
use tmf_modes::portals::Change;
use tmf_mp::admin::{Reply, Request, Role, Settings, TrackRow};
use tmf_mp::client::{ClientConfig, ClientEvent};
use tmf_mp::clock::Stamper;
use tmf_mp::cup::Table;
use tmf_mp::flow::{Mode as NetMode, Phase as NetPhase, RaceResult};
use tmf_mp::game::{Choice, Game, Lobby, Modes as NetModes, presets};
use tmf_mp::identity;
use tmf_mp::interp::RemoteCar;
use tmf_mp::invite::Invite;
use tmf_mp::known::Known;
use tmf_mp::listing::{self, Standing};
use tmf_mp::modes::{Tag, collision, portal, rules};
use tmf_mp::panel::{Item as PanelItem, Panel};
use tmf_mp::msg::{PhaseInfo, Reason, ScoreRow, ToServer, TrackOffer, digest};
use tmf_mp::secure::{Id, Identity};
use tmf_mp::server::{Server, ServerConfig, ServerEvent};
use tmf_mp::talk::{self, Motion, Switches};
use tmf_mp::track::Track;
use tmf_mp::udp::{self, ClientHandle, ServerHandle};
use tmf_mp::verify::Verifier;
use tmf_mp::key_text;
use tmf_render::{CarHandle, DynamicMeshId, DynamicObject, SceneRenderer};
use tmf_scene::*;
use tmf_track3d::grid::{Place, Placed};
use tmf_ui::{LoadingInfo, Screen};

use crate::catalog::Catalog;
use crate::ghost::{OPPONENT_TINT, TooClose};
use crate::input::{KeyMap, KeyState, Pad};
use crate::menu::menu_race_net::NetRace;
use crate::modes::{Job, Modes, collision as cars, football};
use crate::net_sim::{self, BumperSim, Online, lock};
use crate::net_talk::Talk;
use crate::net_track::{Finder, Local};
use crate::cup_table::{Area, Sheet};
use crate::podium::Podium;
use crate::modes::portal::sim::Shared;
use crate::modes::portal::view::{Cuts, draw_halves};
use crate::sim_factory::TrackRequest;
use crate::sim_thread::{Cmd, StartPhase};
use crate::net_rules::{self, NEEDS_MODS, RULES, TRACK_NEEDS_MODS};
use crate::{App, Phase, course, experiment, modes, name_tag, race_hud, start_grid, track3d};

// -------------------------------------------------------------------- command line

#[derive(Clone, Debug, Default)]
pub struct NetArgs {
    host: bool,
    join: Option<String>,
    mode: NetMode,
    modes: NetModes,
    port: Option<u16>,
    /// The password comes in the first line of the standard input: other programs can read a command line.
    password: bool,
    name: Option<String>,
    check: bool,
}

impl NetArgs {
    pub fn option(&mut self, arg: &str, value: impl FnOnce() -> Result<String, String>) -> Result<(), String> {
        match arg {
            "--host" => self.host = true,
            "--join" => {
                let v = value()?;
                Invite::parse(&v)?;
                self.join = Some(v);
            }
            "--net-mode" => {
                let v = value()?;
                self.mode = NetMode::from_word(&v).ok_or_else(|| format!("--net-mode: expected timeattack, rounds, cup or coop, got '{v}'"))?;
            }
            "--net-modes" => {
                let v = value()?;
                self.modes = NetModes::named(v.split(',').map(str::trim).filter(|m| !m.is_empty())).map_err(|m| format!("--net-modes: unknown mode '{m}'"))?;
            }
            "--net-port" => {
                let v = value()?;
                self.port = Some(v.parse().ok().filter(|p| *p != 0).ok_or_else(|| format!("--net-port: invalid port '{v}'"))?);
            }
            "--net-password-stdin" => self.password = true,
            "--net-name" => self.name = Some(value()?),
            "--net-check" => self.check = true,
            _ => return Err(format!("unknown option '{arg}'")),
        }
        Ok(())
    }

    fn wanted(&self) -> bool {
        self.host || self.join.is_some()
    }

    /// `track`: the file of `--track`; `alone`: another option that rules network play out.
    pub fn check(&self, track: Option<&Path>, alone: bool) -> Result<(), String> {
        if !self.wanted() {
            return Ok(());
        }
        if self.host && self.join.is_some() {
            return Err("--host already takes part, --join is for the others".into());
        }
        if alone {
            return Err("--host and --join do not go together with --split or --mock".into());
        }
        if self.host && !track.is_some_and(tmf_mp::track::is_track) {
            return Err("--host needs a track (--track <file.Challenge.Gbx>)".into());
        }
        if self.host && !RULES.game(&Game { session: self.mode, modes: self.modes, ..Game::default() }) {
            return Err(NEEDS_MODS.into());
        }
        Ok(())
    }

    fn read_password(&self) -> Result<Option<String>, String> {
        use std::io::{BufRead, Read};
        if !self.password {
            return Ok(None);
        }
        let mut line = String::new();
        let most = tmf_mp::admin::MAX_PASSWORD_BYTES as u64 + 2;
        std::io::stdin().lock().take(most).read_line(&mut line).map_err(|e| format!("--net-password-stdin: {e}"))?;
        Ok(Some(line.trim_end_matches(['\r', '\n']).to_string()).filter(|p| !p.is_empty()))
    }
}

// -------------------------------------------------------------------- the session

struct Other {
    car: RemoteCar,
    /// Rolled angle of the wheels; only shown, so it is not sent.
    spin: f32,
    drawn: Option<Instant>,
    state: CarState,
}

/// Stadium car; for the wheels of the other cars.
const WHEEL_RADIUS_M: f32 = 0.364;
/// Before a start without own places all cars stand on the same spot as the own one.
const START_SPOT_M: f32 = 3.0;

pub struct NetPlay {
    // Dropped in this order: the goodbye still reaches the own server.
    link: ClientHandle,
    host: Option<Host>,
    /// Settings of the own game, for changes from the lobby.
    settings: Option<Settings>,
    /// Settings of the server as it told them, for who runs it.
    server_settings: Option<Settings>,
    /// What the server refused last.
    refused: Option<String>,
    pub talk: Talk,
    /// What the server shows at the edge of the screen; it was asked for it, and the player wants it.
    pub panels: Arc<[Panel]>,
    watching: bool,
    /// Stays out of the matches, as the server says.
    sits: bool,
    /// The server has seen no touch for long; the next one says that somebody is there again.
    idle: bool,
    /// Where the picture of a spectator is taken from.
    stand: Option<Stand>,
    wants_panels: bool,
    /// The tracks this computer hosts, or the file of `--track`.
    given: Vec<PathBuf>,
    /// Session of the menu: it has a lobby.
    menu: Option<Room>,
    /// Automated runs show and print no player names.
    anonymous: bool,
    me: u8,
    role: Role,
    state_hz: u8,
    offer: Option<TrackOffer>,
    finder: Finder,
    searching: bool,
    /// Path of the track `start_load` is about to be called with.
    loading: Option<PathBuf>,
    /// Checksum and laps of the track loaded for the session, and the modes that run with it.
    loaded: Option<([u8; 32], Option<u32>)>,
    /// Laps to drive when they are not the track's own.
    pub laps: Option<u32>,
    ready_sent: bool,
    phase: Option<PhaseInfo>,
    go: Option<u64>,
    /// Start place from 0 and how many there are.
    place: Option<(u8, u8)>,
    places: Vec<CarMotion>,
    /// Car football is played on it.
    pitch: Option<Pitch>,
    spot: Place,
    /// A start signal was given on this track.
    launched: bool,
    run: u16,
    /// Attempt that was announced last, and whether its finish still counts.
    announced: Option<u32>,
    open: bool,
    start_ms: u64,
    gave_up: bool,
    stamper: Stamper,
    next_state: Instant,
    online: Arc<Online>,
    /// Shapes and cards of items and co-op on the current track.
    pub modes: Option<Modes>,
    /// Thrust the server was told of last, and when.
    burned: (u32, Instant),
    /// Body of the own car, for the collisions.
    body: Option<Vec<u8>>,
    /// The race on the track is over: the portals of the next one start anew.
    fresh: bool,
    /// It has just ended, and with it the own attempt.
    over: bool,
    cars: BTreeMap<u8, Other>,
    names: BTreeMap<u8, String>,
    keys: BTreeMap<u8, Id>,
    ready: BTreeSet<u8>,
    scores: BTreeMap<u8, ScoreRow>,
    offline: BTreeSet<u8>,
    delays: BTreeMap<u8, u16>,
    /// Finished this race.
    done: BTreeSet<u8>,
    table: Table,
    result: Option<RaceResult>,
    /// Of the match that just ended.
    ended: Option<View>,
    podium: Option<Podium>,
    /// Shape for the podium, on the current track.
    cube: Option<DynamicMeshId>,
    lobby: Lobby,
    tracks: Vec<TrackRow>,
}

/// A game to open from the menu.
#[derive(Clone, Debug, PartialEq)]
pub struct HostSetup {
    pub name: String,
    /// Empty: none.
    pub password: String,
    pub max_players: usize,
    pub port: u16,
    pub game: Game,
    pub tracks: Vec<PathBuf>,
    /// Shown to everybody in the public list.
    pub public: bool,
}

impl Default for HostSetup {
    fn default() -> Self {
        let game = Game { session: NetMode::TimeAttack, modes: NetModes::default(), ..Game::default() };
        HostSetup { name: String::new(), password: String::new(), max_players: 8, port: tmf_mp::DEFAULT_PORT, game, tracks: Vec::new(), public: false }
    }
}

/// What the network pages of the menu ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum NetRequest {
    /// Open a game on this computer.
    Host(HostSetup),
    /// `trust`: the player has confirmed that the server under this address is another one now.
    Join { address: String, password: String, trust: bool },
    /// Host and admins: the first start, the next track.
    Start,
    Next,
    /// The same track again, for all.
    Restart,
    /// From the lobby into the running race.
    Drive,
    Ready(bool),
    /// Another game: chosen by who may, otherwise proposed to the others.
    Choose(Game),
    Vote(u8),
    /// Get the missing track from the server.
    Fetch,
    /// Host: pass the own tracks on to players who lack them.
    Share(bool),
    /// Who runs the server, in a race: end it, remove or ban a player, change the settings.
    End,
    Kick(Id),
    Ban(Id),
    AskSettings,
    Settings(Box<Settings>),
    CancelBallot,
    /// To all players of the race.
    Chat(String),
    CallNext,
    Ballot(bool),
    /// Show or hide what the server puts at the edge of the screen.
    SwitchPanels,
    /// Only watch the matches from now on, or play again.
    Sit(bool),
    /// Leave the session; the host ends it.
    Leave,
    /// Clear the addresses joined last and the keys known with them.
    Forget,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerLine {
    pub name: String,
    /// `false` while a lost connection is being restored.
    pub online: bool,
    pub ready: bool,
    /// Round trip, in steps of 10 ms.
    pub ping_ms: u16,
    pub points: u32,
}

/// What the lobby shows. Texts are msgids unless they are names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub connected: bool,
    pub online: bool,
    /// UDP port of the own game; `None` as a guest.
    pub port: Option<u16>,
    /// The own game in the public list.
    pub listed: Standing,
    /// Tracks of the own game.
    pub tracks: usize,
    pub server: String,
    pub track: String,
    pub session: NetMode,
    pub modes: NetModes,
    /// Races over and of the game; 0 = no end.
    pub races: (u8, u8),
    /// The game has started.
    pub running: bool,
    /// The clock of the lobby runs; it does not while the server waits for more players.
    pub counting: bool,
    /// The player is in the lobby by choice (or without the track) while the others drive.
    pub sitting: bool,
    pub note: Option<String>,
    pub players: Vec<PlayerLine>,
    /// Owner or admin of the server.
    pub admin: bool,
    pub ready: bool,
    pub lobby: Lobby,
    pub list: Vec<TrackRow>,
    /// The missing track can be had from the server: its size.
    pub fetch: Option<u32>,
    /// Bytes that have arrived, of how many.
    pub fetched: Option<(u32, u32)>,
    /// Author and licence of the 3D model.
    pub credit: Option<String>,
    /// The own tracks are passed on; `None` as a guest.
    pub share: Option<bool>,
    /// For others, without the address: only the router knows that one.
    pub key: Option<Id>,
}

/// Part of a session that was started from the menu.
#[derive(Debug, Default)]
struct Room {
    /// Address joined and whether a password was given; empty for the own game.
    address: String,
    password: bool,
    connected: bool,
    online: bool,
    server: String,
    key: Option<Id>,
    sitting: bool,
    note: Option<String>,
    /// The offered track was looked for already.
    looked: bool,
    /// In the lobby only because the track is not here.
    absent: bool,
    /// Connected, address not kept yet.
    keep: bool,
}

impl Drop for NetPlay {
    fn drop(&mut self) {
        net_sim::set_active(false);
    }
}

#[cfg(feature = "fv")]
fn verifier(packs: Option<&Path>) -> Result<Box<dyn Verifier>, String> {
    let packs = packs.ok_or("--net-check needs the game data (--packs)")?.to_path_buf();
    let open = move |track: &Path| crate::sim_factory::open_track(&packs, track);
    Ok(Box::new(tmf_mp::verify::SimVerifier::new(open).map_err(|e| e.to_string())?))
}

#[cfg(not(feature = "fv"))]
fn verifier(_packs: Option<&Path>) -> Result<Box<dyn Verifier>, String> {
    Err("--net-check needs the real physics (feature fv)".into())
}

/// The host's program has the game data, so its server knows the walls of every track.
#[cfg(feature = "fv")]
fn scenes(packs: Option<&Path>) -> Option<tmf_mp::walls::Scenes> {
    let packs = packs?.to_path_buf();
    Some(Box::new(move |track: &Path| {
        let sim = crate::sim_factory::open_track(&packs, track).map_err(|e| e.to_string())?;
        sim.render_scene().map_err(|e| e.to_string())
    }))
}

#[cfg(not(feature = "fv"))]
fn scenes(_packs: Option<&Path>) -> Option<tmf_mp::walls::Scenes> {
    None
}

/// The player's key. An automated run gets one for this run only: several of them play against each other on one
/// computer, and the same key twice on a server is the same player.
fn own_key(anonymous: bool) -> Result<Identity, String> {
    if anonymous {
        return Ok(Identity::new());
    }
    identity::load_or_create(&tmf_paths::shared_dir().ok_or("no data folder")?.join(identity::FILE))
}

/// Puts the player's key on the clipboard.
pub(crate) fn copy_own_key(anonymous: bool) -> Result<(), String> {
    let text = key_text::of(&own_key(anonymous)?);
    if !anonymous {
        tmf_shell::clipboard::set_text(&text);
    }
    Ok(())
}

/// Makes a pasted key the player's; the next session has it.
pub(crate) fn take_key(key: &Identity, anonymous: bool) -> Result<(), String> {
    if anonymous {
        return Ok(());
    }
    identity::take_over(&tmf_paths::shared_dir().ok_or("no data folder")?.join(identity::FILE), key)
}

/// Key of a game opened here; the launcher's server on this computer has the same, so friends always find the same server.
fn server_key(anonymous: bool) -> Result<Identity, String> {
    if anonymous {
        return Ok(Identity::new());
    }
    identity::load_or_create(&tmf_paths::shared_dir().ok_or("no data folder")?.join("server").join("server.key"))
}

fn known(anonymous: bool) -> Option<Known> {
    tmf_paths::shared_dir().filter(|_| !anonymous).map(|d| Known::load(&d))
}

/// Whom to expect at an address. `Err`: another one than last time, said by its address.
fn expected(to: &Invite, trust: bool, anonymous: bool) -> Result<Option<Id>, String> {
    let Some(mut k) = known(anonymous) else { return Ok(to.server) };
    match k.expected(to) {
        Ok(id) => Ok(id),
        Err(who) if trust => {
            if let Err(e) = k.forget(&who.address) {
                eprintln!("Network: {e}");
            }
            Ok(to.server)
        }
        Err(who) => Err(who.address),
    }
}

/// The session of `--host` or `--join`; `None` without them.
pub fn start(args: &crate::args::Args, nickname: &str, packs: Option<&Path>) -> Result<Option<NetPlay>, String> {
    let a = &args.net;
    if !a.wanted() {
        return Ok(None);
    }
    let anonymous = args.automated();
    let name = a.name.clone().unwrap_or_else(|| player_name(nickname, anonymous));
    let password = a.read_password()?;
    let me = own_key(anonymous)?;
    let given: Vec<PathBuf> = args.replay.clone().filter(|p| tmf_mp::track::is_track(p)).into_iter().collect();
    let mut opened = None;
    let (to, server) = match (&a.join, given.first()) {
        (Some(j), _) => {
            let to = Invite::parse(j)?;
            let server = expected(&to, false, anonymous).map_err(|_| "This is not the server known under this address. Join from the menu to look into it.".to_string())?;
            (to, server)
        }
        (None, Some(path)) => {
            let track = Track::read(path)?;
            if !RULES.track(&track) {
                return Err(TRACK_NEEDS_MODS.into());
            }
            // It starts by itself, with whoever is there.
            let game = Game { session: a.mode, modes: a.modes, ..Game::default() };
            let settings = Settings { name: name.clone(), password: password.clone(), game, choice: Choice::Rotation, ..own_settings() };
            let checks = if a.check { Some(verifier(packs)?) } else { None };
            let port = a.port.unwrap_or(tmf_mp::DEFAULT_PORT);
            let sockets = udp::bind(port).map_err(|e| format!("UDP port {port}: {e}"))?;
            let (host, key) = serve(settings.clone(), vec![track], (checks, scenes(packs)), sockets, &me, anonymous, None)?;
            println!("Network: hosting on UDP port {}", host.handle.port);
            let own = Invite { host: "127.0.0.1".into(), port: host.handle.port, server: Some(key) };
            opened = Some((host, settings));
            (own, Some(key))
        }
        (None, None) => return Err("--host needs a track (--track <file.Challenge.Gbx>)".into()),
    };
    let link = ClientHandle::connect(&to.address(), ClientConfig { name, password, me, server, desk: false, physics: physics() })?;
    Ok(Some(session(link, opened, given, anonymous, None)))
}

type Helpers = (Option<Box<dyn Verifier>>, Option<tmf_mp::walls::Scenes>);

/// The own game.
struct Host {
    handle: ServerHandle,
    /// [`Standing`] as its number.
    listed: Arc<AtomicU8>,
}

impl Host {
    fn standing(&self) -> Standing {
        Standing::ALL.get(usize::from(self.listed.load(Ordering::Relaxed))).copied().unwrap_or_default()
    }
}

/// The public list from the settings: the usual one unless another one is named, none if the name is empty.
pub fn public_list(setting: Option<&str>) -> Option<Invite> {
    listing::parse_list(setting.unwrap_or(listing::DEFAULT_LIST)).unwrap_or_else(|e| {
        eprintln!("Network: list of servers: {e}");
        None
    })
}

fn serve(settings: Settings, tracks: Vec<Track>, (checks, scenes): Helpers, sockets: Vec<std::net::UdpSocket>, me: &Identity, anonymous: bool, list: Option<Invite>) -> Result<(Host, Id), String> {
    let port = sockets.first().and_then(|s| s.local_addr().ok()).map_or(0, |a| a.port());
    let per_address = settings.max_players;
    let cfg = ServerConfig { settings, me: server_key(anonymous)?, owner: Some(me.id()), per_address, port, list, physics: physics(), ..Default::default() };
    let mut server = Server::new(cfg, tracks, checks)?;
    if let Some(s) = scenes {
        server.read_scenes(s);
    }
    let key = server.key();
    let listed = Arc::new(AtomicU8::new(0));
    let word = listed.clone();
    let on_event = move |e| {
        if let ServerEvent::Listing(s) = e {
            word.store(s as u8, Ordering::Relaxed);
        }
    };
    Ok((Host { handle: ServerHandle::spawn(server, sockets, on_event)?, listed }, key))
}

/// What this program drives with, for the comparison with the others.
pub fn physics() -> u16 {
    #[cfg(feature = "fv")]
    return tmf_physics::version() as u16;
    #[cfg(not(feature = "fv"))]
    tmf_mp::PHYSICS
}

/// Name shown to the others.
fn player_name(nickname: &str, anonymous: bool) -> String {
    if anonymous { "Player".into() } else { tmf_ui::colorcode::strip(nickname) }
}

/// Of a game opened here: nobody can choose one this program does not play.
fn own_settings() -> Settings {
    if RULES.mods { Settings::default() } else { Settings { sessions: net_rules::SESSIONS, modes: NetModes::default(), track3d: false, ..Settings::default() } }
}

/// Opens a game on this computer and joins it. The error is a msgid and its argument.
fn open_game(setup: &HostSetup, nickname: &str, packs: Option<&Path>, anonymous: bool, list: Option<Invite>) -> Result<NetPlay, (&'static str, String)> {
    const FAILED: &str = "The game could not be opened: %1";
    let mut tracks: Vec<Track> = Vec::new();
    for p in &setup.tracks {
        match Track::read(p) {
            Ok(t) if !RULES.track(&t) => eprintln!("Network: left out {}: {TRACK_NEEDS_MODS}", t.title),
            Ok(t) => tracks.push(t),
            Err(e) => eprintln!("Network: left out {e}"),
        }
    }
    if tracks.is_empty() {
        return Err(("None of these tracks can be played over the network.", String::new()));
    }
    let given = tracks.iter().map(|t| t.path.clone()).collect();
    let password = Some(setup.password.clone()).filter(|p| !p.is_empty());
    let settings = Settings { name: setup.name.clone(), password: password.clone(), max_players: setup.max_players, game: setup.game.clone(), public: setup.public, ..own_settings() };
    let failed = |e: String| (FAILED, e);
    let sockets = udp::bind(setup.port).map_err(|e| match e.kind() {
        std::io::ErrorKind::AddrInUse => ("Port %1 is already in use. Choose another one.", setup.port.to_string()),
        _ => (FAILED, e.to_string()),
    })?;
    let me = own_key(anonymous).map_err(failed)?;
    let (host, key) = serve(settings.clone(), tracks, (None, scenes(packs)), sockets, &me, anonymous, list).map_err(failed)?;
    let cfg = ClientConfig { name: player_name(nickname, anonymous), password, me, server: Some(key), desk: false, physics: physics() };
    let link = ClientHandle::connect(&format!("127.0.0.1:{}", host.handle.port), cfg).map_err(failed)?;
    Ok(session(link, Some((host, settings)), given, anonymous, Some(Room::default())))
}

/// Why joining did not even begin.
enum NoJoin {
    /// Not the server known under this address.
    Stranger,
    Error(String),
}

fn join_game(address: &str, password: &str, trust: bool, nickname: &str, anonymous: bool) -> Result<NetPlay, NoJoin> {
    let to = Invite::parse(address).map_err(NoJoin::Error)?;
    let server = expected(&to, trust, anonymous).map_err(|_| NoJoin::Stranger)?;
    let password = Some(password.to_string()).filter(|p| !p.is_empty());
    let room = Room { address: address.trim().to_string(), password: password.is_some(), ..Default::default() };
    let me = own_key(anonymous).map_err(NoJoin::Error)?;
    let link = ClientHandle::connect(&to.address(), ClientConfig { name: player_name(nickname, anonymous), password, me, server, desk: false, physics: physics() }).map_err(NoJoin::Error)?;
    Ok(session(link, None, Vec::new(), anonymous, Some(room)))
}

/// Msgid of a session's end for the menu.
fn end_text(reason: Reason) -> &'static str {
    match reason {
        Reason::Older => "Your OpenTMF is older than the one of this game.\nUpdate it to join.",
        Reason::Newer => "This game runs an older OpenTMF than yours.\nIts owner has to update it.",
        Reason::Password => "Wrong password, try again",
        Reason::Full => "The game is full.",
        Reason::Blocked => "Too many attempts. Wait a minute.",
        Reason::Closed => "The game was closed.",
        Reason::Timeout => "No answer. Is the address right, the game open\nand the port open in the router?",
        Reason::Protocol => "The connection broke down.",
        Reason::Banned => "You are banned from this server.",
        Reason::NotInvited => "Only friends of the owner can join here.",
        Reason::Replaced => "You have joined from another computer.",
        Reason::Kicked => "You were removed from the game.",
        Reason::ServerKey => STRANGER,
        Reason::Delay => "Your connection to this server is too slow.",
    }
}

/// Without a frame for this long the session goes on by itself.
pub const HIDDEN: Duration = Duration::from_millis(100);

/// Asked before a server with another key is joined.
pub const STRANGER: &str = "This is not the server you know under this address.\nIt was set up anew, or somebody pretends to be it.\nAsk its owner. Join all the same?";

fn session(link: ClientHandle, opened: Option<(Host, Settings)>, given: Vec<PathBuf>, anonymous: bool, menu: Option<Room>) -> NetPlay {
    net_sim::set_active(true);
    let (host, settings) = opened.unzip();
    NetPlay {
        link,
        host,
        settings,
        server_settings: None,
        refused: None,
        talk: Talk::default(),
        panels: Vec::new().into(),
        watching: false,
        sits: false,
        idle: false,
        stand: None,
        wants_panels: true,
        given,
        menu,
        anonymous,
        me: 0,
        role: Role::Player,
        state_hz: 30,
        offer: None,
        finder: Finder::default(),
        searching: false,
        loading: None,
        loaded: None,
        laps: None,
        ready_sent: false,
        phase: None,
        go: None,
        place: None,
        places: Vec::new(),
        pitch: None,
        spot: Place::default(),
        launched: false,
        run: 0,
        announced: None,
        open: false,
        start_ms: 0,
        gave_up: false,
        stamper: Stamper::default(),
        next_state: Instant::now(),
        online: Online::new(),
        modes: None,
        burned: (0, Instant::now()),
        body: None,
        fresh: false,
        over: false,
        cars: BTreeMap::new(),
        names: BTreeMap::new(),
        keys: BTreeMap::new(),
        ready: BTreeSet::new(),
        scores: BTreeMap::new(),
        offline: BTreeSet::new(),
        delays: BTreeMap::new(),
        done: BTreeSet::new(),
        table: Table::default(),
        result: None,
        ended: None,
        podium: None,
        cube: None,
        lobby: Lobby::default(),
        tracks: Vec::new(),
    }
}

const NO_TRACK: &str = "You do not have this track.";
const OTHER_FILE: &str = "Your file of this track is a different one.";
const NO_TRACK_YET: &str = "The server has no track yet.";
const UNKNOWN_MODE: &str = "This game needs a newer version of OpenTMF.";

enum Search {
    /// The track in use is the one offered.
    Same,
    Load(PathBuf),
    Missing(String),
}

fn shown_name(names: &BTreeMap<u8, String>, anonymous: bool, id: u8) -> String {
    names.get(&id).filter(|_| !anonymous).cloned().unwrap_or_else(|| format!("Player {}", u32::from(id) + 1))
}

impl NetPlay {
    fn name(&self, id: u8) -> String {
        shown_name(&self.names, self.anonymous, id)
    }

    fn mode(&self) -> NetMode {
        self.offer.as_ref().map(|o| o.mode).unwrap_or_default()
    }

    /// What the race menu has to know.
    pub fn race_menu(&self) -> NetRace {
        let room = self.menu.as_ref();
        NetRace {
            mode: self.mode(),
            modes: self.offer.as_ref().map(|o| named(&o.modes)).unwrap_or_default(),
            changed: self.offer.as_ref().is_some_and(|o| !o.options.is_default()),
            game: room.map(|_| self.lobby.game.clone()),
            races: (self.table.races() as u8 + 1, self.offer.as_ref().map_or(0, |o| o.races)),
            laps: self.laps,
            admin: self.role >= Role::Admin,
            host: self.host.is_some(),
            port: self.host.as_ref().map(|h| h.handle.port),
            key: room.and_then(|r| r.key),
            players: self.keys.iter().filter(|(id, _)| **id != self.me).map(|(id, key)| (*key, tmf_ui::colorcode::strip(&self.name(*id)))).collect(),
            settings: self.server_settings.clone(),
            refused: self.refused.clone(),
            ballots: self.talk.on.ballots,
            asked: self.talk.asked(),
            panels: self.talk.on.panels.then_some(self.wants_panels),
            sits: (self.plays_in_teams() || self.idle).then_some(self.sits),
            copied: false,
            server: room.map(|r| r.server.clone()).unwrap_or_default(),
            address: room.filter(|_| self.host.is_none()).map(|r| r.address.clone()).filter(|a| !a.is_empty()),
        }
    }

    fn mode_index(&self, name: &str) -> Option<u8> {
        self.offer.as_ref()?.modes.iter().position(|t| t.name == name).map(|i| i as u8)
    }

    /// The server draws who plays the next match.
    fn plays_in_teams(&self) -> bool {
        self.mode() == NetMode::TimeAttack && self.mode_index("football").is_some()
    }

    /// The others are racing, and nobody started this player.
    fn has_no_part(&self) -> bool {
        self.racing() && !self.launched && self.go.is_none()
    }

    /// Between the start signal of a match and its end, without a part in it.
    fn spectates(&self) -> bool {
        self.plays_in_teams() && self.has_no_part()
    }

    /// Modes and options of the race about to be loaded, as the server announced them.
    pub fn announced_modes(&self) -> RaceModes {
        self.offer.as_ref().map(|o| RaceModes { modes: o.modes.iter().map(|t| t.name.clone()).collect(), options: o.options.clone() }).unwrap_or_default()
    }

    /// The host has not started: nobody loads the track yet.
    fn in_lobby(&self) -> bool {
        self.phase.is_none_or(|p| p.phase == NetPhase::Lobby)
    }

    fn sitting(&self) -> bool {
        self.menu.as_ref().is_some_and(|m| m.sitting)
    }

    /// From the car to the lobby; the others go on. Without a lobby `false`.
    pub fn sit(&mut self) -> bool {
        let Some(m) = self.menu.as_mut() else { return false };
        m.sitting = true;
        (self.searching, self.loading, self.loaded, self.go) = (false, None, None, None);
        (self.launched, self.open, self.modes, self.podium) = (false, false, None, None);
        if let Some(round_of) = self.offer.as_ref().map(|o| o.round_of) {
            self.ready_sent = true;
            self.link.send(ToServer::NoTrack { round_of });
        }
        true
    }

    /// Back from the lobby into the car.
    fn drive(&mut self) {
        if let Some(m) = self.menu.as_mut().filter(|m| m.sitting) {
            (m.sitting, m.absent, m.note) = (false, false, None);
            (self.searching, self.ready_sent, self.gave_up) = (self.offer.is_some(), false, false);
        }
    }

    fn status(&self) -> Option<Status> {
        let m = self.menu.as_ref()?;
        let offer = self.offer.as_ref();
        let running = !self.in_lobby();
        // In the lobby the game that comes next counts, in the race the one that runs.
        let (session, modes) = match offer.filter(|_| running) {
            Some(o) => (o.mode, named(&o.modes)),
            None => (self.lobby.game.session, offer.map_or(self.lobby.game.modes, |o| self.lobby.game.modes.and(named(&o.modes)))),
        };
        let row = offer.and_then(|o| self.tracks.iter().find(|t| t.sha256 == hex(&o.sha256)));
        Some(Status {
            connected: m.connected,
            online: m.online,
            port: self.host.as_ref().map(|h| h.handle.port),
            listed: self.host.as_ref().map(Host::standing).unwrap_or_default(),
            tracks: self.given.len(),
            server: m.server.clone(),
            track: offer.map(|o| tmf_ui::colorcode::strip(&o.title)).unwrap_or_default(),
            session,
            modes,
            races: (self.table.races() as u8, offer.map_or(0, |o| o.races)),
            running,
            counting: self.phase.is_some_and(|p| p.end_ms.is_some()),
            sitting: m.sitting,
            note: m.note.clone(),
            players: self
                .names
                .keys()
                .map(|id| PlayerLine {
                    name: self.name(*id),
                    online: !self.offline.contains(id),
                    ready: self.ready.contains(id),
                    ping_ms: self.delays.get(id).map_or(0, |d| (d + 5) / 10 * 10),
                    points: self.scores.get(id).map_or(0, |s| s.points),
                })
                .collect(),
            admin: self.role >= Role::Admin,
            ready: self.ready.contains(&self.me),
            lobby: self.lobby.clone(),
            list: self.tracks.clone(),
            fetch: offer.and_then(|o| o.size).filter(|_| self.finder.missing()),
            fetched: self.link.fetched(),
            credit: row.and_then(|r| r.credit.clone()),
            share: self.settings.as_ref().map(|s| s.share_tracks),
            key: m.key,
        })
    }

    fn note(&mut self, text: impl Into<String>) {
        if let Some(m) = self.menu.as_mut() {
            m.note = Some(text.into());
        }
    }

    /// Whether this program can take part at all; `Some`: why not.
    fn hopeless(&self) -> Option<&'static str> {
        let o = self.offer.as_ref()?;
        if o.uid.is_empty() {
            Some(NO_TRACK_YET)
        } else if !RULES.offer(o) {
            Some(NEEDS_MODS)
        } else {
            (!o.unknown_modes().is_empty()).then_some(UNKNOWN_MODE)
        }
    }

    /// The server goes on with a game this program does not play. The list tells only what a server plays now: it can
    /// change with every vote and every track.
    fn outside_the_rules(&self) -> bool {
        !RULES.game(&self.lobby.game) || self.offer.as_ref().is_some_and(|o| !RULES.offer(o))
    }

    /// In the lobby: says early whether the track is here.
    fn look(&mut self, catalog: &Catalog) {
        if self.menu.as_ref().is_none_or(|m| m.looked) || !(self.in_lobby() || self.sitting()) {
            return;
        }
        let Some(offer) = &self.offer else { return };
        let note = match self.hopeless() {
            Some(why) => Some(why),
            None => match self.finder.find(&self.given, catalog, offer) {
                Local::Searching => return,
                Local::Here(_) => None,
                Local::Other => Some(OTHER_FILE),
                Local::Missing => Some(NO_TRACK),
            },
        };
        if let Some(m) = self.menu.as_mut() {
            (m.looked, m.note) = (true, note.map(String::from));
        }
    }

    /// Runs count between the start command and the end of the race.
    fn racing(&self) -> bool {
        self.phase.is_some_and(|p| matches!(p.phase, NetPhase::Countdown | NetPhase::Race))
    }

    /// Whether `start_load` was called for the session; any other track ends it.
    pub fn loads(&mut self, path: Option<&Path>) -> bool {
        self.loading.take().is_some_and(|p| Some(p.as_path()) == path)
    }

    /// Takes in what came from the server; `Some` = the session is over.
    fn events(&mut self, now: Instant, portals: &mut Vec<Change>) -> Option<Reason> {
        while let Some(e) = self.link.poll() {
            match e {
                ClientEvent::Connected(j) => {
                    (self.me, self.state_hz, self.role) = (j.player, j.state_hz, j.role);
                    let again = !j.resumed;
                    if let Some(m) = self.menu.as_mut() {
                        m.keep |= !m.connected && !m.address.is_empty();
                        (m.connected, m.online, m.key) = (true, true, Some(j.server_key));
                        m.server.clone_from(&j.server);
                    }
                    println!("Network: {} {}", if j.resumed { "back on" } else { "connected to" }, j.server);
                    if again {
                        self.cars.clear();
                        self.names.clear();
                        self.keys.clear();
                        self.ready.clear();
                        self.scores.clear();
                        self.offline.clear();
                        self.delays.clear();
                        self.table = Table::default();
                        self.watching = false;
                        (self.sits, self.idle) = (false, false);
                        self.panels = Vec::new().into();
                    }
                    if let Some(r) = self.talk.connected(Switches::of(&j.modes), again) {
                        self.link.request(r);
                    }
                    if self.menu.is_some() {
                        self.link.request(Request::Tracks);
                        self.link.request(Request::Lobby);
                    }
                }
                ClientEvent::Interrupted => {
                    println!("Network: connection lost, trying again");
                    if let Some(m) = self.menu.as_mut() {
                        m.online = false;
                    }
                }
                ClientEvent::Closed(reason) => return Some(reason),
                ClientEvent::Track(t) => self.take_offer(t),
                ClientEvent::TrackFile { round_of, bytes } => {
                    if let Some(o) = self.offer.as_ref().filter(|o| o.round_of == round_of) {
                        self.finder.take_file(o, bytes);
                        if let Some(m) = self.menu.as_mut() {
                            (m.looked, m.note) = (false, None);
                            // Whoever asked for the track wants to drive on it.
                            if std::mem::take(&mut m.absent) {
                                m.sitting = false;
                                (self.searching, self.ready_sent) = (true, false);
                            }
                        }
                    }
                }
                ClientEvent::Player(p) => {
                    if p.online {
                        self.offline.remove(&p.id);
                    } else {
                        self.offline.insert(p.id);
                    }
                    if p.ready {
                        self.ready.insert(p.id);
                    } else {
                        self.ready.remove(&p.id);
                    }
                    if p.id == self.me {
                        self.role = p.role;
                    }
                    self.keys.insert(p.id, p.key);
                    let before = self.names.insert(p.id, p.name);
                    self.table.join(p.id);
                    if p.id != self.me && (before.is_none() || !p.online) {
                        println!("Network: {} {}", self.name(p.id), if p.online { "is here" } else { "lost the connection" });
                    }
                }
                ClientEvent::Left { id } => {
                    println!("Network: {} left", self.name(id));
                    self.cars.remove(&id);
                    self.names.remove(&id);
                    self.keys.remove(&id);
                    self.ready.remove(&id);
                    self.scores.remove(&id);
                    self.offline.remove(&id);
                    self.delays.remove(&id);
                    self.table.leave(id);
                    self.online.gone(id);
                }
                ClientEvent::Phase(p) => {
                    let new = self.phase.is_none_or(|o| (o.phase, o.round) != (p.phase, p.round));
                    self.phase = Some(p);
                    if new {
                        self.new_phase(p);
                    }
                }
                ClientEvent::Go { go_ms, place, .. } => (self.go, self.place) = (Some(go_ms), place),
                ClientEvent::Score(s) => {
                    let finish = s.last_ms.filter(|t| self.scores.get(&s.player).is_none_or(|o| o.last_ms != Some(*t)));
                    if let Some(t) = finish {
                        println!("Network: {} finished in {}", self.name(s.player), tmf_ui::format_time(t));
                        self.done.insert(s.player);
                    }
                    self.scores.insert(s.player, s);
                }
                ClientEvent::Rejected { player, time_ms } => println!("Network: {} of {} does not count", tmf_ui::format_time(time_ms), self.name(player)),
                ClientEvent::Result(r) => {
                    if self.mode() == NetMode::Cup {
                        self.table.enter(&r.rows);
                    }
                    self.result = Some(r);
                }
                ClientEvent::Mode { index, data } => self.mode_news(index, &data, portals),
                ClientEvent::Reply(r) => self.answer(r, now),
                ClientEvent::Panels(p) => self.panels = p.into(),
                ClientEvent::States(states) => {
                    let Some(at) = self.link.session_ms(now) else { continue };
                    for (id, s) in states {
                        // Only of players that were announced, so a server cannot fill the memory with cars.
                        if id != self.me && self.names.contains_key(&id) {
                            let hz = self.state_hz;
                            self.online.other(collision::state(id, &s, self.racing() && !self.done.contains(&id)));
                            self.cars.entry(id).or_insert_with(|| Other { car: RemoteCar::new(hz), spin: 0.0, drawn: None, state: CarState::default() }).car.push(s, at);
                        }
                    }
                }
                ClientEvent::Delays(d) => self.delays.extend(d.into_iter().filter(|(id, _)| self.names.contains_key(id))),
            }
        }
        None
    }

    fn take_offer(&mut self, t: TrackOffer) {
        println!("Network: track {} ({:?}{})", t.title, t.mode, t.modes.iter().map(|m| format!(", {}", tmf_mp::name::plain(&m.name))).collect::<String>());
        let round_of = t.round_of;
        self.offer = Some(t);
        self.finder = Finder::default();
        self.talk.new_track();
        (self.searching, self.ready_sent, self.launched, self.open, self.gave_up) = (true, false, false, false, false);
        (self.go, self.result, self.ended) = (None, None, None);
        self.fresh = true;
        if self.hopeless().is_some() {
            self.searching = false;
            self.link.send(ToServer::NoTrack { round_of });
            self.ready_sent = true;
        }
        if let Some(m) = self.menu.as_mut() {
            (m.looked, m.note) = (false, None);
            if std::mem::take(&mut m.absent) {
                m.sitting = false;
            }
            // Who sits out has said so for the last track only.
            if m.sitting {
                (self.searching, self.ready_sent) = (false, false);
                self.report(false);
            }
            self.link.request(Request::Tracks);
        }
    }

    fn new_phase(&mut self, p: PhaseInfo) {
        self.print_phase(p);
        self.over |= !self.racing();
        match p.phase {
            NetPhase::Lobby => {
                self.podium = None;
                self.table.clear();
                self.result = None;
            }
            NetPhase::Countdown => {
                self.done.clear();
                self.podium = None;
                (self.result, self.ended) = (None, None);
                // The last game ended with its podium.
                if self.mode() == NetMode::Cup && self.offer.as_ref().is_some_and(|o| usize::from(o.races) <= self.table.races()) {
                    self.table.clear();
                }
            }
            NetPhase::Results | NetPhase::MatchOver => {
                self.ended = self.online.clear().or(self.ended.take());
                self.fresh = true;
                if p.phase == NetPhase::MatchOver && self.mode() == NetMode::Cup {
                    self.podium = Some(Podium::new(self.ranking().into_iter().take(3).collect()));
                }
            }
            NetPhase::Loading | NetPhase::Race => {}
        }
    }

    fn mode_news(&mut self, index: u8, data: &[u8], portals: &mut Vec<Change>) {
        let Some(name) = self.offer.as_ref().and_then(|o| o.modes.get(usize::from(index))).map(|t| t.name.clone()) else { return };
        let known = match name.as_str() {
            "portal" => portal::read(data).map(|c| portals.push(c)).is_ok(),
            "collision" => collision::Message::read(data).is_ok_and(|m| self.online.collision(m).is_ok()),
            // All others have their rules in the common game and speak its language.
            _ if modes::registry::find(&name).is_some_and(|m| m.merge.is_some()) => match rules::News::read(data) {
                Ok(rules::News::Flight(f)) => {
                    self.answer_flight(index, &f);
                    true
                }
                Ok(n) => {
                    self.online.news(&name, n);
                    true
                }
                Err(_) => false,
            },
            _ => true,
        };
        if !known {
            eprintln!("Network: a message of '{}' cannot be read", tmf_mp::name::plain(&name));
        }
    }

    /// The server does not know the track and asks where the own projectile ends.
    fn answer_flight(&self, index: u8, f: &Flight) {
        if let (Some(ticks), Some(o)) = (self.modes.as_ref().and_then(|m| m.first_wall(f)), &self.offer) {
            let wall = rules::Wall { id: f.id, ticks: ticks.min(u32::from(u8::MAX)) as u8 };
            self.link.send(ToServer::Mode { round_of: o.round_of, index, data: wall.write() });
        }
    }

    fn answer(&mut self, r: Reply, now: Instant) {
        let (names, anonymous) = (&self.names, self.anonymous);
        if self.talk.take(&r, self.me, now, |id| shown_name(names, anonymous, id)) {
            return;
        }
        match r {
            Reply::Lobby { lobby } => self.lobby = lobby,
            Reply::Sits { on, idle } => {
                (self.sits, self.idle) = (on, on && idle);
                if on && self.plays_in_teams() {
                    // Out of the match at once; the server takes no more of this car.
                    (self.launched, self.open, self.go) = (false, false, None);
                }
            }
            Reply::Tracks { tracks } => self.tracks = tracks,
            Reply::Settings { settings } => {
                if let Some(own) = self.settings.as_mut() {
                    // The answer never has the password in it.
                    *own = Settings { password: own.password.take(), has_password: false, ..settings.clone() };
                }
                self.server_settings = Some(settings);
            }
            Reply::Error { text, .. } if talk::refuses_click(&text) => {}
            Reply::Error { text, .. } => {
                eprintln!("Network: the server refuses: {text}");
                self.refused = Some(text.clone());
                self.note(text);
            }
            _ => {}
        }
    }

    /// Asks for the panels once there are any and the player wants to see them.
    pub fn watch(&mut self, want: bool) {
        self.wants_panels = want;
        if want && self.talk.on.panels && !self.watching {
            self.watching = true;
            self.link.request(Request::Watch);
        }
    }

    pub fn seat(&self) -> u8 {
        self.me
    }

    /// The button `item` of a panel was clicked.
    pub fn press(&self, panel: usize, item: usize) {
        let Some(p) = self.panels.get(panel) else { return };
        if let Some(PanelItem::Button { action, .. }) = p.items.get(item) {
            self.link.request(Request::Press { panel: p.id.clone(), action: *action });
        }
    }

    /// Best first, as the session type counts.
    fn ranking(&self) -> Vec<u8> {
        let mut all: Vec<u8> = self.names.keys().copied().collect();
        let score = |id: &u8| self.scores.get(id).copied().unwrap_or_default();
        let last = |id: &u8| score(id).last_ms.filter(|_| self.done.contains(id)).unwrap_or(u32::MAX);
        match self.mode() {
            NetMode::TimeAttack => all.sort_by_key(|id| score(id).best_ms.unwrap_or(u32::MAX)),
            NetMode::Coop => all.sort_by_key(last),
            NetMode::Rounds => all.sort_by_key(|id| (std::cmp::Reverse(score(id).points), last(id))),
            NetMode::Cup => {
                // The table breaks ties, the server's points count: whoever joined late does not know all races.
                let order = self.table.standings();
                all.sort_by_key(|id| (std::cmp::Reverse(score(id).points), order.iter().position(|o| o == id)));
            }
        }
        all
    }

    fn print_phase(&self, p: PhaseInfo) {
        match p.phase {
            NetPhase::Lobby | NetPhase::Race => {}
            NetPhase::Loading => println!("Network: waiting until everybody has loaded the track"),
            NetPhase::Countdown => println!("Network: start {}", p.round),
            NetPhase::Results | NetPhase::MatchOver => {
                println!("Network: {}", if p.phase == NetPhase::MatchOver { "final result" } else { "result of the round" });
                for (i, id) in self.ranking().into_iter().enumerate() {
                    let s = self.scores.get(&id).copied().unwrap_or_default();
                    let time = if self.mode() == NetMode::TimeAttack { s.best_ms } else { s.last_ms };
                    let time = time.map_or_else(|| "--".into(), tmf_ui::format_time);
                    println!("  {}. {}  {time}  {} points (+{})", i + 1, self.name(id), s.points, s.last_points);
                }
            }
        }
    }

    /// Finds the offered track on this computer.
    fn search(&mut self, catalog: &Catalog) -> Option<Search> {
        let offer = self.offer.as_ref().filter(|_| self.searching && !self.in_lobby())?;
        if self.loaded == Some((offer.sha256, offer.laps)) && self.same_modes(offer) {
            self.searching = false;
            return Some(Search::Same);
        }
        let found = self.finder.find(&self.given, catalog, offer);
        if found == Local::Searching {
            return None;
        }
        self.searching = false;
        let why = match found {
            Local::Here(p) if RULES.has_own_blocks(&p) => TRACK_NEEDS_MODS,
            Local::Here(p) => {
                // A 3D track is driven through the track that carries it.
                let p = if offer.model { track3d::choose(track3d::Choice::File(p)) } else { Some(p) };
                match p {
                    Some(p) => {
                        (self.loaded, self.laps, self.announced) = (Some((offer.sha256, offer.laps)), offer.laps, None);
                        self.loading = Some(p.clone());
                        return Some(Search::Load(p));
                    }
                    None => "The game data for 3D tracks is missing.",
                }
            }
            Local::Other => OTHER_FILE,
            _ => NO_TRACK,
        };
        let text = format!("{why} {} (UID {})", offer.title, offer.uid);
        self.loaded = None;
        if let Some(m) = self.menu.as_mut() {
            (m.looked, m.absent, m.note) = (true, true, Some(why.into()));
        }
        Some(Search::Missing(text))
    }

    /// The race that is loaded has the modes of this offer; they are built in when the track is loaded.
    fn same_modes(&self, offer: &TrackOffer) -> bool {
        experiment::options() == offer.options && NetModes::NAMES.iter().all(|n| experiment::on(n) == offer.modes.iter().any(|t| t.name == *n))
    }

    fn report(&mut self, ready: bool) {
        let Some(offer) = self.offer.as_ref().filter(|_| may_report(ready, self.searching, self.ready_sent)) else { return };
        let round_of = offer.round_of;
        let message = match self.loaded.filter(|_| ready) {
            // What really runs here, not what was offered.
            Some((sha256, laps)) => ToServer::Ready { round_of, digest: digest(&sha256, laps, &experiment::options(), NetModes::NAMES.into_iter().filter(|n| experiment::on(n))) },
            None => ToServer::NoTrack { round_of },
        };
        self.ready_sent = true;
        self.link.send(message);
    }

    /// The simulation of the race that begins, with everything the server and the other cars do to it.
    pub fn wrap(&mut self, sim: Box<dyn Simulation>, scene: &RenderScene, triggers: &[RaceTrigger], track: Option<&Path>) -> (Box<dyn Simulation>, Option<Modes>) {
        (self.modes, self.podium) = (None, None);
        self.online = Online::new();
        let Some(tap) = net_sim::tap().filter(|_| sim.mode() == Mode::Live) else { return (sim, None) };
        self.body = cars::on()
            .then(|| tmf_collide::outline(&*sim).inspect_err(|e| eprintln!("Collisions: {e}")).ok())
            .flatten()
            .map(|o| collision::Message::Outline(o).write());
        let spots: Vec<_> = course::current().objects.grid().collect();
        self.places = if self.mode() == NetMode::Cup || self.mode() == NetMode::Coop { start_grid::online(&*sim, scene, &spots) } else { Vec::new() };
        // Nobody waits beside the pitch.
        self.pitch = football::start::pitch();
        self.spot = Arc::new(Mutex::new(self.pitch.map(|p| football::start::place(&p, (0, 0, 1), &[]))));
        let sim: Box<dyn Simulation> = if self.places.is_empty() && self.pitch.is_none() {
            sim
        } else {
            match Placed::later(sim, self.spot.clone()) {
                Ok(p) => Box::new(p),
                Err((sim, e)) => {
                    eprintln!("Start grid: {e}");
                    sim
                }
            }
        };
        let gates = modes::gates(2);
        let sim = cars::gates_only(sim, &gates);
        let sim: Box<dyn Simulation> = if self.body.is_some() { Box::new(BumperSim::new(sim, self.online.clone(), tap, self.me)) } else { sim };
        modes::attach_online(sim, self.online.clone(), usize::from(self.me), &gates, track, triggers, self.anonymous)
    }

    /// Player of this computer on the server.
    pub fn me(&self) -> u8 {
        self.me
    }

    /// See [`Modes::set_ticks`].
    pub fn set_ticks(&mut self, before: u64, now: u64, alpha: f32) {
        if let Some(m) = self.modes.as_mut() {
            m.set_ticks(0, before, now, alpha);
        }
    }

    pub fn set_modes(&mut self, modes: Option<Modes>) {
        self.modes = modes;
    }

    /// After every load of the track.
    pub fn load_shapes(&mut self, scene: &mut SceneRenderer) {
        self.cube = Some(crate::podium::block_mesh(scene, &crate::mesh_gen::cube()));
        if let Some(m) = self.modes.as_mut() {
            m.load_shapes(scene);
        }
    }

    /// A key, a button or a finger, anywhere in the program.
    pub fn touched(&mut self) {
        if std::mem::take(&mut self.idle) {
            self.link.request(Request::Sit { on: false });
        }
    }

    pub fn is_idle(&self) -> bool {
        self.idle
    }

    pub fn item_key(&self, code: winit::keyboard::KeyCode, map: &KeyMap) {
        if let Some(m) = &self.modes {
            m.solo_key(code, map);
        }
    }

    pub fn item_pad(&self, keys: &KeyState, pad: &mut Pad, blocked: bool) {
        if let Some(m) = &self.modes {
            m.solo_pad(keys, pad, blocked);
        }
    }

    pub fn spinning(&self) -> bool {
        self.modes.as_ref().is_some_and(|m| m.spinning(usize::from(self.me)))
    }

    /// Start signal, once it is less than the countdown away.
    fn due_start(&mut self, now: Instant, countdown: Duration) -> Option<Instant> {
        let at = self.link.instant_of(self.go?)?;
        if at.saturating_duration_since(now) > countdown {
            return None;
        }
        self.go = None;
        (self.launched, self.open, self.gave_up) = (true, false, false);
        *lock(&self.spot) = match self.pitch {
            Some(p) => Some(self.kickoff(&p)),
            None => self.place.filter(|_| !self.places.is_empty()).map(|(k, _)| self.places[usize::from(k) % self.places.len()]),
        };
        if let (Some(index), Some(data), Some(o)) = (self.mode_index("collision"), &self.body, &self.offer) {
            self.link.send(ToServer::Mode { round_of: o.round_of, index, data: data.clone() });
        }
        for (mode, data) in self.modes.iter().flat_map(Modes::tell) {
            if let (Some(index), Some(o)) = (self.mode_index(mode), &self.offer) {
                self.link.send(ToServer::Mode { round_of: o.round_of, index, data });
            }
        }
        Some(at)
    }

    /// The own place in the line-up; whoever comes into a match that is on already stands beside a car that is there. The
    /// server looks at it again.
    fn kickoff(&self, p: &Pitch) -> CarMotion {
        let me = usize::from(self.me);
        let own = self.place.filter(|_| self.plays_in_teams()).map_or((me % 2, me / 2, 5), Pitch::told);
        let on = self.phase.is_some_and(|p| p.phase == NetPhase::Race);
        let others: Vec<[f32; 3]> = self.cars.values().filter(|_| on).map(|o| o.state.position).collect();
        football::start::place(p, own, &others)
    }

    /// Portals placed on this computer.
    fn send_portals(&self, placed: Vec<Change>) {
        if let (Some(index), Some(o)) = (self.mode_index("portal"), &self.offer) {
            for c in placed {
                self.link.send(ToServer::Mode { round_of: o.round_of, index, data: c.to_bytes().to_vec() });
            }
        }
    }

    /// Passes on what the own simulation did since the last frame.
    fn own_run(&mut self, now: Instant) {
        let Some(tap) = net_sim::tap() else { return };
        let mut t = lock(&tap);
        if let Some((time, inputs)) = t.finish.take()
            && std::mem::take(&mut self.open)
        {
            let end = self.phase.and_then(|p| p.end_ms).unwrap_or(u64::MAX);
            if self.racing() && self.start_ms + u64::from(time) <= end {
                self.link.finished(self.run, time, inputs);
            }
        }
        if let Some(started) = t.started.filter(|_| self.launched && self.announced != Some(t.attempt))
            && let Some(start) = self.link.session_ms(started)
        {
            self.announced = Some(t.attempt);
            if self.racing() {
                (self.run, self.start_ms, self.open) = (next_run(self.run, t.attempt), start.round() as u64, !t.finished);
                self.link.send(ToServer::RunStart { run: self.run, start_ms: self.start_ms });
            }
        }
        self.online.set_racing(self.open);
        if now < self.next_state || self.gave_up || !self.launched {
            return;
        }
        self.next_state = now + Duration::from_secs(1) / u32::from(self.state_hz.max(1));
        // A held simulation gives no new states, but the car is still there.
        let at = t.at.filter(|a| now.saturating_duration_since(*a) < Duration::from_millis(100)).unwrap_or(now);
        let Some(session) = self.link.session_ms(at) else { return };
        let sim_ms = t.tick * u64::from(TICK_MS);
        let at_ms = self.stamper.stamp(session.round() as u64, sim_ms);
        // All cars are compared by this count, so the simulation has to use the same.
        self.online.set_base(t.attempt, (at_ms / u64::from(TICK_MS)).saturating_sub(t.tick));
        self.link.state(t.stamped(at_ms, self.online.presses()));
        drop(t);
        if let Some(index) = self.mode_index("football") {
            let burned = self.online.burned();
            // Again now and then: it may have been lost.
            if burned != self.burned.0 || now >= self.burned.1 + Duration::from_millis(400) {
                self.burned = (burned, now);
                self.link.send_loose(index, rules::burned(burned));
            }
        }
        if let Some(index) = self.mode_index("collision").filter(|_| self.body.is_some()) {
            let touches = self.online.touches();
            if !touches.is_empty() {
                self.link.send_loose(index, collision::Message::Touches(touches).write());
            }
        }
    }

    /// The other players' cars and their names, and what the modes put on the track. `alpha`: how far the frame is
    /// between the last two ticks of the own car, `me`.
    pub fn draw(&mut self, now: Instant, me: &CarState, started: bool, alpha: f32, car: Option<&CarHandle>, sphere: DynamicMeshId, portals: &Shared, close: &mut TooClose, out: &mut Vec<DynamicObject>, cuts: &mut Cuts, tags: &mut Vec<name_tag::Source>) {
        if let Some(p) = &self.podium {
            for (place, id) in p.cars() {
                let (at, state) = p.car(place);
                if let Some(car) = car {
                    car.objects(&state, None, if id == self.me { [1.0; 4] } else { OPPONENT_TINT }, out);
                }
                tags.push(name_tag::Source { pos: at + Vec3::Y * 1.6, name: self.name(id), msgid: false, avatar: name_tag::Avatar::None });
            }
            if let Some(cube) = self.cube {
                p.draw(cube, out);
            }
            return;
        }
        let Some(session) = self.link.session_ms(now) else { return };
        let own_pos = Vec3::from_array(me.position);
        let ids: Vec<u8> = self.cars.keys().copied().collect();
        for id in ids {
            let name = self.name(id);
            let Some(o) = self.cars.get_mut(&id) else { continue };
            let dt = o.drawn.replace(now).map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
            let Some(p) = o.car.sample(session) else { continue };
            let (pos, rot) = (Vec3::from_array(p.position), Quat::from_array(p.rotation));
            let speed = Vec3::from_array(p.velocity).dot(rot * Vec3::Z);
            o.spin = (o.spin + speed * dt / WHEEL_RADIUS_M).rem_euclid(TAU);
            o.state = CarState { position: p.position, rotation: p.rotation, linear_velocity: p.velocity, signed_speed: speed, wheel_contact: p.wheel_contact, ..Default::default() };
            let far = pos.distance(own_pos);
            if !started && far < START_SPOT_M || close.hides(far) {
                continue;
            }
            let first = out.len();
            match car {
                Some(car) => {
                    // Order FL, FR, RR, RL.
                    let wheels = [p.steer, p.steer, 0.0, 0.0].map(|steer| WheelState { spin: o.spin, steer, suspension: 0.0 });
                    car.objects(&o.state, Some(wheels), OPPONENT_TINT, out);
                }
                None => out.push(DynamicObject { mesh: sphere, transform: Mat4::from_scale_rotation_translation(Vec3::new(0.9, 0.5, 2.0), rot, pos), tint: [0.1, 0.8, 1.0, 1.0] }),
            }
            draw_halves(portals, &o.state, first, out, cuts);
            tags.push(name_tag::Source { pos: pos + Vec3::Y, name, msgid: false, avatar: name_tag::Avatar::None });
        }
        if let Some(m) = self.modes.as_mut() {
            let nobody = CarState::default();
            let cars: Vec<&CarState> = (0..tmf_mp::MAX_PLAYERS as u8).map(|id| if id == self.me { me } else { self.cars.get(&id).map_or(&nobody, |o| &o.state) }).collect();
            m.frame(now, alpha, &cars, std::slice::from_mut(out));
        }
    }

    /// Who waits or only watches sees the match from the side of the pitch, along with the ball.
    fn stand(&mut self, now: Instant) -> Option<(Vec3, Vec3)> {
        let seen = if self.spectates() { self.modes.as_ref().and_then(Modes::match_seen) } else { None };
        let Some((pitch, ball)) = seen else {
            self.stand = None;
            return None;
        };
        let s = self.stand.get_or_insert(Stand { ball, last: now });
        let dt = now.saturating_duration_since(std::mem::replace(&mut s.last, now)).as_secs_f32();
        s.ball = s.ball.lerp(ball, 1.0 - (-3.0 * dt).exp());
        Some(s.camera(&pitch))
    }

    /// Whether the own car is no part of what is seen.
    pub fn hides_own_car(&self) -> bool {
        self.stand.is_some()
    }

    /// Between two races of a cup and at its end.
    fn table_up(&self) -> bool {
        self.mode() == NetMode::Cup && self.table.races() > 0 && self.phase.is_some_and(|p| matches!(p.phase, NetPhase::Results | NetPhase::MatchOver))
    }

    /// The table of the cup while it is up. `total`: word over the sums.
    pub fn sheet(&self, total: String) -> Option<Sheet> {
        let area = if self.podium.is_some() { Area::Below } else { Area::Middle };
        self.table_up().then(|| Sheet::new(&self.table, &self.ranking(), |p| p == self.me, |p| self.name(p), total, area))?
    }

    /// The table of a match that is over, of those who are there.
    pub fn match_sheet(&self, tr: impl Fn(&str) -> String) -> Option<Sheet> {
        let me = usize::from(self.me);
        let there = |k: usize| u8::try_from(k).ok().filter(|p| *p == self.me || self.cars.contains_key(p));
        let (modes, own, name) = (self.modes.as_ref()?, |k| k == me, |k| there(k).map(|p| self.name(p)));
        match &self.ended {
            Some(v) => modes.sheet_of(v, Area::Middle, tr, own, name),
            None => modes.sheet(Area::Middle, tr, own, name),
        }
    }

    /// Cards beside the road: the others and how they stand, and what the modes have to say.
    /// Own rank and the ranking beside the clock: the leader's time, for the others how far they are behind, as in the
    /// manual's picture. Points where they count.
    fn places(&self) -> NetHud {
        let mode = self.mode();
        let over = self.phase.is_some_and(|p| matches!(p.phase, NetPhase::Results | NetPhase::MatchOver));
        let score = |id: &u8| self.scores.get(id).copied().unwrap_or_default();
        let time = |id: &u8| if mode == NetMode::TimeAttack { score(id).best_ms } else { score(id).last_ms.filter(|_| self.done.contains(id)) };
        let ranking = self.ranking();
        let rank = ranking.iter().position(|id| *id == self.me).map(|i| i + 1);
        let points = matches!(mode, NetMode::Rounds | NetMode::Cup);
        // The table of the cup says it all.
        let listed: Vec<(usize, u8)> = ranking.iter().enumerate().map(|(i, id)| (i + 1, *id)).filter(|(_, id)| !self.table_up() && (points || time(id).is_some())).collect();
        let lead = listed.first().and_then(|(_, id)| time(id));
        let mut rows = listed.clone();
        rows.truncate(RANK_ROWS);
        // The own row is always there.
        if let (Some(own), Some(last)) = (listed.iter().skip(RANK_ROWS).find(|(_, id)| *id == self.me), rows.last_mut()) {
            *last = *own;
        }
        let rows = rows.into_iter().map(|(rank, id)| {
            let s = score(&id);
            let score = match time(&id) {
                _ if points && self.podium.is_some() => s.points.to_string(),
                _ if points && over => format!("+{}  {}", s.last_points, s.points),
                None => s.points.to_string(),
                Some(t) => match lead.filter(|l| rank > 1 && !points && t >= *l) {
                    Some(l) => race_delta(i64::from(t) - i64::from(l)),
                    None => race_clock(t),
                },
            };
            RankRow { rank, name: self.name(id), score }
        });
        NetHud { rank: rank.map(|r| (Some(r).filter(|_| points || time(&self.me).is_some()), ranking.len())), rows: rows.collect(), ..Default::default() }
    }

    /// `chat`: the player wants to see it.
    pub fn hud(&self, v: &mut RaceHudValues, now: Instant, chat: bool, tr: impl Fn(&str) -> String, key: impl Fn(Job) -> String) {
        v.positions.clear();
        // Of this session, on this track.
        let own = self.scores.get(&self.me).copied().unwrap_or_default();
        // The original's server interface has both lines from the start.
        let line = |ms: Option<u32>| Some(ms.map_or_else(|| "-".to_string(), race_clock));
        (v.best, v.previous) = (line(own.best_ms), line(own.last_ms));
        let mut places = self.places();
        if self.plays_in_teams() {
            // A match knows goals, no times and no places.
            (v.best, v.previous, places.rank) = (None, None, None);
        }
        if self.has_no_part() {
            // The own car stands still somewhere: neither its clock nor its speed says anything.
            v.time.clear();
            v.speed.clear();
            v.distance = None;
        }
        v.net = Some(NetHud { chat: self.talk.hud(chat, &tr), vote: self.talk.vote_line(self.link.session_ms(now), now, &tr), ..places });
        let over = self.phase.is_some_and(|p| matches!(p.phase, NetPhase::Results | NetPhase::MatchOver));
        let mode = self.mode();
        let mut card = |name: String, score: String, active: bool| v.positions.push(PositionCard { name, score, active, medal: None, icon: None });
        if let Some(o) = self.offer.as_ref().filter(|o| mode == NetMode::Cup && o.races > 0) {
            let race = self.table.races() + usize::from(!over);
            card(tr(if self.podium.is_some() { "|Net|Final standings" } else { "|Net|Race" }), format!("{}/{}", race.min(usize::from(o.races)), o.races), false);
        }
        if let Some(t) = self.result.as_ref().filter(|_| over).and_then(|r| r.team_ms) {
            card(tr("|Net|Team"), tmf_ui::format_time(t), true);
        }
        if self.phase.is_some_and(|p| matches!(p.phase, NetPhase::Loading)) {
            card(tr("|Net|Waiting for the others"), String::new(), false);
        } else if self.idle {
            card(tr("|Net|You are only watching: press any key"), String::new(), false);
        } else if self.has_no_part() {
            let what = match self.plays_in_teams() {
                false => "|Net|You drive in the next race",
                true if self.sits => "|Net|You are only watching: /afk",
                true => "|Net|You play in the next match",
            };
            card(tr(what), String::new(), false);
        }
        if let Some(m) = &self.modes {
            m.hud(usize::from(self.me), v, now, tr, key);
        }
    }
}

struct Stand {
    /// Follows the ball calmly.
    ball: Vec3,
    last: Instant,
}

impl Stand {
    /// From within the walls: nothing stands between the camera and the match.
    fn camera(&self, p: &tmf_modes::football::Pitch) -> (Vec3, Vec3) {
        let at = p.spot.local(self.ball.to_array());
        let from = [p.width * 0.5 - 1.5, 15.0, at[2].clamp(-0.36 * p.length, 0.36 * p.length)];
        (Vec3::from_array(p.world(from)), Vec3::from_array(p.world([at[0] * 0.75, at[1] * 0.5, at[2]])))
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn named(tags: &[Tag]) -> NetModes {
    let all = NetModes::named(tags.iter().map(|t| t.name.as_str()).filter(|n| NetModes::NAMES.contains(n))).unwrap_or_default();
    // What football brings along has no name of its own in the game's.
    NetModes { collision: all.collision && !all.football, ..all }
}

/// Name of a game as a msgid: that of its preset, else the session type.
pub fn game_title(session: NetMode, modes: NetModes) -> String {
    let preset = presets().into_iter().find(|p| p.game.session == session && p.game.modes == modes);
    preset.map(|p| p.name).unwrap_or_else(|| session_title(session).into())
}

pub fn session_title(m: NetMode) -> &'static str {
    match m {
        NetMode::TimeAttack => "Time Attack",
        NetMode::Rounds => "Rounds",
        NetMode::Cup => "Cup",
        NetMode::Coop => "Co-op",
    }
}

/// While the new track is looked for, the race on the last one goes on: its "ready" would be for the wrong track, and the
/// server hears only one answer.
fn may_report(ready: bool, searching: bool, sent: bool) -> bool {
    !sent && !(ready && searching)
}

/// The number of a run on the server: never the last one, with the low byte its car states have.
fn next_run(last: u16, attempt: u32) -> u16 {
    let step = (attempt as u8).wrapping_sub(last as u8);
    last.wrapping_add(if step == 0 { 256 } else { u16::from(step) })
}

// -------------------------------------------------------------------- in the client

impl App {
    /// Once per frame, after the HUD took over the simulation's state.
    pub(crate) fn net_frame(&mut self, now: Instant) {
        let Some(net) = self.net.as_mut() else { return };
        let mut portals = Vec::new();
        if let Some(reason) = net.events(now, &mut portals) {
            self.net_end(reason);
            return;
        }
        if net.outside_the_rules() {
            self.net_refuse(NEEDS_MODS);
            return;
        }
        if std::mem::take(&mut net.fresh) {
            self.sicht.clear_placed();
        }
        if std::mem::take(&mut net.over)
            && let Phase::Race(race) = &self.phase
        {
            race.tries.iter().for_each(|t| t.close());
        }
        portals.into_iter().for_each(|c| self.sicht.received(c));
        net.look(&self.catalog);
        if let Some((a, key)) = net.menu.as_mut().and_then(|l| std::mem::take(&mut l.keep).then(|| (l.address.clone(), l.key))) {
            self.ui.settings.network.joined(&a);
            self.save_settings();
            if let (Some(mut k), Ok(to), Some(key)) = (known(self.args.automated()), Invite::parse(&a), key)
                && let Err(e) = k.learn(&to, key)
            {
                eprintln!("Network: {e}");
            }
        }
        let Some(net) = self.net.as_mut() else { return };
        if matches!(self.phase, Phase::Menu)
            && let (Some(st), Some(m)) = (net.status(), self.menu.as_mut())
        {
            m.net_status(st, &self.catalog);
        }
        if let Some(m) = self.menu.as_mut().filter(|m| m.net_menu_open()) {
            m.net_race_news(net.race_menu());
        }
        match net.search(&self.catalog) {
            Some(Search::Load(path)) => {
                self.hotseat = None;
                if let Some(m) = self.menu.as_mut() {
                    m.close_race_menu();
                }
                let req = TrackRequest { path: Some(path), mode: Some(Mode::Live), packs: self.packs.clone(), mock: self.args.mock, autopilot: false, record: false, match_run: false };
                let from_menu = net.menu.is_some();
                if let Some(m) = self.menu.as_mut() {
                    m.raced |= from_menu;
                }
                self.start_load(req, None, from_menu);
                return;
            }
            // The session goes on: the next track may be there.
            Some(Search::Missing(text)) => {
                if net.menu.is_some() {
                    eprintln!("Network: {text}");
                    self.net_to_lobby();
                } else {
                    net.report(false);
                    self.net_page(text);
                }
                return;
            }
            Some(Search::Same) | None => {}
        }
        if net.loaded.is_none() {
            return;
        }
        let race = match &mut self.phase {
            Phase::Race(race) => race,
            Phase::Loading { .. } => return,
            // The track could not be loaded; the page with the reason is up.
            Phase::Menu | Phase::Editor(_) | Phase::Workshop(_) => {
                if !net.sit() {
                    net.report(false);
                    net.loaded = None;
                }
                return;
            }
        };
        if race.settle.is_some() || race.frames < 3 {
            return;
        }
        net.report(true);
        if let Some(p) = net.podium.as_mut() {
            p.stand(Vec3::from_array(self.interp.car.position), now);
            let (from, to) = p.camera(now);
            self.camera.look_at(from, to);
            race.podium = true;
        } else if let Some((from, to)) = net.stand(now) {
            self.camera.look_at(from, to);
            race.podium = true;
        } else if std::mem::take(&mut race.podium) {
            self.camera.set_mode(self.preferred_cam);
            self.camera.snap_chase();
        }
        if let Some(at) = net.due_start(now, self.args.countdown_duration()) {
            race.begin_sent = true;
            race.finished_at = None;
            self.restart_with(Cmd::StartAt(at));
            return;
        }
        net.own_run(now);
        // Behind the word of the start signal: before it the server takes none.
        net.send_portals(self.sicht.take_placed());
        // Back in the lobby after the last race: everybody chooses what comes next.
        if net.in_lobby() && net.menu.is_some() && net.launched {
            (net.launched, net.loaded, net.searching, net.ready_sent) = (false, None, true, false);
            self.net_leave_race();
            return;
        }
        let again = net.mode() == NetMode::TimeAttack && net.launched && net.racing();
        if again && race.finished_at.is_some_and(|t| now >= t + race_hud::RESULT_DELAY) && self.camera.finish_clip_done() {
            race.finished_at = None;
            self.restart_run();
        }
    }

    /// A restart by the player: free in time attack once started; in rounds it gives the round up. In a cup and on a
    /// co-op track there is only the respawn: one wrong key must not end the race.
    pub(crate) fn net_allows_restart(&mut self) -> bool {
        let Some(net) = self.net.as_mut() else { return true };
        match net.mode() {
            NetMode::TimeAttack => return net.launched,
            NetMode::Cup | NetMode::Coop => return false,
            NetMode::Rounds => {}
        }
        if net.open
            && let (Some(p), Phase::Race(race)) = (net.phase, &mut self.phase)
            && race.sim.shared.start_phase(Instant::now()) == StartPhase::Running
        {
            (net.open, net.gave_up) = (false, true);
            net.link.send(ToServer::GiveUp { round: p.round });
            // The car stands still until the next round and the others no longer see it.
            race.sim.send(Cmd::Pause(true));
            race.paused = true;
            println!("Network: round given up");
        }
        false
    }

    fn net_end(&mut self, reason: Reason) {
        let Some(room) = self.net.take().and_then(|mut n| n.menu.take()) else {
            self.net_page(format!("Network: {}", reason.text()));
            return;
        };
        println!("Network: {}", reason.text());
        self.net_leave_race();
        let Some(m) = self.menu.as_mut() else { return };
        match reason {
            Reason::Password => m.net_password(room.address, room.password, &self.catalog),
            Reason::ServerKey => m.net_stranger(room.address, &self.catalog),
            r => m.net_closed(Some(end_text(r)), &self.catalog),
        }
    }

    /// Leaves a server by itself and says why.
    fn net_refuse(&mut self, why: &'static str) {
        if self.net.take().and_then(|mut n| n.menu.take()).is_none() {
            self.net_page(format!("Network: {why}"));
            return;
        }
        println!("Network: {why}");
        self.net_leave_race();
        if let Some(m) = self.menu.as_mut() {
            m.net_closed(Some(why), &self.catalog);
        }
    }

    /// From the race, or a track being loaded, to the menus.
    fn net_leave_race(&mut self) {
        if matches!(self.phase, Phase::Menu) {
            return;
        }
        self.leave_race();
        self.ui.loading = None;
        self.ui.screen = Screen::MainMenu;
        if let Some(m) = self.menu.as_mut() {
            m.close_race_menu();
            m.raced = false;
        }
    }

    /// The player leaves the race: a session of the menu goes on in its lobby, any other ends.
    pub(crate) fn net_to_lobby(&mut self) {
        if self.net.as_mut().is_some_and(NetPlay::sit) {
            self.net_leave_race();
        } else {
            self.net = None;
        }
    }

    /// What the network pages of the menu ask for.
    pub(crate) fn net_request(&mut self, r: NetRequest) {
        let (nickname, anonymous) = (self.ui.settings.profile.nickname.clone(), self.args.automated());
        if matches!(r, NetRequest::Host(_) | NetRequest::Join { .. }) {
            // Before the new one: its end switches the tap of the simulation off.
            self.net = None;
        }
        match r {
            NetRequest::Host(setup) => match open_game(&setup, &nickname, self.packs.as_deref(), anonymous, public_list(self.ui.settings.network.server_list.as_deref())) {
                Ok(n) => self.net = Some(n),
                Err((text, arg)) => {
                    if let Some(m) = self.menu.as_mut() {
                        let text = m.translate(text).replace("%1", &arg);
                        m.show_note(&text, &self.catalog);
                    }
                }
            },
            NetRequest::Join { address, password, trust } => match join_game(&address, &password, trust, &nickname, anonymous) {
                Ok(n) => self.net = Some(n),
                Err(NoJoin::Stranger) => {
                    if let Some(m) = self.menu.as_mut() {
                        m.net_stranger(address, &self.catalog);
                    }
                }
                Err(NoJoin::Error(e)) => {
                    eprintln!("Network: {e}");
                    if let Some(m) = self.menu.as_mut() {
                        m.net_closed(Some("This is not a valid address."), &self.catalog);
                    }
                }
            },
            NetRequest::SwitchPanels => self.toggle_server_panels(),
            NetRequest::Leave if matches!(self.phase, Phase::Menu) => self.net = None,
            NetRequest::Leave => {
                if self.net.take().is_some_and(|n| n.menu.is_some()) {
                    self.net_leave_race();
                    if let Some(m) = self.menu.as_mut() {
                        m.net_closed(None, &self.catalog);
                    }
                } else {
                    self.leave_track();
                }
            }
            NetRequest::Forget => {
                self.ui.settings.network.last_addresses.clear();
                self.save_settings();
                if let Some(Err(e)) = known(anonymous).map(|mut k| k.clear()) {
                    eprintln!("Network: {e}");
                }
            }
            r => {
                if let Some(net) = self.net.as_mut() {
                    net.wish(r);
                }
            }
        }
    }

    /// The page for tracks that could not be loaded, with this text.
    fn net_page(&mut self, why: String) {
        eprintln!("{why}");
        if self.args.automated() {
            (self.failed, self.exit) = (true, true);
        }
        if let Some(m) = self.menu.as_mut() {
            m.close_race_menu();
        }
        self.leave_race();
        self.ui.loading = Some(LoadingInfo { error: Some(why), ..Default::default() });
        self.ui.screen = Screen::Loading;
    }
}

impl NetPlay {
    /// What the player wants in a running session.
    fn wish(&mut self, r: NetRequest) {
        self.refused = None;
        let plain = match &r {
            NetRequest::Choose(g) => RULES.game(g),
            NetRequest::Vote(i) => self.lobby.proposals.get(usize::from(*i)).is_none_or(|p| RULES.game(&p.game)),
            NetRequest::Ballot(_) => self.talk.may_vote(),
            _ => true,
        };
        if !plain {
            return self.note(NEEDS_MODS);
        }
        let player = |key: Id| self.keys.iter().find(|(_, k)| **k == key).map(|(id, _)| *id);
        match r {
            NetRequest::Start => {
                self.link.request(Request::Start);
                self.drive();
            }
            NetRequest::Next => {
                self.link.request(Request::Next);
                self.drive();
            }
            NetRequest::Restart => self.link.request(Request::Restart),
            NetRequest::Drive => self.drive(),
            NetRequest::Ready(ready) => self.link.send(ToServer::Mark { ready }),
            NetRequest::Choose(game) => {
                let choose = self.lobby.choice != Choice::Vote && self.role >= Role::Admin;
                self.link.request(if choose { Request::Choose { game } } else { Request::Propose { game } });
            }
            NetRequest::Vote(proposal) => self.link.request(Request::Vote { proposal }),
            NetRequest::Fetch => {
                if let Some(round_of) = self.offer.as_ref().map(|o| o.round_of) {
                    self.link.send(ToServer::Fetch { round_of });
                }
            }
            NetRequest::Share(on) => {
                if let Some(s) = self.settings.as_mut() {
                    s.share_tracks = on;
                    self.link.request(Request::ChangeSettings { settings: s.clone() });
                }
            }
            NetRequest::End => self.link.request(Request::End),
            NetRequest::Kick(key) => {
                if let Some(player) = player(key) {
                    self.link.request(Request::Kick { player });
                }
            }
            NetRequest::Ban(key) => self.link.request(Request::Ban { id: key.text() }),
            NetRequest::AskSettings => self.link.request(Request::Settings),
            NetRequest::Settings(settings) => {
                self.link.request(Request::ChangeSettings { settings: *settings });
                self.link.request(Request::Settings);
            }
            NetRequest::CancelBallot => self.link.request(Request::CancelBallot),
            NetRequest::Chat(text) => self.link.request(Request::Chat { text }),
            NetRequest::Sit(on) => self.link.request(Request::Sit { on }),
            NetRequest::CallNext => self.link.request(Request::Call { what: Motion::Next }),
            NetRequest::Ballot(yes) => {
                self.talk.voted(yes);
                self.link.request(Request::Ballot { yes });
            }
            NetRequest::Host(_) | NetRequest::Join { .. } | NetRequest::Leave | NetRequest::Forget | NetRequest::SwitchPanels => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<NetArgs, String> {
        let mut a = NetArgs::default();
        let mut it = list.iter().map(|s| s.to_string());
        while let Some(o) = it.next() {
            a.option(&o, || it.next().ok_or_else(|| "value".to_string()))?;
        }
        Ok(a)
    }

    #[test]
    fn a_run_has_a_new_number_that_ends_as_its_states_do() {
        for (last, attempt, next) in [(0, 1, 1), (1, 2, 2), (2, 5, 5), (5, 1, 257), (257, 1, 513), (255, 256, 256), (u16::MAX, 255, 255)] {
            assert_eq!(next_run(last, attempt), next);
        }
    }

    #[test]
    fn options() {
        let a = args(&["--host", "--net-mode", "cup", "--net-modes", "items,collision", "--net-port", "5000", "--net-password-stdin"]).unwrap();
        assert!(a.host && a.mode == NetMode::Cup && a.port == Some(5000) && a.password && a.modes.items && a.modes.collision && !a.modes.portal);
        assert!(args(&["--join", "[::1"]).is_err() && args(&["--net-mode", "laps"]).is_err() && args(&["--net-port", "0"]).is_err() && args(&["--net-modes", "chess"]).is_err());
        assert!(args(&["--net-password", "x"]).is_err(), "other programs could read it");
        assert!(NetArgs::default().check(None, true).is_ok(), "nothing changes without --host or --join");
        assert!(args(&["--join", "192.168.0.5"]).unwrap().check(None, false).is_ok(), "no switch needed");
        let to = Invite { host: "example.org".into(), port: 5000, server: Some(Identity::new().id()) };
        assert!(args(&["--join", &to.to_string()]).is_ok(), "an invitation with the server's key");
    }

    #[test]
    fn whoever_only_watches_sees_no_clock_that_stands() {
        let nobody = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let config = ClientConfig { name: "Test".into(), ..Default::default() };
        let mut net = session(ClientHandle::connect(&nobody.local_addr().unwrap().to_string(), config).unwrap(), None, Vec::new(), true, None);
        net.phase = Some(tmf_mp::msg::PhaseInfo { phase: NetPhase::Race, round: 1, go_ms: 0, end_ms: None });
        for launched in [false, true] {
            net.launched = launched;
            let mut v = RaceHudValues { time: "-0:02.50".into(), speed: "0".into(), distance: Some("0".into()), ..Default::default() };
            net.hud(&mut v, Instant::now(), true, |t| t.into(), |_| String::new());
            assert_eq!((v.time.is_empty(), v.speed.is_empty(), v.distance.is_none()), (!launched, !launched, !launched));
        }
    }

    #[test]
    fn the_track_of_the_race_before_is_no_answer() {
        let nobody = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let config = ClientConfig { name: "Test".into(), ..Default::default() };
        let link = ClientHandle::connect(&nobody.local_addr().unwrap().to_string(), config).unwrap();
        let mut net = session(link, None, Vec::new(), true, None);
        let track = |round_of, sha| TrackOffer {
            round_of,
            uid: "uid".into(),
            sha256: [sha; 32],
            title: String::new(),
            mode: NetMode::Rounds,
            laps: None,
            races: 0,
            model: false,
            size: None,
            modes: Vec::new(),
            options: Default::default(),
        };
        net.take_offer(track(1, 1));
        (net.searching, net.loaded) = (false, Some(([1; 32], None)));
        net.report(true);
        assert!(net.ready_sent);
        net.take_offer(track(2, 2));
        net.report(true);
        assert!(!net.ready_sent, "the new one is still looked for");
        (net.searching, net.loaded) = (false, Some(([2; 32], None)));
        net.report(true);
        assert!(net.ready_sent);
    }

    #[test]
    #[cfg(not(feature = "mods"))]
    fn a_server_that_goes_over_to_a_game_of_the_mods_is_left() {
        let nobody = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let config = ClientConfig { name: "Test".into(), ..Default::default() };
        let link = ClientHandle::connect(&nobody.local_addr().unwrap().to_string(), config).unwrap();
        let mut net = session(link, None, Vec::new(), true, Some(Room::default()));
        let plain = |round_of| TrackOffer {
            round_of,
            uid: "uid".into(),
            sha256: [1; 32],
            title: String::new(),
            mode: NetMode::TimeAttack,
            laps: None,
            races: 0,
            model: false,
            size: None,
            modes: Vec::new(),
            options: Default::default(),
        };
        let kart = Game { session: NetMode::Cup, modes: NetModes { items: true, ..Default::default() }, ..Game::default() };
        let note = |net: &mut NetPlay| net.menu.as_mut().and_then(|m| m.note.take());

        net.take_offer(plain(1));
        assert!(!net.outside_the_rules() && net.hopeless().is_none() && net.searching);

        // Others propose it: no vote for it and no proposal of this kind, everything else goes on.
        net.lobby.proposals = vec![tmf_mp::game::Proposal { by: 3, game: kart.clone(), votes: vec![3] }, tmf_mp::game::Proposal { by: 4, game: Game::default(), votes: Vec::new() }];
        assert!(!net.outside_the_rules());
        for (wish, refused) in [(NetRequest::Vote(0), true), (NetRequest::Vote(1), false), (NetRequest::Choose(kart.clone()), true), (NetRequest::Choose(Game::default()), false)] {
            net.wish(wish.clone());
            assert_eq!(note(&mut net).as_deref(), refused.then_some(NEEDS_MODS), "{wish:?}");
        }

        // It won.
        net.lobby.game = kart;
        assert!(net.outside_the_rules());
        net.lobby.game = Game::default();
        let changes: [fn(&mut TrackOffer); 4] = [
            |o| o.modes.push(Tag { name: "items".into(), version: 1 }),
            |o| o.modes.push(Tag { name: "not invented yet".into(), version: 9 }),
            |o| o.mode = NetMode::Coop,
            |o| o.model = true,
        ];
        for change in changes {
            let mut o = plain(2);
            change(&mut o);
            net.take_offer(o);
            assert!(net.outside_the_rules() && !net.searching, "nothing of it is loaded");
        }
        net.take_offer(plain(3));
        assert!(!net.outside_the_rules());
    }

    #[test]
    #[cfg(not(feature = "mods"))]
    fn no_game_of_the_mods_is_opened() {
        let track = Some(Path::new("a.Challenge.Gbx"));
        for more in [["--net-mode", "cup"], ["--net-mode", "coop"], ["--net-modes", "items"]] {
            let a = args(&[&["--host"][..], &more[..]].concat()).unwrap();
            assert_eq!(a.check(track, false), Err(NEEDS_MODS.into()), "{more:?}");
        }
        assert!(args(&["--host", "--net-mode", "rounds"]).unwrap().check(track, false).is_ok());
        let s = own_settings();
        assert!(s.modes.is_empty() && !s.track3d && !s.sessions.cup && !s.sessions.coop && s.check().is_ok(), "nor can a guest propose one");
    }

    #[test]
    fn the_race_on_the_last_track_is_not_ready_for_the_next_one() {
        assert!(!may_report(true, true, false), "still looking for the new track");
        assert!(may_report(true, false, false) && may_report(false, true, false), "loaded, and not there");
        assert!(!may_report(true, false, true) && !may_report(false, false, true), "once per track");
    }

    #[test]
    fn a_game_is_named_like_its_preset() {
        for p in presets() {
            assert_eq!(game_title(p.game.session, p.game.modes), p.name);
        }
        assert_eq!(game_title(NetMode::Rounds, NetModes { items: true, ..Default::default() }), "Rounds");
    }
}
