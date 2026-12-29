//! Servers from the launcher: one at home as a child process, and any other one through the same [`Link`]. The page is
//! `pages/servers.rs`.
//!
//! The home server has its own folder below our data and gets copies of the chosen tracks. It is told everything over its
//! standard streams, so no port is open for its administration, and it ends with the launcher.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tmf_admin::lines::Lines;
use tmf_admin::{Link, form};
use tmf_library::cups::{Folders, path_key};
use tmf_modes::items::{Item, ItemSet};
use tmf_modes::objects::Course;
use tmf_mp::DEFAULT_PORT;
use tmf_mp::admin::{MAX_UPLOAD, Reply, Request, Settings, Status, TrackRow};
use tmf_mp::client::ClientConfig;
use tmf_mp::cup::PointRule;
use tmf_mp::favourites::{self, Favourite};
use tmf_mp::flow::Mode;
use tmf_mp::game::{Game, Modes, Needs, Pick, obstacle, presets};
use tmf_mp::invite::Invite;
use tmf_mp::known::{Known, Stranger};
use tmf_mp::lan::{Found, Search};
use tmf_mp::addresses::{self, Address, is_public};
use tmf_mp::secure::{Id, Identity};
use tmf_mp::udp::RemoteAdmin;

use crate::cups::{Cups, Open, set_game};
use crate::edition::{Edition, Half};
use crate::router::{Firewall, Gateway, Reach, Router, firewall};
use crate::thumbs::Thumbs;
use crate::tracks::Tracks;

const SERVER_EXE: &str = "opentmf-server";
const LOG_LINES: usize = 60;
/// How long a server may take to say goodbye to its players.
const GOODBYE: Duration = Duration::from_secs(3);
const ASK_EVERY: Duration = Duration::from_secs(1);
const MAX_CHOSEN: usize = 200;
const FAVOURITES_AGAIN: Duration = Duration::from_secs(2);
/// Away from the page for so long: the tracks are listed again, a new one may be there.
const AWAY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    Host,
    Join,
    Remote,
}

/// Of setting up a server; one is open at a time.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Step {
    #[default]
    Game,
    Tracks,
    People,
}

impl Step {
    pub const ALL: [Step; 3] = [Step::Game, Step::Tracks, Step::People];

    pub fn next(self) -> Option<Step> {
        Step::ALL.get(self as usize + 1).copied()
    }

    pub fn before(self) -> Option<Step> {
        Step::ALL.get((self as usize).checked_sub(1)?).copied()
    }
}

/// So many tracks are chosen by lot.
pub const LOT: usize = 4;
/// Files read at most while looking for them.
const MAX_TRIES: usize = 40;

/// The tracks behind the filter in an order drawn by lot, the ones that suit the game best first: with items or
/// collisions circuits, and nothing over three minutes.
fn by_lot(tracks: &Tracks, game: &Game, lot: u64) -> Vec<PathBuf> {
    let laps = game.session != Mode::TimeAttack && (game.modes.items || game.modes.collision);
    let mut all: Vec<_> = tracks.all_shown().collect();
    let mut x = lot.max(1);
    for i in (1..all.len()).rev() {
        // xorshift64
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        all.swap(i, (x % (i as u64 + 1)) as usize);
    }
    all.sort_by_key(|t| (laps && !t.is_circuit(), t.length_ms.is_some_and(|ms| ms > 180_000)));
    all.into_iter().map(|t| t.path.clone()).collect()
}

/// A track of the player for the server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chosen {
    /// A track file, or the folder of a 3D track.
    pub path: PathBuf,
    pub title: String,
    pub model: bool,
    pub course: Course,
}

impl Chosen {
    /// The same file, however it is written.
    pub fn is(&self, path: &Path) -> bool {
        self.path == path || path_key(&self.path) == path_key(path)
    }

    pub fn read(path: &Path) -> Result<Chosen, String> {
        if path.is_dir() {
            let d = tmf_track3d::library::load_draft(path)?;
            if d.start.is_none() || d.finish.is_none() {
                return Err(format!("\"{}\" has no start and finish yet.", d.settings.name));
            }
            return Ok(Chosen { path: path.into(), title: d.settings.name, model: true, course: d.settings.modes });
        }
        let t = tmf_mp::track::Track::read(path)?;
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let course = match tmf_editor::mode_chunk::read(&bytes).map_err(|e| e.to_string())? {
            Some(text) => Course::parse(&text)?,
            None => Course::default(),
        };
        Ok(Chosen { path: path.into(), title: t.title, model: false, course })
    }

    pub fn needs(&self) -> Modes {
        Modes::needed(&self.course)
    }

    /// Why it cannot be played in this game.
    pub fn why_not(&self, s: &Settings) -> Option<String> {
        obstacle(&s.frame(), s.game.session, s.game.modes, Needs { course: Some(&self.course), model: self.model }).map(|o| o.text())
    }

    /// Name and content of the file the server gets.
    fn file(&self) -> Result<(String, Vec<u8>), String> {
        let (ending, bytes) = if self.model {
            let to = std::env::temp_dir().join(format!("opentmf-{}.{}", std::process::id(), tmf_track3d::library::EXTENSION));
            tmf_track3d::library::share(&self.path, &to)?;
            let bytes = std::fs::read(&to).map_err(|e| e.to_string());
            let _ = std::fs::remove_file(&to);
            (tmf_track3d::library::EXTENSION, bytes?)
        } else {
            ("Challenge.Gbx", std::fs::read(&self.path).map_err(|e| format!("{}: {e}", self.title))?)
        };
        if bytes.len() > MAX_UPLOAD {
            return Err(format!("\"{}\" is larger than {} MB.", self.title, MAX_UPLOAD >> 20));
        }
        let sum: String = tmf_mp::crypto::sha256(&bytes)[..8].iter().map(|b| format!("{b:02x}")).collect();
        Ok((format!("{sum}.{ending}"), bytes))
    }
}

/// The fields of the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub settings: Settings,
    pub points: String,
    pub password: String,
    pub needs_password: bool,
    /// Only what the original game can play.
    pub plain: bool,
}

impl Default for Form {
    fn default() -> Self {
        // The first card, so that one click on Start is enough.
        let game = presets().into_iter().next().map(|p| p.game).unwrap_or_default();
        Form::of(Settings { game, ..Default::default() })
    }
}

impl Form {
    pub fn of(settings: Settings) -> Form {
        let points = settings.game.points.iter().map(u16::to_string).collect::<Vec<_>>().join(", ");
        Form { points, password: String::new(), needs_password: settings.has_password, plain: false, settings }
    }

    /// Loads a template: its add-ons and all settings; the tracks stay.
    pub fn choose(&mut self, game: &Game) {
        let old = std::mem::replace(&mut self.settings.game, game.clone());
        self.settings.modes = self.settings.modes.and(game.modes);
        (self.settings.game.pick, self.settings.game.tracks) = (old.pick, old.tracks);
        self.points = self.settings.game.points.iter().map(u16::to_string).collect::<Vec<_>>().join(", ");
    }

    /// The ready-made points in the field; `None`: a list of one's own.
    pub fn point_rule(&self) -> Option<PointRule> {
        let list = form::parse_points(&self.points).ok()?;
        if list.is_empty() { Some(PointRule::Auto) } else { [PointRule::Game, PointRule::Kart].into_iter().find(|r| r.table(false)[..] == list[..]) }
    }

    /// The server knows only lists: an empty one goes by the items.
    pub fn set_points(&mut self, rule: PointRule) {
        self.points = if rule == PointRule::Auto { String::new() } else { rule.table(false).map(|p| p.to_string()).join(", ") };
    }

    /// An add-on that is played has to be allowed, too.
    pub fn tick(&mut self, mode: &str, on: bool) {
        if let Some(m) = form::mode_mut(&mut self.settings.game.modes, mode) {
            *m = on;
        }
        self.settings.modes = self.settings.modes.and(self.settings.game.modes);
    }

    pub fn items(&self) -> ItemSet {
        self.settings.game.race_options().items.item_set()
    }

    /// One of them always stays.
    pub fn toggle_item(&mut self, item: Item) {
        let old = self.items();
        let set = Item::ALL.into_iter().filter(|i| old.has(*i) != (*i == item)).fold(ItemSet::NONE, ItemSet::with);
        if !set.is_empty() {
            let mut o = self.settings.game.race_options();
            o.items.allow(set);
            self.settings.game.set_race_options(&o);
        }
    }

    /// Takes over what a server plays now.
    pub fn take_game(&mut self, game: Game) {
        self.points = game.points.iter().map(u16::to_string).collect::<Vec<_>>().join(", ");
        self.settings.game = game;
    }

    /// What the server gets, or the first thing wrong.
    pub fn finish(&self) -> Result<Settings, String> {
        let mut s = self.settings.clone();
        s.game.points = form::parse_points(&self.points)?;
        s.password = match (self.needs_password, self.password.is_empty()) {
            (false, _) => Some(String::new()),
            (true, false) => Some(self.password.clone()),
            (true, true) if self.settings.has_password => None,
            (true, true) => return Err("Enter a password, or let everybody in.".into()),
        };
        s.has_password = false;
        s.check()?;
        Ok(s)
    }
}

/// What the launcher keeps between two starts; no passwords.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    settings: Settings,
    tracks: Vec<PathBuf>,
    port: u16,
    address: String,
    /// The password itself is not kept: without it such a server must not start by itself.
    needs_password: bool,
    start_with_launcher: bool,
    last_joined: String,
    /// What the server of the original half plays; `settings` has the one with mods.
    original: Game,
}

/// The first card of the original half.
fn plain_game() -> Game {
    presets().into_iter().map(|p| p.game).find(is_plain).unwrap_or_default()
}

/// Rules the original game knows.
pub fn is_plain(g: &Game) -> bool {
    matches!(g.session, Mode::TimeAttack | Mode::Rounds) && g.modes == Modes::default()
}

impl Default for Kept {
    fn default() -> Self {
        Kept { settings: Form::default().settings, tracks: Vec::new(), port: DEFAULT_PORT, address: String::new(), needs_password: false, start_with_launcher: false, last_joined: String::new(), original: plain_game() }
    }
}

enum Job {
    Call(Request),
    Upload(Box<Chosen>),
    /// Sends the tracks and plays them in this order.
    Cup(Vec<Chosen>, Box<Game>),
}

/// Checksum, name and content.
type TrackFile = (String, String, Vec<u8>);

fn send_cup(link: &mut dyn Link, files: impl Iterator<Item = Result<TrackFile, String>>, mut game: Game) -> Result<(Option<Request>, Reply), String> {
    (game.pick, game.tracks) = (Pick::Listed, Vec::new());
    for f in files {
        let (id, name, bytes) = match f {
            Ok(f) => f,
            Err(e) => return Ok((None, Reply::error(tmf_mp::admin::Refusal::Track, e))),
        };
        // A server that has the track already says so with `Done`.
        if let r @ Reply::Error { .. } = link.upload(&name, &bytes, &mut |_| {})? {
            return Ok((None, r));
        }
        game.tracks.push(id);
    }
    let r = Request::Choose { game };
    link.call(&r).map(|a| (Some(r), a))
}

/// A server that is being managed. A thread waits for its replies, not the page.
pub struct Connection {
    jobs: Sender<Job>,
    replies: Receiver<Result<(Option<Request>, Reply), String>>,
    /// Jobs without a reply yet.
    open: usize,
    /// Cups on their way.
    sending: bool,
    asked: Instant,
    pub status: Option<Status>,
    pub tracks: Vec<TrackRow>,
    /// Keys on the list for a server that only lets friends in.
    pub friends: Vec<String>,
    pub form: Option<Form>,
    /// The server has just taken this game.
    pub played: Option<Game>,
    pub error: Option<String>,
    pub ended: bool,
}

impl Connection {
    pub fn new(link: Box<dyn Link>) -> Connection {
        Connection::open(move || Ok(link))
    }

    /// `make` may take long; the thread of the connection waits for it.
    fn open(make: impl FnOnce() -> Result<Box<dyn Link>, String> + Send + 'static) -> Connection {
        let (jobs, todo) = channel::<Job>();
        let (done, replies) = channel();
        std::thread::spawn(move || {
            let mut link = match make() {
                Ok(l) => l,
                Err(e) => return drop(done.send(Err(e))),
            };
            // Ends when the page lets go of the connection; that closes the link.
            for job in todo {
                let answer = match job {
                    Job::Call(r) => link.call(&r).map(|a| (Some(r), a)),
                    Job::Upload(t) => match t.file() {
                        Ok((name, bytes)) => link.upload(&name, &bytes, &mut |_| {}).map(|a| (None, a)),
                        Err(e) => Ok((None, Reply::error(tmf_mp::admin::Refusal::Track, e))),
                    },
                    Job::Cup(tracks, game) => {
                        let file = |t: &Chosen| t.file().and_then(|(name, bytes)| Ok((tmf_mp::track::Track::from_bytes(&bytes, &t.path)?.id(), name, bytes)));
                        send_cup(&mut *link, tracks.iter().map(file), *game)
                    }
                };
                let broken = answer.is_err();
                if done.send(answer).is_err() || broken {
                    return;
                }
            }
        });
        let mut c = Connection { jobs, replies, open: 0, sending: false, asked: Instant::now(), status: None, tracks: Vec::new(), friends: Vec::new(), form: None, played: None, error: None, ended: false };
        [Request::Status, Request::Tracks, Request::People].into_iter().for_each(|r| c.ask(r));
        c
    }

    fn job(&mut self, j: Job) {
        if self.jobs.send(j).is_ok() {
            self.open += 1;
        }
    }

    pub fn ask(&mut self, r: Request) {
        self.job(Job::Call(r));
    }

    pub fn upload(&mut self, t: Chosen) {
        self.job(Job::Upload(Box::new(t)));
        self.ask(Request::Tracks);
    }

    /// `game`: how it is played; its tracks are replaced.
    pub fn play_cup(&mut self, tracks: Vec<Chosen>, game: Game) {
        self.sending = true;
        self.job(Job::Cup(tracks, Box::new(game)));
        self.ask(Request::Tracks);
    }

    pub fn is_sending(&self) -> bool {
        self.sending
    }

    pub fn is_busy(&self) -> bool {
        self.open > 0
    }

    fn poll(&mut self) {
        loop {
            match self.replies.try_recv() {
                Ok(Ok((request, reply))) => {
                    self.open = self.open.saturating_sub(1);
                    self.sending &= self.open > 0;
                    self.take(request, reply);
                }
                Ok(Err(e)) => {
                    self.ended = true;
                    self.error.get_or_insert(e);
                    return;
                }
                Err(_) => break,
            }
        }
        if !self.ended && self.open == 0 && self.asked.elapsed() >= ASK_EVERY {
            self.asked = Instant::now();
            self.ask(Request::Status);
        }
    }

    fn take(&mut self, request: Option<Request>, reply: Reply) {
        match reply {
            Reply::Status(s) => self.status = Some(s),
            Reply::Tracks { tracks } => self.tracks = tracks,
            Reply::People { people } => self.friends = people.into_iter().filter(|p| p.friend).map(|p| p.id).collect(),
            Reply::Settings { settings } => self.form = Some(Form::of(settings)),
            Reply::Error { text, .. } => self.error = Some(text),
            Reply::Done if request == Some(Request::Stop) => self.ended = true,
            Reply::Done => {
                if let Some(Request::Choose { game }) = request {
                    self.played = Some(game);
                }
            }
            _ => {}
        }
    }
}

/// The server at home.
pub struct Home {
    child: Child,
    pub connection: Connection,
    log: Receiver<String>,
    pub lines: Vec<String>,
    stopping: Option<Instant>,
}

impl Home {
    fn start(dir: &Path, exe: &Path, settings: &Settings, port: u16, tracks: &[Chosen]) -> Result<Home, String> {
        let folder = dir.join("tracks");
        fill_folder(&folder, tracks)?;
        let config = dir.join("server.toml");
        // Whoever starts the server owns it, also in the lobby of the game.
        write(&config, &server_toml(&settings.name, port, &own_key()?.id().text()))?;
        let mut cmd = Command::new(exe);
        cmd.arg("--stdio").arg(&config).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            return Err("the server has no standard streams".into());
        };
        let (tx, log) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    // Keeps reading, or the server would block on a full pipe.
                    continue;
                }
            }
        });
        let mut connection = Connection::new(Box::new(Lines::new(BufReader::new(stdout), stdin)));
        connection.ask(Request::ChangeSettings { settings: settings.clone() });
        connection.ask(Request::Choose { game: settings.game.clone() });
        Ok(Home { child, connection, log, lines: Vec::new(), stopping: None })
    }

    pub fn stop(&mut self) {
        if self.stopping.is_none() {
            self.stopping = Some(Instant::now());
            self.connection.ask(Request::Stop);
        }
    }

    pub fn is_stopping(&self) -> bool {
        self.stopping.is_some()
    }

    /// `true`: it has ended.
    fn poll(&mut self) -> bool {
        self.connection.poll();
        self.lines.extend(self.log.try_iter());
        let extra = self.lines.len().saturating_sub(LOG_LINES);
        self.lines.drain(..extra);
        if self.stopping.is_some_and(|t| t.elapsed() > GOODBYE) {
            let _ = self.child.kill();
        }
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    /// The launcher closes: waits for the goodbye, but not for long.
    fn finish(mut self) {
        self.stop();
        while !self.poll() {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        // Also on a crash of the page: nobody else could stop it. Ended ones do not mind.
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Only what has to be known before the first request; the password never goes into the file.
fn server_toml(name: &str, port: u16, owner: &str) -> String {
    let name = name.replace('\\', "\\\\").replace('"', "\\\"");
    format!("# Written by the launcher with every start.\nname = \"{name}\"\nport = {port}\ntracks_folder = \"tracks\"\nowner = \"{owner}\"\n")
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A file this launcher put there: "007-0123456789abcdef.".
fn is_copy(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() > 21 && b[..3].iter().all(u8::is_ascii_digit) && b[3] == b'-' && b[4..20].iter().all(u8::is_ascii_hexdigit) && b[20] == b'.'
}

/// Copies of exactly these tracks, in this order by name.
fn fill_folder(folder: &Path, tracks: &[Chosen]) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", folder.display());
    // Read first: a track that is gone must not leave an empty server behind.
    let files = tracks.iter().map(Chosen::file).collect::<Result<Vec<_>, _>>()?;
    std::fs::create_dir_all(folder).map_err(fail)?;
    for e in std::fs::read_dir(folder).map_err(fail)?.flatten() {
        if e.file_name().to_str().is_some_and(is_copy) {
            std::fs::remove_file(e.path()).map_err(fail)?;
        }
    }
    for (i, (name, bytes)) in files.iter().enumerate() {
        std::fs::write(folder.join(format!("{i:03}-{name}")), bytes).map_err(fail)?;
    }
    Ok(())
}

pub struct ServersState {
    pub tab: Tab,
    pub step: Step,
    pub start_with_launcher: bool,
    /// The launcher has just been opened and the server is to start with it.
    start_now: bool,
    pub form: Form,
    pub port: u16,
    /// The player's address on the internet as they know it, for the invitation.
    pub address: String,
    /// Addresses of this computer, the best for the local network first, and the one of the invitation.
    pub own: Vec<Address>,
    pub own_at: usize,
    pub chosen: Vec<Chosen>,
    pub tracks: Tracks,
    pub thumbs: Thumbs,
    pub cups: Cups,
    /// The install the tracks are from, and when the page was last seen.
    seen: Option<(Option<PathBuf>, Instant)>,
    pub home: Option<Home>,
    /// Whether friends on the internet get in; only while the server runs.
    pub router: Option<Router>,
    /// Those of ended servers, which may still be closing the port.
    closing: Vec<std::thread::JoinHandle<()>>,
    pub firewall: Firewall,
    /// The last lines of a server that has ended.
    pub last_words: Vec<String>,
    pub message: Option<(bool, String)>,
    /// As in the file, which the game changes too.
    pub favourites: Vec<Favourite>,
    favourites_read: Instant,
    /// Invitation or address of the server the launcher joined last.
    pub last_joined: String,
    pub join_name: String,
    pub join_address: String,
    pub join_password: String,
    search: Option<Search>,
    pub games: Vec<Found>,
    pub remote_address: String,
    pub remote_code: String,
    pub remote_password: String,
    pub remote: Option<Connection>,
    /// Another server answers under a known address; waits for the player's decision.
    pub stranger: Option<Asked>,
    /// Passphrase and file of a key backup, being typed.
    pub key_passphrase: String,
    pub key_file: String,
    key_id: Option<String>,
    dir: Option<PathBuf>,
    kept: Kept,
    /// Game and allowed add-ons of the other half of the launcher.
    other: (Game, Modes),
}

impl ServersState {
    pub fn new(shot: bool) -> ServersState {
        let dir = if shot { None } else { tmf_paths::shared_dir().map(|d| d.join("server")) };
        let kept: Kept = dir
            .as_ref()
            .and_then(|d| std::fs::read(d.join("launcher.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let chosen: Vec<Chosen> = kept.tracks.iter().filter_map(|p| Chosen::read(p).ok()).collect();
        ServersState {
            tab: Tab::default(),
            step: Step::default(),
            start_with_launcher: kept.start_with_launcher,
            start_now: kept.start_with_launcher,
            form: Form { needs_password: kept.needs_password, ..Form::of(kept.settings.clone()) },
            port: kept.port,
            address: kept.address.clone(),
            own: if shot { Vec::new() } else { addresses::own() },
            own_at: 0,
            chosen,
            tracks: Tracks::default(),
            thumbs: Thumbs::new(tmf_paths::cache_dir().filter(|_| !shot).map(|d| d.join("thumbs"))),
            cups: Cups::default(),
            seen: None,
            home: None,
            router: None,
            closing: Vec::new(),
            firewall: Firewall::Unknown,
            last_words: Vec::new(),
            message: None,
            favourites: dir.as_deref().and_then(Path::parent).map(favourites::load).unwrap_or_default(),
            favourites_read: Instant::now(),
            last_joined: kept.last_joined.clone(),
            join_name: String::new(),
            join_address: String::new(),
            join_password: String::new(),
            search: None,
            games: Vec::new(),
            remote_address: String::new(),
            remote_code: String::new(),
            remote_password: String::new(),
            remote: None,
            stranger: None,
            key_passphrase: String::new(),
            key_file: String::new(),
            key_id: None,
            dir,
            other: (kept.original.clone(), Modes::default()),
            kept,
        }
    }

    /// Each half has a game of its own; everything else about the server is the same.
    pub fn set_edition(&mut self, e: Edition) {
        if self.form.plain != e.has_mods() {
            return;
        }
        let s = &mut self.form.settings;
        s.game.points = form::parse_points(&self.form.points).unwrap_or_default();
        std::mem::swap(&mut s.game, &mut self.other.0);
        std::mem::swap(&mut s.modes, &mut self.other.1);
        self.form.points = s.game.points.iter().map(u16::to_string).collect::<Vec<_>>().join(", ");
        self.form.plain = !e.has_mods();
        self.tracks.filter = crate::tracks::Filter { plain: self.form.plain, ..Default::default() };
    }

    pub fn exe() -> PathBuf {
        let name = format!("{SERVER_EXE}{}", std::env::consts::EXE_SUFFIX);
        std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(&name))).unwrap_or_else(|| PathBuf::from(name))
    }

    /// Reads the favourites again now and then while they are shown.
    pub fn look_at_favourites(&mut self) {
        if self.favourites_read.elapsed() < FAVOURITES_AGAIN {
            return;
        }
        self.favourites_read = Instant::now();
        if let Some(dir) = self.dir.as_deref().and_then(Path::parent) {
            self.favourites = favourites::load(dir);
        }
    }

    fn change_favourites(&mut self, change: impl FnOnce(&Path) -> Result<Vec<Favourite>, String>) {
        let Some(dir) = self.dir.as_deref().and_then(Path::parent) else { return };
        match change(dir) {
            Ok(all) => self.favourites = all,
            Err(e) => self.message = Some((false, e)),
        }
    }

    pub fn add_favourite(&mut self, new: Favourite) {
        self.change_favourites(|dir| favourites::add(dir, new));
    }

    pub fn remove_favourite(&mut self, address: &str) {
        self.change_favourites(|dir| favourites::remove(dir, address));
    }

    pub fn poll(&mut self) {
        if std::mem::take(&mut self.start_now) {
            self.start();
        }
        if self.home.as_mut().is_some_and(Home::poll)
            && let Some(h) = self.home.take()
        {
            if !h.is_stopping() {
                let why = h.lines.last().cloned().or_else(|| h.connection.error.clone()).unwrap_or_default();
                self.message = Some((false, format!("The server has ended by itself. {why}")));
            }
            self.last_words = h.lines.clone();
            self.leave_router();
        }
        if let Some(r) = &mut self.router {
            r.poll();
        }
        if let Some(r) = &mut self.remote {
            r.poll();
        }
        if let Some(s) = &self.search {
            while let Some(f) = s.poll() {
                self.games.push(f);
            }
            if !s.running() {
                self.search = None;
            }
        }
    }

    /// Fills an empty list: with the first cup that is all here, else by lot.
    fn choose_tracks(&mut self) {
        match self.cups.list.iter().position(|l| l.missing() == 0 && !l.cup.tracks.is_empty()).filter(|_| !self.form.plain) {
            Some(i) if self.form.settings.game.session == Mode::Cup => self.load_cup(i),
            Some(i) => self.chosen = Cups::read(&self.cups.list[i]).0,
            None => {}
        }
        if self.chosen.is_empty() {
            self.draw_tracks();
        }
    }

    /// Replaces the list by a few tracks that suit the game, out of those behind the filter.
    pub fn draw_tracks(&mut self) {
        self.tracks.look_up();
        let lot = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
        let order = by_lot(&self.tracks, &self.form.settings.game, lot);
        let s = &self.form.settings;
        let drawn: Vec<Chosen> = order.iter().take(MAX_TRIES).filter_map(|p| Chosen::read(p).ok()).filter(|c| c.why_not(s).is_none()).take(LOT).collect();
        if drawn.is_empty() {
            self.message = Some((false, crate::strings::servers::NOTHING_FOUND().into()));
            return;
        }
        (self.message, self.chosen, self.cups.open) = (None, drawn, None);
        let g = &mut self.form.settings.game;
        if g.session == Mode::Cup {
            set_game(g, self.chosen.len(), g.laps);
        }
    }

    pub fn start(&mut self) {
        self.message = None;
        if self.chosen.is_empty() {
            self.choose_tracks();
        }
        // The server's folder holds exactly the chosen tracks in their order.
        let g = &mut self.form.settings.game;
        (g.pick, g.tracks) = (Pick::InTurn, Vec::new());
        let started = self.form.finish().and_then(|mut s| {
            if self.form.plain {
                (s.modes, s.track3d) = (Modes::default(), false);
            }
            let dir = self.dir.as_ref().ok_or("There is no folder for the server's data.")?;
            if self.chosen.is_empty() {
                return Err("Choose at least one track.".to_string());
            }
            let exe = Self::exe();
            if !exe.is_file() {
                return Err(format!("{SERVER_EXE} is missing next to the launcher."));
            }
            Home::start(dir, &exe, &s, self.port, &self.chosen)
        });
        match started {
            Ok(h) => {
                // The network may be another one than when the launcher was opened.
                (self.own, self.own_at, self.home) = (addresses::own(), 0, Some(h));
                self.leave_router();
                self.router = Some(Router::new(self.gateway(), self.port));
                self.firewall = firewall(&Self::exe());
            }
            Err(e) => self.message = Some((false, e)),
        }
    }

    /// Closes the port if it was opened for the server.
    fn leave_router(&mut self) {
        self.closing.retain(|t| !t.is_finished());
        self.closing.extend(self.router.take().and_then(Router::close));
    }

    /// The router of the home network; never that of a VPN, and nothing out on the internet.
    fn gateway(&self) -> Option<Gateway> {
        let a = self.own.first().filter(|a| !a.private_only && !is_public(a.ip.into()))?;
        a.gateway.filter(|g| !is_public((*g).into())).map(|g| Gateway::new(g, a.ip))
    }

    pub fn reach(&self) -> Reach {
        let visited = self.home.as_ref().and_then(|h| h.connection.status.as_ref()).is_some_and(|s| s.from_outside);
        let news = self.router.as_ref().map(|r| r.news).unwrap_or_default();
        Reach::of(&news, self.own.first().map(|a| a.ip), visited)
    }

    pub fn add(&mut self, path: &Path) {
        if self.chosen.iter().any(|c| c.is(path)) || self.chosen.len() >= MAX_CHOSEN {
            return;
        }
        match Chosen::read(path) {
            Ok(c) => self.chosen.push(c),
            Err(e) => self.message = Some((false, e)),
        }
    }

    /// The page is shown: lists the tracks of this install when it was not just here.
    pub fn enter(&mut self, packs: Option<&Path>) {
        if self.dir.is_some() {
            let same = self.seen.as_ref().is_some_and(|(p, at)| p.as_deref() == packs && at.elapsed() < AWAY);
            if !same {
                let folders = Folders::of(packs);
                self.tracks.load(folders.clone(), tmf_paths::cups_dir());
                let open = self.cups.open.take();
                self.cups = Cups::new(tmf_paths::cups_dir(), folders);
                self.cups.open = open;
                self.cups.refresh(&self.tracks);
            }
            self.seen = Some((packs.map(Path::to_path_buf), Instant::now()));
        }
        if self.tracks.poll() {
            self.cups.refresh(&self.tracks);
        }
    }

    /// While the list stands for a cup, the cup has as many races as the list has tracks.
    fn changed(&mut self, before: usize) {
        let g = &mut self.form.settings.game;
        if self.cups.open.is_some() && g.session == Mode::Cup && usize::from(g.races) == before {
            set_game(g, self.chosen.len(), g.laps);
        }
    }

    pub fn toggle(&mut self, path: &Path) {
        let before = self.chosen.len();
        match self.chosen.iter().position(|c| c.is(path)) {
            Some(i) => _ = self.chosen.remove(i),
            None => self.add(path),
        }
        self.changed(before);
    }

    pub fn remove(&mut self, i: usize) {
        let before = self.chosen.len();
        self.chosen.remove(i);
        self.changed(before);
    }

    /// Chooses exactly the tracks of a cup and makes the game a cup over them.
    pub fn load_cup(&mut self, i: usize) {
        let Some(l) = self.cups.list.get(i) else { return };
        let (chosen, missing, errors) = Cups::read(l);
        self.message = (!errors.is_empty()).then(|| (false, errors.join(". ")));
        if chosen.is_empty() && !l.cup.tracks.is_empty() {
            return;
        }
        let laps = l.cup.laps;
        self.cups.open = Some(Open { name: l.cup.name.clone(), cup: l.cup.clone(), missing, asks_delete: false });
        self.chosen = chosen;
        set_game(&mut self.form.settings.game, self.chosen.len(), laps);
    }

    /// After a template: it says how to play, the cup on which tracks.
    pub fn keep_cup(&mut self) {
        if self.form.settings.game.session == Mode::Cup
            && let Some(o) = &self.cups.open
        {
            set_game(&mut self.form.settings.game, self.chosen.len(), o.cup.laps);
        }
    }

    pub fn save_cup(&mut self, as_new: bool) {
        self.message = Some(match self.cups.save(&self.chosen, self.form.settings.game.laps, as_new, &self.tracks) {
            Ok(name) => (true, format!("{} {name}", crate::strings::servers::CUP_SAVED())),
            Err(e) => (false, e),
        });
    }

    pub fn delete_cup(&mut self) {
        self.message = self.cups.delete(&self.tracks).err().map(|e| (false, e));
    }

    /// Searches the local network, once and only when asked to.
    pub fn search_network(&mut self) {
        self.games.clear();
        match Search::network() {
            Ok(s) => self.search = Some(s),
            Err(e) => self.message = Some((false, e.to_string())),
        }
    }

    pub fn is_searching(&self) -> bool {
        self.search.is_some()
    }

    /// Invitation to the server at home, for the same network.
    pub fn invitation(&self) -> Option<Invite> {
        self.invitation_to(self.own.get(self.own_at)?.ip.to_string())
    }

    /// The same for the internet.
    pub fn invitation_outside(&self) -> Option<Invite> {
        self.invitation_to(self.address_outside()?)
    }

    /// The player's own word for it, else the one the router or this computer has there.
    pub fn address_outside(&self) -> Option<String> {
        let public = |ip: &std::net::Ipv4Addr| is_public((*ip).into());
        Some(match self.address.trim() {
            "" => self.own.first().map(|a| a.ip).filter(public).or_else(|| self.router.as_ref()?.news.outside.filter(public))?.to_string(),
            a => tmf_mp::udp::split_address(a).ok()?.0,
        })
    }

    fn invitation_to(&self, host: String) -> Option<Invite> {
        let status = self.home.as_ref()?.connection.status.as_ref()?;
        Some(Invite { host, port: self.port, server: Id::parse(&status.server_id) })
    }

    /// Says whom to expect at this address; `None`: not the one known there, or no address, and the player is told.
    pub fn check(&mut self, address: &str, password: &str) -> Option<Invite> {
        let mut to = Invite::parse(address).map_err(|e| self.message = Some((false, e))).ok()?;
        match tmf_paths::shared_dir().map_or(Ok(None), |d| Known::load(&d).expected(&to)) {
            Ok(server) => {
                to.server = server;
                Some(to)
            }
            Err(who) => {
                self.stranger = Some(Asked { who, address: address.into(), password: password.into(), remote: false });
                None
            }
        }
    }

    /// The player trusts the new key; `Some`: joins with this address and password.
    pub fn trust_stranger(&mut self) -> Option<(String, String)> {
        let asked = self.stranger.take()?;
        if let Err(e) = tmf_paths::shared_dir().ok_or("no data folder".to_string()).and_then(|d| Known::load(&d).forget(&asked.who.address)) {
            self.message = Some((false, e));
            return None;
        }
        if asked.remote {
            self.connect_remote();
            return None;
        }
        Some((asked.address, asked.password))
    }

    /// How the player's key is shown to others. Made on first use, but not for a picture of the page.
    pub fn key_id(&mut self) -> &str {
        if self.key_id.is_none() && self.dir.is_some() {
            self.key_id = Some(own_key().map_or_else(|e| e, |k| k.id().short()));
        }
        self.key_id.as_deref().unwrap_or("-")
    }

    /// Writes the key, encrypted with the passphrase, to a file the player can take along.
    pub fn export_key(&mut self) {
        let phrase = std::mem::take(&mut self.key_passphrase);
        let export = || {
            let file = tmf_paths::shared_dir().ok_or("no data folder")?.join("player-key-backup.txt");
            write(&file, &tmf_mp::identity::export(&own_key()?, &phrase)?)?;
            Ok::<_, String>(file.display().to_string())
        };
        self.message = Some(match export() {
            Ok(file) => (true, format!("{} {file}", crate::strings::servers::KEY_EXPORTED())),
            Err(e) => (false, e),
        });
    }

    /// Takes over the key of a backup. The one used until now stays beside it: it may own a server.
    pub fn import_key(&mut self) {
        let phrase = std::mem::take(&mut self.key_passphrase);
        let read = || {
            let path = PathBuf::from(self.key_file.trim().trim_matches('"'));
            if std::fs::metadata(&path).map_err(|e| e.to_string())?.len() > 4096 {
                return Err("this is no key backup".to_string());
            }
            let new = tmf_mp::identity::import(&std::fs::read_to_string(&path).map_err(|e| e.to_string())?, &phrase)?;
            let own = tmf_paths::shared_dir().ok_or("no data folder")?.join(tmf_mp::identity::FILE);
            let old = own_key()?;
            if old.id() != new.id() {
                tmf_mp::identity::store(&own.with_extension(format!("before-{}.key", new.id().short())), &old)?;
                tmf_mp::identity::store(&own, &new)?;
            }
            Ok(())
        };
        self.message = Some(match read() {
            Ok(()) => (true, crate::strings::servers::KEY_IMPORTED().to_string()),
            Err(e) => (false, e),
        });
        self.key_id = None;
    }

    pub fn connect_remote(&mut self) {
        let address = self.remote_address.clone();
        match self.check(&address, "") {
            Some(to) => {
                let (password, code) = (std::mem::take(&mut self.remote_password), std::mem::take(&mut self.remote_code));
                let mut c = Connection::open(move || Ok(Box::new(Remote::open(&to, &password, &code)?)));
                c.ask(Request::Settings);
                self.remote = Some(c);
            }
            None => {
                if let Some(s) = &mut self.stranger {
                    s.remote = true;
                }
            }
        }
    }

    pub fn save(&mut self) {
        let Some(dir) = &self.dir else { return };
        let mut settings = self.form.settings.clone();
        (settings.password, settings.has_password) = (None, false);
        settings.game.points = form::parse_points(&self.form.points).unwrap_or_default();
        let mut original = self.other.0.clone();
        if self.form.plain {
            original = std::mem::replace(&mut settings.game, self.other.0.clone());
            settings.modes = self.other.1;
        }
        let now = Kept { settings, tracks: self.chosen.iter().map(|c| c.path.clone()).collect(), port: self.port, address: self.address.clone(), needs_password: self.form.needs_password, start_with_launcher: self.start_with_launcher, last_joined: self.last_joined.clone(), original };
        if now == self.kept {
            return;
        }
        if let Err(e) = favourites::save_others(dir.parent().unwrap_or(dir), &now) {
            self.message = Some((false, e));
        }
        self.kept = now;
    }

    /// Before the launcher closes.
    pub fn close(&mut self) {
        self.save();
        if let Some(h) = self.home.take() {
            h.finish();
        }
        self.leave_router();
        self.closing.drain(..).for_each(|t| _ = t.join());
    }
}

/// What the player wanted when the server turned out to be another one.
#[derive(Clone)]
pub struct Asked {
    who: Stranger,
    address: String,
    password: String,
    remote: bool,
}

impl Asked {
    pub fn address(&self) -> &str {
        &self.who.address
    }
}

/// The player's key, the same file the game uses.
fn own_key() -> Result<Identity, String> {
    tmf_mp::identity::load_or_create(&tmf_paths::shared_dir().ok_or("no data folder")?.join(tmf_mp::identity::FILE))
}

/// A server elsewhere, over the encrypted connection of the game; the player's key is the one the game uses.
struct Remote(RemoteAdmin);

impl Remote {
    /// Waits for the server. `code`: only needed until the server knows this player as its owner.
    fn open(to: &Invite, password: &str, code: &str) -> Result<Remote, String> {
        let cfg = ClientConfig {
            name: String::new(),
            password: Some(password.to_string()).filter(|p| !p.is_empty()),
            me: own_key()?,
            server: to.server,
            desk: true,
            ..Default::default()
        };
        let admin = RemoteAdmin::connect(&to.address(), cfg, Some(code.trim()).filter(|c| !c.is_empty()))?;
        if let Some(d) = tmf_paths::shared_dir()
            && let Err(e) = Known::load(&d).learn(to, admin.server)
        {
            eprintln!("{e}");
        }
        Ok(Remote(admin))
    }
}

impl Link for Remote {
    fn call(&mut self, request: &Request) -> Result<Reply, String> {
        self.0.call(request)
    }

    fn upload(&mut self, _: &str, bytes: &[u8], step: &mut dyn FnMut(usize)) -> Result<Reply, String> {
        let answer = self.0.upload(bytes.to_vec());
        step(bytes.len());
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_form_can_be_started_as_it_is() {
        let f = Form::default();
        assert_eq!(f.finish().unwrap().password, Some(String::new()));
        assert_eq!(f.settings.game.modes, presets()[0].game.modes);
    }

    #[test]
    fn tracks_drawn_by_lot_suit_the_game() {
        let mut t = Tracks::of(crate::tracks::made_up(30));
        t.look_up();
        let kart = Form::default().settings.game;
        let laps = |p: &PathBuf| t.at(p).unwrap().is_circuit();
        let circuits = t.all_shown().filter(|t| t.is_circuit()).count();
        assert!(circuits >= LOT);
        for lot in [0, 1, 7, u64::MAX] {
            let o = by_lot(&t, &kart, lot);
            assert!(o.len() == 30 && o[..circuits].iter().all(laps) && !o[circuits..].iter().any(laps));
        }
        assert_ne!(by_lot(&t, &kart, 3), by_lot(&t, &kart, 99));
        assert!(!by_lot(&t, &Game::default(), 3)[..circuits].iter().all(laps), "a time attack takes any");
    }

    #[test]
    fn each_half_keeps_its_own_game() {
        let mut s = ServersState::new(true);
        let with_mods = s.form.settings.game.clone();
        assert!(!is_plain(&with_mods));
        s.set_edition(Edition::Mods);
        assert_eq!(s.form.settings.game, with_mods);
        s.set_edition(Edition::Original);
        assert!(is_plain(&s.form.settings.game) && s.form.settings.modes == Modes::default() && s.form.plain);
        (s.form.settings.name, s.form.settings.game.session) = ("Evening".into(), Mode::Rounds);
        s.set_edition(Edition::Mods);
        assert_eq!((&s.form.settings.game, s.form.settings.name.as_str()), (&with_mods, "Evening"));
        s.set_edition(Edition::Original);
        assert_eq!(s.form.settings.game.session, Mode::Rounds);
    }

    #[test]
    fn a_server_with_a_password_does_not_start_without_it() {
        let mut s = ServersState::new(true);
        s.chosen = vec![Chosen::default()];
        s.form.needs_password = true;
        s.start_now = true;
        s.poll();
        assert!(s.home.is_none() && s.message.as_ref().unwrap().1.contains("password") && !s.start_now);
        let kept = Kept { needs_password: true, start_with_launcher: true, ..Default::default() };
        assert_eq!(serde_json::from_str::<Kept>(&serde_json::to_string(&kept).unwrap()).unwrap(), kept);
        assert!(!serde_json::from_str::<Kept>("{}").unwrap().start_with_launcher, "off until it is asked for");
    }

    #[test]
    fn a_password_is_kept_replaced_or_removed() {
        let mut f = Form::of(Settings { has_password: true, ..Default::default() });
        assert_eq!(f.finish().unwrap().password, None);
        f.password = "x".into();
        assert_eq!(f.finish().unwrap().password.as_deref(), Some("x"));
        f.needs_password = false;
        assert_eq!(f.finish().unwrap().password.as_deref(), Some(""));
        let f = Form { needs_password: true, ..Form::default() };
        assert!(f.finish().is_err());
    }

    #[test]
    fn a_card_keeps_the_tracks() {
        let mut f = Form::default();
        f.settings.game.tracks = vec!["a".repeat(64)];
        f.settings.game.pick = tmf_mp::game::Pick::Listed;
        f.choose(&Game { points: vec![3, 1], ..Default::default() });
        assert_eq!((f.settings.game.tracks.len(), f.points.as_str()), (1, "3, 1"));
        f.points = "1, 2".into();
        assert!(f.finish().is_err());
    }

    #[test]
    fn ready_made_points_are_lists_for_the_server() {
        let mut f = Form::default();
        assert_eq!((f.point_rule(), f.finish().unwrap().game.point_table()[0]), (Some(PointRule::Auto), 15), "the first card has items");
        for r in [PointRule::Game, PointRule::Kart, PointRule::Auto] {
            f.set_points(r);
            assert_eq!(f.point_rule(), Some(r));
            assert_eq!(f.finish().unwrap().game.point_table(), r.table(true));
        }
        f.points = "9, 7".into();
        assert_eq!((f.point_rule(), f.finish().unwrap().game.points), (None, vec![9, 7]));
    }

    #[test]
    fn add_ons_go_in_any_combination() {
        for n in 0..1u8 << Modes::NAMES.len() {
            let mut f = Form::of(Settings { modes: Modes::default(), ..Default::default() });
            f.settings.game.session = tmf_mp::flow::Mode::Coop;
            for (i, m) in Modes::NAMES.iter().enumerate() {
                f.tick(m, n >> i & 1 == 1);
            }
            let sent = f.finish().unwrap();
            assert!(Modes::NAMES.iter().enumerate().all(|(i, m)| sent.game.modes.has(m) == (n >> i & 1 == 1)), "{n}");
        }
        let mut f = Form::default();
        f.settings.game.session = tmf_mp::flow::Mode::TimeAttack;
        f.tick("coop", true);
        assert!(f.finish().unwrap_err().contains("time attack"), "says why");
        f.settings.game.session = tmf_mp::flow::Mode::Cup;
        assert!(f.finish().unwrap_err().contains("points"));
    }

    #[test]
    fn a_template_fills_in_and_everything_can_be_changed_after_it() {
        let mut f = Form::default();
        let mut own = presets()[0].game.clone();
        own.options.collision.bounce = 60;
        f.choose(&own);
        assert_eq!(f.settings.game.options.collision.bounce, 60);
        f.tick("portal", true);
        f.tick("collision", false);
        f.settings.game.options.portal.distance = 100;
        f.toggle_item(Item::Oil);
        let g = f.finish().unwrap().game;
        assert_eq!((g.modes.items, g.modes.portal, g.modes.collision), (true, true, false));
        let o = g.race_options();
        assert_eq!((o.portal.distance, o.items.item_set().has(Item::Oil), o.items.item_set().iter().count()), (100, false, 7));
        assert_eq!(Form::of(f.finish().unwrap()).settings.game, f.settings.game);
    }

    #[test]
    fn the_last_item_stays() {
        let mut f = Form::default();
        ItemSet::USUAL.iter().for_each(|i| f.toggle_item(i));
        assert_eq!(f.items().iter().count(), 1);
        let left = f.items().iter().next().unwrap();
        ItemSet::USUAL.iter().filter(|i| *i != left).for_each(|i| f.toggle_item(i));
        assert_eq!(f.settings.game.items, None, "the usual ones are no list");
    }

    #[test]
    fn a_track_says_why_it_does_not_fit() {
        let gates = Chosen { course: Course::parse("opentmf-mode 1\ngate 0 0 90 0 8 4 1").unwrap(), ..Default::default() };
        let mut s = Settings::default();
        assert!(gates.needs().coop && gates.why_not(&s).is_some(), "not in a time attack");
        s.game.session = tmf_mp::flow::Mode::Coop;
        assert_eq!(gates.why_not(&s), None);
        s.modes.coop = false;
        assert!(gates.why_not(&s).is_some());
    }

    #[test]
    fn only_own_copies_are_removed() {
        assert!(is_copy("007-0123456789abcdef.Challenge.Gbx"));
        for n in ["My Track.Challenge.Gbx", "007-0123456789abcdeg.Challenge.Gbx", "007-0123456789abcdef", "", "ä07-0123456789abcdef.x"] {
            assert!(!is_copy(n), "{n}");
        }
    }

    #[test]
    fn the_name_cannot_leave_its_line() {
        assert!(server_toml("a\"b\\", 5, "").contains("name = \"a\\\"b\\\\\"\nport = 5\n"));
    }

    #[test]
    fn a_cup_goes_to_the_server_as_a_whole_or_not_at_all() {
        struct Fake(Vec<String>, Option<Game>);
        impl Link for Fake {
            fn call(&mut self, r: &Request) -> Result<Reply, String> {
                if let Request::Choose { game } = r {
                    self.1 = Some(game.clone());
                }
                Ok(Reply::Done)
            }
            fn upload(&mut self, name: &str, _: &[u8], _: &mut dyn FnMut(usize)) -> Result<Reply, String> {
                self.0.push(name.into());
                Ok(if name == "bad" { Reply::error(tmf_mp::admin::Refusal::Track, "no") } else { Reply::Done })
            }
        }
        let file = |n: &str| Ok((n.repeat(64), n.to_string(), vec![1]));
        let game = Game { session: Mode::Cup, races: 2, ..Default::default() };
        let mut l = Fake(Vec::new(), None);
        let (r, _) = send_cup(&mut l, ["b", "a"].map(file).into_iter(), game.clone()).unwrap();
        let sent = l.1.unwrap();
        assert_eq!((sent.pick, sent.tracks.clone(), sent.check()), (Pick::Listed, vec!["b".repeat(64), "a".repeat(64)], Ok(())));
        assert_eq!(r, Some(Request::Choose { game: sent }));
        for files in [vec![file("a"), Err("gone".into()), file("b")], vec![file("a"), file("bad"), file("b")]] {
            let mut l = Fake(Vec::new(), None);
            let (_, reply) = send_cup(&mut l, files.into_iter(), game.clone()).unwrap();
            assert!(matches!(reply, Reply::Error { .. }) && l.1.is_none() && !l.0.contains(&"b".to_string()));
        }
    }

    /// A player without a car: loads what it is told, and finishes after the times given.
    struct Driver {
        link: tmf_mp::udp::ClientHandle,
        /// By race; `None` gives up.
        times: [Option<u32>; 4],
        finish: Option<(Instant, u32)>,
        me: Option<u8>,
        starts: Vec<Option<(u8, u8)>>,
        results: Vec<tmf_mp::flow::RaceResult>,
        over: bool,
    }

    impl Driver {
        fn new(name: &str, port: u16, times: [Option<u32>; 4]) -> Driver {
            let cfg = ClientConfig { name: name.into(), password: None, me: Identity::new(), ..Default::default() };
            let link = tmf_mp::udp::ClientHandle::connect(&format!("127.0.0.1:{port}"), cfg).unwrap();
            Driver { link, times, finish: None, me: None, starts: Vec::new(), results: Vec::new(), over: false }
        }

        fn step(&mut self) {
            use tmf_mp::client::ClientEvent as E;
            use tmf_mp::msg::ToServer;
            while let Some(e) = self.link.poll() {
                match e {
                    E::Connected(j) => self.me = Some(j.player),
                    E::Track(t) => self.link.send(ToServer::Ready { round_of: t.round_of, digest: t.digest() }),
                    E::Go { round, go_ms, place } => {
                        let time = self.times[self.starts.len()];
                        self.starts.push(place);
                        self.link.send(ToServer::RunStart { run: self.starts.len() as u16, start_ms: go_ms });
                        match time {
                            Some(t) => self.finish = Some((self.link.instant_of(go_ms + u64::from(t)).unwrap(), t)),
                            None => self.link.send(ToServer::GiveUp { round }),
                        }
                    }
                    E::Result(r) => self.results.push(r),
                    E::Phase(p) => self.over = p.phase == tmf_mp::flow::Phase::MatchOver,
                    E::Rejected { time_ms, .. } => panic!("{time_ms} ms does not count"),
                    E::Closed(r) => panic!("closed: {r:?}"),
                    _ => {}
                }
            }
            if let Some((_, time_ms)) = self.finish.take_if(|(at, _)| Instant::now() >= *at) {
                self.link.send(ToServer::Finish { run: self.starts.len() as u16, time_ms });
            }
        }
    }

    /// `TMF_DATA_DIR` names an empty folder; the server's program lies in the target folder.
    #[test]
    #[ignore = "needs the installed game and opentmf-server"]
    fn a_real_server_plays_a_whole_cup() {
        let name = format!("{SERVER_EXE}{}", std::env::consts::EXE_SUFFIX);
        let exe = std::env::current_exe().unwrap().ancestors().map(|d| d.join(&name)).find(|p| p.is_file()).expect("opentmf-server is not built");
        let dir = tmf_paths::shared_dir().unwrap().join("server-test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut cups = Cups::new(None, Folders { game: tmf_paths::campaigns_dir(), ..Default::default() });
        cups.refresh(&Tracks::default());
        let read = |i: usize| Cups::read(&cups.list[i]);
        let (first, second) = (read(0).0, read(1).0);
        assert_eq!((first.len(), second.len()), (4, 4));
        let mut form = Form::default();
        // The tracks have up to 60 laps.
        set_game(&mut form.settings.game, first.len(), Some(1));
        let mut h = Home::start(&dir, &exe, &form.finish().unwrap(), 23697, &first).unwrap();
        let wait = |h: &mut Home, done: &dyn Fn(&Connection) -> bool| {
            let start = Instant::now();
            while !done(&h.connection) {
                assert!(!h.poll() && h.connection.error.is_none() && start.elapsed() < Duration::from_secs(60), "{:?} {:?}", h.connection.error, h.lines);
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait(&mut h, &|c| c.tracks.len() == 4 && c.played.is_some());
        h.connection.played = None;
        h.connection.play_cup(second.clone(), form.settings.game.clone());
        wait(&mut h, &|c| c.played.is_some() && !c.is_busy());
        let (played, tracks) = (h.connection.played.clone().unwrap(), h.connection.tracks.clone());
        let titles: Vec<&str> = played.tracks.iter().map(|id| tracks.iter().find(|t| t.sha256 == *id).unwrap().title.as_str()).collect();
        assert_eq!(titles, second.iter().map(|t| t.title.as_str()).collect::<Vec<_>>());
        assert_eq!(tracks.len(), 8);

        // Two players drive all four races of it, with items. The server takes no time below half of the author's.
        assert!(played.modes.items && played.points.is_empty());
        let mut all = [Driver::new("Ada", 23697, [Some(60_000), Some(60_300), None, Some(60_000)]), Driver::new("Bob", 23697, [Some(60_300), Some(60_000), Some(60_000), Some(60_300)])];
        let end = Instant::now() + Duration::from_secs(600);
        let mut started = false;
        while !all.iter().all(|d| d.over) {
            assert!(!h.poll() && h.connection.error.is_none() && Instant::now() < end, "{:?} {:?}", h.connection.error, h.lines);
            all[0].step();
            // The second one comes after the first.
            if all[0].me.is_some() {
                all[1].step();
            }
            if !started && all.iter().all(|d| d.me.is_some()) {
                h.connection.ask(Request::Start);
                started = true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let (ada, bob) = (all[0].me.unwrap(), all[1].me.unwrap());
        // First by who came first, then the last of the race before in front.
        assert_eq!(all[0].starts, [0, 1, 0, 0].map(|p| Some((p, 2))));
        assert_eq!(all[1].starts, [1, 0, 1, 1].map(|p| Some((p, 2))));
        let mut table = tmf_mp::cup::Table::default();
        let mut totals = Vec::new();
        for (n, r) in all[1].results.iter().enumerate() {
            println!("race {}: Ada starts {:?}, Bob {:?}; {:?}", r.round, all[0].starts[n], all[1].starts[n], r.rows);
            assert_eq!(usize::from(r.round), n + 1);
            table.enter(&r.rows);
            totals.push((table.total(ada), table.total(bob)));
        }
        assert_eq!(totals, [(15, 12), (27, 27), (27, 42), (42, 54)]);
        assert_eq!(table.standings(), [bob, ada]);
        assert_eq!(all[0].results, all[1].results);
        println!("table: Ada {}, Bob {}", table.total(ada), table.total(bob));
        h.finish();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cup_has_a_race_for_every_track_of_the_order() {
        let mut s = ServersState::new(true);
        s.chosen = ["a", "b", "c"].map(|t| Chosen { path: t.into(), ..Default::default() }).to_vec();
        let races = |s: &ServersState| s.form.settings.game.races;
        set_game(&mut s.form.settings.game, 3, Some(5));
        s.remove(0);
        assert_eq!(races(&s), 3, "no cup is open");
        s.cups.open = Some(Open::default());
        s.keep_cup();
        assert_eq!((races(&s), s.form.settings.game.laps), (2, None));
        s.toggle(Path::new("c"));
        assert_eq!((races(&s), s.chosen.len()), (1, 1));
        s.form.settings.game.races = 7;
        s.toggle(Path::new("b"));
        assert_eq!((races(&s), s.chosen.len()), (7, 0), "a number of one's own stays");
        s.form.choose(&Game::default());
        s.keep_cup();
        assert_eq!(s.form.settings.game.session, Mode::TimeAttack, "the template decides how it is played");
    }

    #[test]
    fn replies_reach_the_page() {
        struct Fake(u32);
        impl Link for Fake {
            fn call(&mut self, r: &Request) -> Result<Reply, String> {
                self.0 += 1;
                match r {
                    Request::Status => Ok(Reply::Status(Status { name: "Test".into(), ..Default::default() })),
                    Request::Next => Err("gone".into()),
                    _ => Ok(Reply::Done),
                }
            }
            fn upload(&mut self, _: &str, _: &[u8], _: &mut dyn FnMut(usize)) -> Result<Reply, String> {
                Ok(Reply::Done)
            }
        }
        let mut c = Connection::new(Box::new(Fake(0)));
        c.ask(Request::Next);
        let t = Instant::now();
        while !c.ended && t.elapsed() < Duration::from_secs(5) {
            c.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!((c.status.unwrap().name.as_str(), c.error.as_deref()), ("Test", Some("gone")));
    }
}
