//! `server.toml`, the files next to it, and the track list.

use crate::web::WebConfig;
use serde::Deserialize;
use std::io::Write;
use std::net::{IpAddr, UdpSocket};
use std::path::{Path, PathBuf};
use tmf_mp::admin::{Person, PlayerNames, Scan, Settings, Store};
use tmf_mp::game::Choice;
use tmf_mp::records::Records;
use tmf_mp::secure::Id;
use tmf_mp::server::ServerConfig;
use tmf_mp::track::{self, Track};
use tmf_mp::{DEFAULT_PORT, MAX_PLAYERS, identity, listing, udp};
use toml_edit::{DocumentMut, Item, Table, Value};

pub const EXAMPLE: &str = include_str!("../server.example.toml");
const KEY_FILE: &str = "server.key";
const PEOPLE_FILE: &str = "people.json";
const RECORDS_FILE: &str = "records.json";
/// Below the folder of the tracks: what an admin took off the list. Never read.
const REMOVED: &str = "removed";
/// Folders below the one of the tracks.
const DEPTH: u32 = 4;

/// What only the machine's owner sets, in the file; everything else is [`Settings`] and can be changed while it runs.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Machine {
    /// Empty: every address of this computer.
    pub address: String,
    pub port: u16,
    pub max_players_per_address: usize,
    pub tracks_folder: PathBuf,
    pub tracks: Vec<String>,
    pub updates_per_second: u8,
    pub packs: PathBuf,
    pub log_addresses: bool,
    pub owner: String,
    /// The public list for [`Settings::public`], "name#key"; empty: the usual one.
    pub list: String,
    pub web: WebConfig,
}

/// Keys of [`Machine`] in the file.
const MACHINE: [&str; 11] = ["address", "port", "max_players_per_address", "tracks_folder", "tracks", "updates_per_second", "packs", "log_addresses", "owner", "list", "web"];

impl Default for Machine {
    fn default() -> Self {
        Machine {
            address: String::new(),
            port: DEFAULT_PORT,
            max_players_per_address: 8,
            tracks_folder: "tracks".into(),
            tracks: Vec::new(),
            updates_per_second: 30,
            packs: PathBuf::new(),
            log_addresses: false,
            owner: String::new(),
            list: String::new(),
            web: WebConfig::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub machine: Machine,
    pub settings: Settings,
}

impl Default for Config {
    fn default() -> Self {
        // Nobody may be there to choose.
        let mut settings = Settings { choice: Choice::Vote, ..Default::default() };
        // Programs before 0.5 cannot read settings that name them.
        (settings.modes.football, settings.modes.machines) = (false, false);
        Config { machine: Machine::default(), settings }
    }
}

/// What is wrong and where, without the line itself: there may be the password in it, and errors go to a log.
fn complaint(text: &str, at: Option<std::ops::Range<usize>>, message: &str) -> String {
    match at.and_then(|r| text.get(..r.start)) {
        Some(before) => format!("line {}: {message}", before.matches('\n').count() + 1),
        None => message.to_string(),
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, String> {
        let mut all: toml::Table = toml::from_str(text).map_err(|e: toml::de::Error| complaint(text, e.span(), e.message()))?;
        // The message about a wrong type would name the value.
        if all.get("password").is_some_and(|p| !p.is_str()) {
            return Err("password: must be a text in quotes".into());
        }
        let mut own = toml::Table::new();
        for k in MACHINE {
            own.extend(all.remove(k).map(|v| (k.to_string(), v)));
        }
        if all.contains_key("has_password") {
            return Err("has_password: unknown".into());
        }
        let (choice_missing, modes_missing) = (!all.contains_key("choice"), !all.contains_key("modes"));
        let m: Machine = own.try_into().map_err(|e: toml::de::Error| complaint("", None, e.message()))?;
        let mut settings: Settings = all.try_into().map_err(|e: toml::de::Error| complaint("", None, e.message()))?;
        if choice_missing {
            settings.choice = Config::default().settings.choice;
        }
        if modes_missing {
            settings.modes = Config::default().settings.modes;
        }
        settings.password = settings.password.filter(|p| !p.is_empty());
        settings.check()?;
        let range = |name: &str, v: usize, lo: usize, hi: usize| if (lo..=hi).contains(&v) { Ok(()) } else { Err(format!("{name}: {v} is not between {lo} and {hi}")) };
        if !m.address.is_empty() && m.address.parse::<IpAddr>().is_err() {
            return Err("address: not an IP address".into());
        }
        range("port", usize::from(m.port), 1, 65535)?;
        range("max_players_per_address", m.max_players_per_address, 1, MAX_PLAYERS)?;
        range("updates_per_second", usize::from(m.updates_per_second), 10, 60)?;
        m.web.check()?;
        if !m.owner.is_empty() && Id::parse(&m.owner).is_none() {
            return Err("owner: not an id of a player".into());
        }
        listing::parse_list(&m.list).map_err(|e| format!("list: {e}"))?;
        Ok(Config { machine: m, settings })
    }

    /// Lines nobody understands: a typing mistake, or from a newer version.
    pub fn unknown(&self) -> Option<String> {
        let all: Vec<&str> = self.settings.other.keys().map(String::as_str).collect();
        (!all.is_empty()).then(|| all.join(", "))
    }

    /// The file and the folder its relative paths belong to.
    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut c = Config::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(dir) = path.parent() {
            let m = &mut c.machine;
            m.tracks_folder = dir.join(&m.tracks_folder);
            for f in [&mut m.web.certificate, &mut m.web.key].into_iter().filter(|f| !f.as_os_str().is_empty()) {
                *f = dir.join(&*f);
            }
        }
        Ok(c)
    }

    pub fn sockets(&self) -> Result<Vec<UdpSocket>, String> {
        let m = &self.machine;
        let open = match m.address.parse::<IpAddr>() {
            Ok(a) => UdpSocket::bind((a, m.port)).map(|s| vec![s]),
            Err(_) => udp::bind(m.port),
        };
        open.map_err(|e| format!("UDP port {}: {e}", m.port))
    }

    /// `path`: of `server.toml`; the server's key and its list of people are next to it.
    pub fn server(&self, path: &Path) -> Result<ServerConfig, String> {
        Ok(ServerConfig {
            settings: self.settings.clone(),
            me: identity::load_or_create(&path.with_file_name(KEY_FILE))?,
            owner: Id::parse(&self.machine.owner),
            people: load(&path.with_file_name(PEOPLE_FILE))?,
            records: load::<Records>(&path.with_file_name(RECORDS_FILE))?,
            per_address: self.machine.max_players_per_address,
            state_hz: self.machine.updates_per_second,
            port: self.machine.port,
            list: listing::parse_list(if self.machine.list.trim().is_empty() { listing::DEFAULT_LIST } else { &self.machine.list })?,
            ..Default::default()
        })
    }
}

/// A list that is there but cannot be read is an error: starting without it would let banned players in, or write over
/// the records.
fn load<T: Default + serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", path.display())),
    }
}

/// Whole or not at all.
fn replace(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy());
    let part = path.with_extension("part");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    // There may be a password in it.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&part).map_err(fail)?;
    f.write_all(bytes).and_then(|()| f.sync_all()).map_err(fail)?;
    drop(f);
    if let Ok(m) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&part, m.permissions());
    }
    std::fs::rename(&part, path).map_err(fail)
}

/// Writes what differs, so that comments and the order of the file stay.
fn merge(old: &mut Table, new: &Table) {
    let gone: Vec<String> = old.iter().map(|(k, _)| k.to_string()).filter(|k| !new.contains_key(k)).collect();
    for k in gone {
        old.remove(&k);
    }
    for (k, v) in new {
        match (old.get_mut(k), v) {
            (Some(Item::Table(o)), Item::Table(n)) => merge(o, n),
            // The writer puts inner tables in one line; the file may give them lines and comments of their own.
            (Some(Item::Table(o)), Item::Value(Value::InlineTable(n))) => merge(o, &n.clone().into_table()),
            (Some(Item::Value(o)), Item::Value(n)) => {
                if o.to_string().trim() != n.to_string().trim() {
                    let around = o.decor().clone();
                    *o = n.clone();
                    *o.decor_mut() = around;
                }
            }
            _ => {
                old.insert(k, v.clone());
            }
        }
    }
}

fn document(text: &str) -> Result<DocumentMut, String> {
    text.parse().map_err(|e: toml_edit::TomlError| complaint(text, e.span(), e.message()))
}

fn with_settings(text: &str, s: &Settings) -> Result<String, String> {
    let mut doc = document(text)?;
    let mut new = toml_edit::ser::to_document(s).map_err(|e| e.to_string())?;
    new.remove("has_password");
    // Left out when they are as usual; then an older line in the file would stay.
    new["public"] = toml_edit::value(s.public);
    new["comment"] = toml_edit::value(s.comment.as_str());
    let names = match s.player_names {
        PlayerNames::Nobody => "nobody",
        PlayerNames::Lan => "lan",
        PlayerNames::Everybody => "everybody",
    };
    new["player_names"] = toml_edit::value(names);
    // Left out while they are on; then an older line in the file would stay.
    new["chat"] = toml_edit::value(s.chat);
    new["ballots"] = toml_edit::value(s.ballots);
    // The same while they are 0.
    new["start_min_players"] = toml_edit::value(i64::from(s.start_min_players));
    new["longest_race_minutes"] = toml_edit::value(i64::from(s.longest_race_minutes));
    new["idle_minutes"] = toml_edit::value(i64::from(s.idle_minutes));
    let panels = toml_edit::ser::to_document(&s.panels).map_err(|e| e.to_string())?;
    new["panels"] = Item::Table(panels.as_table().clone());
    if s.password.is_none() {
        new["password"] = toml_edit::value("");
    }
    // Tables in the way the example has them, not in one line.
    for k in ["sessions", "modes", "game"] {
        if let Some(Ok(t)) = new.remove(k).map(Item::into_table) {
            new.insert(k, Item::Table(t));
        }
    }
    // Not understood, so taken from the file and from nowhere else.
    s.other.keys().for_each(|k| drop(new.remove(k)));
    for k in MACHINE.into_iter().chain(s.other.keys().map(String::as_str)) {
        new.extend(doc.get(k).map(|v| (k, v.clone())));
    }
    merge(doc.as_table_mut(), new.as_table());
    Ok(doc.to_string())
}

fn with_tracks(text: &str, uids: &[String]) -> Result<String, String> {
    let mut doc = document(text)?;
    doc["tracks"] = toml_edit::value(uids.iter().map(String::as_str).collect::<toml_edit::Array>());
    Ok(doc.to_string())
}

/// `server.toml` and what lies next to it.
pub struct Files {
    config: PathBuf,
    tracks: PathBuf,
    /// `false`: the launcher tells it with every start, and it stays out of the file.
    keep_password: bool,
}

impl Files {
    pub fn new(config: &Path, c: &Config, keep_password: bool) -> Files {
        Files { config: config.to_path_buf(), tracks: c.machine.tracks_folder.clone(), keep_password }
    }

    /// Checked before it is written: the server has to start with it again.
    fn change(&self, make: impl FnOnce(&str) -> Result<String, String>) -> Result<(), String> {
        let text = std::fs::read_to_string(&self.config).map_err(|e| e.to_string())?;
        let new = make(&text)?;
        Config::parse(&new)?;
        replace(&self.config, new.as_bytes())
    }

    fn listed(&self) -> Result<Vec<String>, String> {
        let text = std::fs::read_to_string(&self.config).map_err(|e| e.to_string())?;
        Ok(Config::parse(&text)?.machine.tracks)
    }
}

impl Store for Files {
    fn save_settings(&mut self, s: &Settings) -> Result<(), String> {
        let password = s.password.clone().filter(|_| self.keep_password);
        self.change(|t| with_settings(t, &Settings { password, ..s.clone() }))
    }

    fn save_people(&mut self, people: &[Person]) -> Result<(), String> {
        replace(&self.config.with_file_name(PEOPLE_FILE), &serde_json::to_vec_pretty(people).map_err(|e| e.to_string())?)
    }

    fn save_records(&mut self, records: &Records) -> Result<(), String> {
        replace(&self.config.with_file_name(RECORDS_FILE), &serde_json::to_vec(records).map_err(|e| e.to_string())?)
    }

    fn add_track(&mut self, track: &Track, bytes: &[u8]) -> Result<Track, String> {
        let path = self.tracks.join(track.file_name());
        replace(&path, bytes)?;
        let mut uids = self.listed()?;
        // An empty list means all.
        if !uids.is_empty() && !uids.contains(&track.uid) {
            uids.push(track.uid.clone());
            if let Err(e) = self.change(|t| with_tracks(t, &uids)) {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        }
        Ok(Track { path, ..track.clone() })
    }

    /// Put aside, not deleted: it may be the only copy.
    fn remove_track(&mut self, track: &Track) -> Result<(), String> {
        let name = track.path.file_name().filter(|_| track.path.starts_with(&self.tracks)).ok_or("the file is not in the folder of the tracks")?;
        let mut uids = self.listed()?;
        if uids.contains(&track.uid) {
            uids.retain(|u| *u != track.uid);
            self.change(|t| with_tracks(t, &uids))?;
        }
        let aside = self.tracks.join(REMOVED);
        std::fs::create_dir_all(&aside).and_then(|()| std::fs::rename(&track.path, aside.join(name))).map_err(|e| e.to_string())
    }

    fn save_order(&mut self, tracks: &[Track]) -> Result<(), String> {
        let uids: Vec<String> = tracks.iter().map(|t| t.uid.clone()).collect();
        self.change(|t| with_tracks(t, &uids))
    }

    fn scan(&self) -> Option<Scan> {
        let folder = self.tracks.clone();
        Some(Box::new(move || scan(&folder)))
    }

    fn save_found(&mut self, tracks: &[Track]) -> Result<(), String> {
        // An empty list means all.
        if self.listed()?.is_empty() { Ok(()) } else { self.save_order(tracks) }
    }
}

fn files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let kind = e.file_type()?;
        if kind.is_dir() && depth > 0 && !(depth == DEPTH && e.file_name() == REMOVED) {
            files(&e.path(), depth - 1, out)?;
        } else if !kind.is_dir() && track::is_track(&e.path()) {
            out.push(e.path());
        }
    }
    Ok(())
}

/// All tracks below `dir` by path, and what is wrong with the files left out.
pub fn scan(dir: &Path) -> Result<(Vec<Track>, Vec<String>), String> {
    let mut found = Vec::new();
    files(dir, DEPTH, &mut found).map_err(|e| format!("{}: {e}", dir.display()))?;
    found.sort();
    let (mut tracks, mut notes) = (Vec::new(), Vec::new());
    for f in found {
        match Track::read(&f) {
            Ok(t) => tracks.push(t),
            Err(e) => notes.push(e),
        }
    }
    Ok((tracks, notes))
}

/// The tracks to play, in the order of `uids`, and the UIDs without a file. Without any track the server waits in the
/// lobby until an admin brings one.
pub fn choose(all: Vec<Track>, uids: &[String]) -> (Vec<Track>, Vec<String>) {
    if uids.is_empty() {
        return (all, Vec::new());
    }
    let (found, missing): (Vec<_>, Vec<_>) = uids.iter().map(|u| all.iter().find(|t| t.uid == *u).cloned().ok_or_else(|| u.clone())).partition(Result::is_ok);
    (found.into_iter().flatten().collect(), missing.into_iter().filter_map(Result::err).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_never_show_the_password() {
        for text in ["name = \"x\"\npassword = \"secret99\nport = 1", "password = 12345678", "password = [\"secret99\"]", "password = \"secret99\" port = 1", "port = \"x\"\npassword = \"secret99\""] {
            let e = Config::parse(text).err().unwrap();
            assert!(!e.contains("secret99") && !e.contains("12345678"), "{e}");
        }
        assert!(Config::parse("name = \"x\"\nport = = 1").err().unwrap().starts_with("line 2: "));
    }
    use tmf_mp::flow::Mode;
    use tmf_mp::game::presets;
    use tmf_rules::match_rules::TrackInfo;

    fn track(uid: &str, path: &Path) -> Track {
        let info = TrackInfo { is_lap_race: false, nb_laps: 0, author_time_ms: 0 };
        Track { uid: uid.into(), sha256: tmf_mp::crypto::sha256(uid.as_bytes()), title: uid.into(), info, size: 3, path: path.into(), ..Track::none() }
    }

    #[test]
    fn the_example_shows_the_defaults() {
        assert_eq!(Config::parse(EXAMPLE), Ok(Config::default()));
        assert_eq!(Config::parse(""), Ok(Config::default()));
    }

    /// The settings the guide for a public server starts from.
    #[test]
    fn the_kart_cup_of_the_guide_is_what_it_says() {
        let c = Config::parse(include_str!("../../../scripts/server/kart-cup.toml")).unwrap();
        let (m, s) = (&c.machine, &c.settings);
        assert_eq!((c.unknown(), m.web.enabled, m.list.as_str(), m.log_addresses), (None, false, "", false));
        assert_eq!((s.choice, s.game.session, s.game.races, s.game.modes.items), (Choice::Rotation, Mode::Cup, 4, true));
        assert_eq!((s.start_min_players, s.start_after_seconds, s.start_when_ready), (1, 15, 0));
        assert!(s.public && !s.share_tracks && s.longest_race_minutes > 0 && s.idle_minutes == 3 && s.password.is_none() && !s.track3d);
    }

    #[test]
    fn the_football_of_the_guide_is_what_it_says() {
        let c = Config::parse(include_str!("../../../scripts/server/football.toml")).unwrap();
        let (m, s) = (&c.machine, &c.settings);
        assert_eq!((c.unknown(), m.port, m.web.enabled, m.list.as_str(), m.log_addresses), (None, 23601, false, "", false));
        assert_eq!((s.choice, s.game.session, s.game.modes.football, s.game.options.football.arena), (Choice::Rotation, Mode::TimeAttack, true, 0));
        assert_eq!((s.game.options.football.minutes, s.start_min_players, s.idle_minutes, s.few_places()), (5, 0, 3, None));
        assert!(s.public && s.share_tracks && s.longest_race_minutes > 0 && s.password.is_none() && !s.track3d);
    }

    #[test]
    fn the_portals_co_op_of_the_guide_is_what_it_says() {
        let c = Config::parse(include_str!("../../../scripts/server/portal-coop.toml")).unwrap();
        let (m, s) = (&c.machine, &c.settings);
        assert_eq!((c.unknown(), m.port, m.web.enabled, m.list.as_str(), m.log_addresses), (None, 23602, false, "", false));
        assert_eq!((m.owner.is_empty(), s.password.is_none(), s.public, s.share_tracks), (true, true, true, true));
        assert_eq!((s.choice, s.game.session, s.max_players), (Choice::Rotation, Mode::Coop, 4));
        assert!(s.modes.portal && s.modes.coop && s.modes.machines && s.sessions.coop);
        assert_eq!((s.game.options.coop.help_after, s.start_min_players, s.ballots), (0, 2, true));
    }

    #[test]
    fn mistakes_are_named() {
        for bad in ["address = \"localhost\"", "port = 0", "port = 70000", "[game]\nsession = \"laps\"", "max_players = 33", "updates_per_second = 5", "has_password = true", "owner = \"me\"", "[game]\nsession = \"cup\"\n[sessions]\ncup = false"] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(Config::parse("prot = 5\nname = \"x\"").unwrap().unknown().as_deref(), Some("prot"));
        let c = Config::parse("password = \"x\"\n[game]\nsession = \"rounds\"\npoints_limit = 30").unwrap().settings;
        assert_eq!((c.game.session, c.password.as_deref(), c.game.points_limit), (Mode::Rounds, Some("x"), 30));
    }

    #[test]
    fn changed_settings_keep_the_rest_of_the_file() {
        let mut s = Config::default().settings;
        let same = with_settings(EXAMPLE, &s).unwrap();
        assert_eq!(same, EXAMPLE.replace("\r\n", "\n"));
        s.name = "Kart \"1\"".into();
        s.password = Some("x".into());
        (s.comment, s.player_names) = ("$f00Welcome".into(), PlayerNames::Nobody);
        (s.start_min_players, s.longest_race_minutes, s.idle_minutes) = (2, 15, 3);
        s.panels = tmf_mp::admin::Panels { live: true, own: true, welcome_text: "Hi\n$f00Have fun".into(), ..Default::default() };
        s.game = presets()[0].game.clone();
        s.game.tracks = vec!["ab".repeat(32)];
        s.game.laps = Some(3);
        s.presets = vec![presets()[1].clone()];
        let text = with_settings(&EXAMPLE.replace("port = 23600", "port = 4000 # mine"), &s).unwrap();
        assert!(text.contains("port = 4000 # mine") && text.contains("# File only: UDP."));
        let c = Config::parse(&text).unwrap();
        assert_eq!((c.settings, c.machine.port), (s, 4000));
        // Back again.
        let text = with_settings(&text, &Config::default().settings).unwrap();
        assert_eq!(Config::parse(&text).unwrap().settings, Config::default().settings);
    }

    #[test]
    fn what_a_newer_version_wrote_stays_in_the_file() {
        let file = "weather = \"rain\" # new\nchat = false\n[season]\nmonth = 5\n";
        let mut s = Config::parse(file).unwrap().settings;
        assert!(!s.chat && s.other.len() == 2);
        s.chat = true;
        s.other.insert("owner".into(), "somebody".into());
        let text = with_settings(file, &s).unwrap();
        assert!(text.contains("weather = \"rain\" # new") && text.contains("[season]\nmonth = 5"), "{text}");
        assert!(text.contains("chat = true") && !text.contains("owner"), "{text}");
        assert!(Config::parse(&text).unwrap().settings.chat);
    }

    #[test]
    fn the_files_of_a_server_change_whole() {
        let dir = std::env::temp_dir().join(format!("opentmf-server-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("tracks")).unwrap();
        let config = dir.join("server.toml");
        std::fs::write(&config, "# mine\nmax_players = 5\n").unwrap();
        let c = Config::load(&config).unwrap();
        let mut f = Files::new(&config, &c, false);
        f.save_settings(&Settings { password: Some("secret".into()), max_players: 5, ..c.settings.clone() }).unwrap();
        assert!(!std::fs::read_to_string(&config).unwrap().contains("secret"));
        let me = c.server(&config).unwrap().me.id();
        assert_eq!(c.server(&config).unwrap().me.id(), me, "the key stays");
        let a = f.add_track(&track("a", Path::new("")), b"abc").unwrap();
        assert!(a.path.starts_with(dir.join("tracks")) && std::fs::read(&a.path).unwrap() == b"abc");
        f.save_order(&[track("b", Path::new("")), a.clone()]).unwrap();
        assert_eq!(f.listed().unwrap(), ["b", "a"]);
        f.remove_track(&a).unwrap();
        assert!(!a.path.exists() && f.listed().unwrap() == ["b"]);
        assert!(f.remove_track(&track("x", &config)).is_err(), "only from the folder of the tracks");
        let p = Person { name: "Ada".into(), ..Default::default() };
        f.save_people(std::slice::from_ref(&p)).unwrap();
        assert_eq!(c.server(&config).unwrap().people, [p]);
        let mut r = Records::default();
        assert_eq!(c.server(&config).unwrap().records, r);
        r.add("ab", tmf_mp::records::Record { id: "k".into(), name: "Ada".into(), time_ms: 5000 });
        f.save_records(&r).unwrap();
        assert_eq!(c.server(&config).unwrap().records, r);
        assert!(std::fs::read_to_string(&config).unwrap().starts_with("# mine\nmax_players = 5"));
        std::fs::write(dir.join(PEOPLE_FILE), "{").unwrap();
        assert!(c.server(&config).is_err(), "bans are not forgotten silently");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tracks_follow_the_list() {
        let t = |u: &str| track(u, Path::new(u));
        let uids = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let order = |l: &[&str]| choose(vec![t("a"), t("b")], &uids(l)).0.into_iter().map(|t| t.uid).collect::<Vec<_>>();
        assert_eq!(order(&[]), ["a", "b"]);
        assert_eq!(order(&["b", "a", "b"]), ["b", "a", "b"]);
        assert_eq!(choose(vec![t("a")], &uids(&["c", "a"])).1, ["c"]);
        assert!(choose(Vec::new(), &[]).0.is_empty(), "an empty folder is no mistake");
    }
}
