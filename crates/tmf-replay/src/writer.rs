//! Writes `.Replay.Gbx` files from live runs.
//!
//! Layout mirrors files written by TmForever 2.11.26 (see `file.rs`, `NOTIZEN.md`). Chunk meanings
//! come from comparing ~1800 game replays and the game's ghost chunk handler; chunks whose meaning
//! is unknown are written with the values the game writes.

use std::io::Write as _;

use tmf_physics::sandbox::FvInputEvent;
use tmf_physics_sys as sys;

use crate::file::{CLASS_GHOST, CLASS_REPLAY, CLASS_VEHICLE_CAR, INPUT_TIME_BASE_MS, MapInfo, collection_name};
use crate::gbx::{Container, FACADE, FormatError, HeaderChunk, Id, IdWriter, Ident, Result, Writer, err};
use crate::ghost::GhostTick;
use crate::mod_run::ModNote;

/// Name and version of this tool, written into every replay we produce.
pub const TOOL_NAME: &str = "tmnf-rust";
pub const TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Ghost sample period used by the game.
pub const SAMPLE_PERIOD_MS: u32 = 100;

/// Format version of the game the files are laid out like (header XML `exever`). Who wrote the
/// file is in the input chunk (exe version field, `tmnf-rust.<version>`); the header XML has
/// exactly the game's elements and attributes (all 8440 game replays of the corpus share one
/// shape), so no `<tool>` element there.
pub const GAME_EXE_VERSION: &str = "2.11.26";

/// Ghost format version (chunk 0x03092014); the game only re-validates ghosts of its own version.
const GHOST_VERSION: u32 = 7;

/// Avatar the game writes for a profile without one.
pub const DEFAULT_AVATAR: &str = r"Skins\Avatars\Flags\other.dds";

#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    /// May contain format codes (`$o$f00Name`).
    pub nickname: String,
    pub login: String,
    /// Car skin as the profile stores it, relative to the user folder or `GameData`
    /// (`Skins\Vehicles\StadiumCar\GER.zip`); empty = default skin.
    pub skin: String,
    /// Horn sound file (`Skins\Horns\hornC3.wav`); empty = none (TMNF profiles have none).
    pub horn: String,
    /// Avatar image (`Skins\Avatars\Flags\GER.dds`).
    pub avatar: String,
    /// Ghost light trail colour (r, g, b).
    pub trail_color: [f32; 3],
}

impl Default for Player {
    fn default() -> Self {
        let login = std::env::var("USERNAME").unwrap_or_else(|_| "player".into());
        Player {
            nickname: login.clone(),
            login,
            skin: String::new(),
            horn: String::new(),
            avatar: DEFAULT_AVATAR.into(),
            trail_color: [1.0, 0.0, 0.0],
        }
    }
}

impl Player {
    /// The player of a game replay: names from the header, skin, horn, avatar and trail colour
    /// from the ghost.
    pub fn from_replay(file: &crate::file::ReplayFile, info: &crate::file::ReplayInfo) -> Player {
        let g = &file.ghost;
        let find = |part: &str| {
            g.skins.iter().find(|p| p.to_ascii_lowercase().contains(part)).cloned().unwrap_or_default()
        };
        let trail = g.raw_chunk(0x0309_2009).filter(|p| p.len() == 12).map(|p| {
            std::array::from_fn(|i| f32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap()))
        });
        Player {
            nickname: info.nickname.clone(),
            login: info.login.clone(),
            skin: find(r"\vehicles\"),
            horn: find(r"\horns\"),
            avatar: if g.avatar.is_empty() { DEFAULT_AVATAR.into() } else { g.avatar.clone() },
            trail_color: trail.unwrap_or([1.0, 0.0, 0.0]),
        }
    }
}

/// Origin tag written into the input stream tail (chunk 0x03092019).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReplayOrigin {
    /// Identify this client (`tmnf-rust.<pkg_version>`). Default until TMX verification is settled.
    #[default]
    Client,
    /// Write the original game's origin tag (`TmForever.2.11.26`). Exe checksum stays 0.
    TmForever,
    /// Custom origin string written verbatim into the chunk 0x03092019 tail.
    Custom(String),
}

impl ReplayOrigin {
    /// Serialized string written right after the input event list in chunk 0x03092019.
    pub fn tag(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Client => std::borrow::Cow::Owned(format!("{TOOL_NAME}.{TOOL_VERSION}")),
            Self::TmForever => std::borrow::Cow::Owned(format!("TmForever.{GAME_EXE_VERSION}")),
            Self::Custom(s) => std::borrow::Cow::Borrowed(s.as_str()),
        }
    }
}

/// Race context stored with the inputs (tail of chunk 0x03092019). The game files also carry the
/// recording program's version and checksum there; by default we write our own name and checksum 0
/// instead of claiming to be the original (`origin` can switch the tag to `TmForever.2.11.26`,
/// keeping checksum 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteOptions {
    /// Origin identifier written into chunk 0x03092019 (default: [`ReplayOrigin::Client`]).
    pub origin: ReplayOrigin,
    /// 10 in all game files seen.
    pub os_kind: u32,
    /// 3 in most game files, 2 on some machines (meaning unknown).
    pub cpu_kind: u32,
    /// Laps of the race (`<laps>` of the race settings).
    pub laps: u32,
    /// `<ct>` of the race settings: 1 for campaign tracks, 3 for tracks played from a file (most
    /// files); other values (7, 9, 12, 14, 16) occur in online/other modes.
    pub context: u32,
}

impl Default for WriteOptions {
    fn default() -> Self {
        WriteOptions {
            origin: ReplayOrigin::Client,
            os_kind: 10,
            cpu_kind: 3,
            laps: 1,
            context: 3,
        }
    }
}

/// Everything needed to write one run.
#[derive(Clone, Debug)]
pub struct RunData {
    /// Complete Challenge.Gbx file of the track.
    pub challenge: Vec<u8>,
    pub map: MapInfo,
    pub vehicle: Ident,
    pub player: Player,
    /// Input timeline in race time (as `ForeverSimulation::inputs()` returns it).
    pub events: Vec<FvInputEvent>,
    pub finish_ms: Option<u32>,
    /// Race time of the last simulated tick (= finish time for finished runs).
    pub end_ms: u32,
    /// Race time per checkpoint including the finish.
    pub checkpoints: Vec<u32>,
    pub respawns: u32,
    pub stunt_score: u32,
    /// State every [`SAMPLE_PERIOD_MS`], starting at race time 0; like the game's, may continue
    /// past the finish (up to [`crate::recorder::POST_FINISH_MS`]).
    pub samples: Vec<GhostTick>,
}

/// Default vehicle for a map environment (collection name), matching original StarTrack replays.
pub fn default_vehicle(collection: &str) -> Ident {
    let car = match collection {
        "Alpine" | "Snow" => "SnowCar",
        "Speed" | "Desert" => "American",
        "Rally" => "Rally",
        "Island" => "SportCar",
        "Coast" => "CoastCar",
        "Bay" => "BayCar",
        _ => "StadiumCar",
    };
    Ident { id: Id::Name(car.into()), collection: Id::Name("Vehicles".into()), author: Id::Name("Nadeo".into()) }
}

pub fn write_replay(run: &RunData) -> Result<Vec<u8>> {
    write_replay_with(run, &WriteOptions::default())
}

pub fn write_replay_with(run: &RunData, opts: &WriteOptions) -> Result<Vec<u8>> {
    write_replay_with_checkpoint_stunts(run, &[], opts)
}

pub fn write_replay_with_checkpoint_stunts(
    run: &RunData,
    checkpoint_stunts: &[u32],
    opts: &WriteOptions,
) -> Result<Vec<u8>> {
    write_file(std::slice::from_ref(run), checkpoint_stunts, opts, None)
}

/// The replay of a race with game modes, one run per player (see [`crate::mod_run`]). It never carries a time, a
/// checkpoint or an input, whatever `runs` says: nobody can take it for a valid run.
pub fn write_mod_replay(runs: &[RunData], note: &ModNote, record: &[u8]) -> Result<Vec<u8>> {
    if runs.is_empty() || runs.iter().any(|r| r.samples.is_empty()) {
        return err("nothing was driven");
    }
    let strip = |r: &RunData| RunData {
        events: Vec::new(),
        finish_ms: None,
        end_ms: 0,
        checkpoints: Vec::new(),
        respawns: 0,
        stunt_score: 0,
        ..r.clone()
    };
    let runs: Vec<RunData> = runs.iter().map(strip).collect();
    write_file(&runs, &[], &WriteOptions::default(), Some((note, &crate::mod_run::pack(record)?)))
}

fn write_file(runs: &[RunData], checkpoint_stunts: &[u32], opts: &WriteOptions, modes: Option<(&ModNote, &[u8])>) -> Result<Vec<u8>> {
    let container = Container {
        version: 6,
        format: *b"BUCR",
        class_id: CLASS_REPLAY,
        header_chunks: vec![
            HeaderChunk { id: 0x0309_3000, heavy: false, data: header_info(&runs[0]) },
            HeaderChunk { id: 0x0309_3001, heavy: true, data: header_xml(&runs[0], modes.map(|(n, _)| n)) },
        ],
        num_nodes: 1 + runs.len() as u32,
        body: body(runs, checkpoint_stunts, opts, modes.map(|(_, b)| b))?,
    };
    container.write()
}

fn header_nickname(nick: &str) -> std::borrow::Cow<'_, str> {
    if !nick.is_ascii() && !nick.starts_with('\u{feff}') {
        std::borrow::Cow::Owned(format!("\u{feff}{nick}"))
    } else {
        std::borrow::Cow::Borrowed(nick)
    }
}

fn inputs_duration_ms(run: &RunData) -> u32 {
    run.finish_ms.unwrap_or(run.end_ms)
}

fn header_info(run: &RunData) -> Vec<u8> {
    let mut w = Writer::new();
    let mut ids = IdWriter::default();
    w.u32(7);
    // Original replays flag map UIDs (and non-Nadeo authors) with bit 31, built-in names with bit 30.
    ids.write_flagged(&mut w, &run.map.ident.id, 0x8000_0000);
    ids.write(&mut w, &Id::Name(collection_name(&run.map.ident.collection)));
    let author_flag = match &run.map.ident.author {
        Id::Name(s) if s == "Nadeo" => 0x4000_0000,
        _ => 0x8000_0000,
    };
    ids.write_flagged(&mut w, &run.map.ident.author, author_flag);
    w.u32(run.finish_ms.unwrap_or(u32::MAX));
    w.string(&header_nickname(&run.player.nickname));
    w.string(&run.player.login);
    w.out
}

pub(crate) fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

fn header_xml(run: &RunData, modes: Option<&ModNote>) -> Vec<u8> {
    // Matches the original's header user-data and best-ghost-time fields.
    let input_dur = inputs_duration_ms(run);
    let best = match run.finish_ms {
        _ if modes.is_some() => -1,
        Some(t) => t as i32,
        None if input_dur != 0 => input_dur as i32,
        None => if run.samples.is_empty() { -1 } else { (run.samples.len() as i32).saturating_mul(SAMPLE_PERIOD_MS as i32) },
    };
    let validable = u8::from(input_dur != 0);
    let xml = format!(
        r#"<header type="replay" version="TMr.7" exever="{GAME_EXE_VERSION}"><challenge uid="{}"/><times best="{best}" respawns="{}" stuntscore="{}" validable="{validable}"/>{}</header>"#,
        xml_escape(run.map.uid()),
        run.respawns as i32,
        run.stunt_score,
        modes.map(ModNote::to_xml).unwrap_or_default()
    );
    let mut w = Writer::new();
    w.string(&xml);
    w.out
}

fn body(runs: &[RunData], checkpoint_stunts: &[u32], opts: &WriteOptions, modes: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut w = Writer::new();
    w.u32(0x0309_3002);
    w.u32(runs[0].challenge.len() as u32);
    w.bytes(&runs[0].challenge);
    w.skippable(0x0309_3007, &u32::MAX.to_le_bytes());

    w.u32(0x0309_3014);
    w.u32(10);
    w.u32(runs.len() as u32);
    let mut ids = IdWriter::default();
    for (i, run) in runs.iter().enumerate() {
        w.u32(i as u32 + 1);
        w.u32(CLASS_GHOST);
        ghost(run, checkpoint_stunts, opts, &mut ids, &mut w)?;
        w.u32(FACADE);
    }
    w.u32(0);
    w.u32(0);

    w.u32(0x0309_3015);
    w.u32(u32::MAX);
    if let Some(m) = modes {
        w.skippable(crate::mod_run::CHUNK, m);
    }
    w.u32(FACADE);
    Ok(w.out)
}

fn ghost(
    run: &RunData,
    checkpoint_stunts: &[u32],
    opts: &WriteOptions,
    ids: &mut IdWriter,
    w: &mut Writer,
) -> Result<()> {
    let samples = samples_chunk(&run.samples)?;
    w.u32(0x0303_F005);
    w.u32(samples.0);
    w.u32(samples.1.len() as u32);
    w.bytes(&samples.1);

    let nat = |v: Option<u32>| v.unwrap_or(u32::MAX).to_le_bytes();
    w.skippable(0x0309_2005, &nat(run.finish_ms));
    w.skippable(0x0309_2008, &run.respawns.to_le_bytes());
    let mut color = Writer::new();
    for c in run.player.trail_color {
        color.f32(c);
    }
    w.skippable(0x0309_2009, &color.out);
    w.skippable(0x0309_200A, &run.stunt_score.to_le_bytes());
    let mut cps = Writer::new();
    cps.u32(run.checkpoints.len() as u32);
    for (i, &t) in run.checkpoints.iter().enumerate() {
        cps.u32(t);
        cps.u32(checkpoint_stunts.get(i).copied().unwrap_or(0));
    }
    w.skippable(0x0309_200B, &cps.out);
    w.u32(0x0309_200C);
    w.u32(0);
    w.u32(0x0309_200E);
    // The game writes this first id with flag bit 31 instead of 30.
    ids.write_flagged(w, &Id::Name(ghost_uid(run)), 0x8000_0000);
    w.u32(0x0309_200F);
    w.string(&run.player.login);
    w.u32(0x0309_2010);
    ids.write(w, &Id::Empty);
    // u32 + 128-bit security key (HMAC-MD5 with a key inside the game, used for online record
    // validation; not checked when a replay is loaded). Without a key the game writes random
    // bytes; we write zeros, i.e. "no key".
    w.u32(0x0309_2012);
    w.bytes(&[0u8; 20]);
    w.skippable(0x0309_2013, &[0u8; 8]);
    w.skippable(0x0309_2014, &GHOST_VERSION.to_le_bytes());
    w.u32(0x0309_2015);
    // Game headers carry a byte order mark in the nickname; the ghost chunk never does.
    ids.write(w, &Id::Name(run.player.nickname.trim_start_matches('\u{feff}').to_string()));
    w.skippable(0x0309_2017, &skin_chunk(&run.player));
    w.u32(0x0309_2018);
    run.vehicle.write(ids, w);
    inputs_chunk(run, opts, ids, w)
}

/// Chunk 0x03092017: `list<FileRef>` (skin, then the horn if any), nickname, avatar. FileRef
/// version 2: u8 version, path, locator URL (only after a non-empty path).
fn skin_chunk(p: &Player) -> Vec<u8> {
    let mut w = Writer::new();
    let horn = (!p.horn.is_empty()).then_some(p.horn.as_str());
    let refs: Vec<&str> = std::iter::once(p.skin.as_str()).chain(horn).collect();
    w.u32(refs.len() as u32);
    for path in refs {
        w.u8(2);
        w.string(path);
        if !path.is_empty() {
            w.string("");
        }
    }
    w.string(&header_nickname(&p.nickname));
    w.string(if p.avatar.is_empty() { DEFAULT_AVATAR } else { &p.avatar });
    w.out
}

/// Pseudo-random 27-character ghost id (the game uses a base64-like UID here).
fn ghost_uid(run: &RunData) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-";
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in run.map.uid().bytes().chain(nanos.to_le_bytes()).chain(run.events.len().to_le_bytes()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    (0..27)
        .map(|_| {
            h ^= h << 13;
            h ^= h >> 7;
            h ^= h << 17;
            ALPHABET[(h % 64) as usize] as char
        })
        .collect()
}

/// Horn presses are no FV action (`DecodeInputAction` maps "Horn" to Unmapped); the recorder keeps them apart and
/// writes them under this id. Game files: 1 at key down, 0 at key up, listed before "Respawn" (e.g. `Gast_D13-Race`).
pub const ACTION_HORN: u8 = 0xF0;

const ACTION_NAMES: [(u8, &str); 10] = [
    (sys::FV_ACTION_FINISH_LINE, "_FakeFinishLine"),
    (sys::FV_ACTION_STEER, "Steer"),
    (sys::FV_ACTION_ACCELERATE, "Accelerate"),
    (sys::FV_ACTION_BRAKE, "Brake"),
    (sys::FV_ACTION_GAS, "Gas"),
    (sys::FV_ACTION_STEER_LEFT, "SteerLeft"),
    (sys::FV_ACTION_STEER_RIGHT, "SteerRight"),
    (ACTION_HORN, "Horn"),
    (sys::FV_ACTION_RESPAWN, "Respawn"),
    (sys::FV_ACTION_RACE_RUNNING, "_FakeIsRaceRunning"),
];

/// Events as written: race-time inputs up to the end of the run, plus the finish marker.
pub fn file_events(run: &RunData) -> Vec<FvInputEvent> {
    let mut events: Vec<FvInputEvent> = run
        .events
        .iter()
        .filter(|e| e.time_ms <= run.end_ms as i32 && e.action != sys::FV_ACTION_FINISH_LINE)
        .copied()
        .collect();
    if let Some(f) = run.finish_ms {
        events.push(FvInputEvent {
            time_ms: f as i32,
            action: sys::FV_ACTION_FINISH_LINE,
            kind: sys::FV_VALUE_SWITCH,
            switch_state: sys::FV_SWITCH_PRESSED,
            reserved: 0,
            analog: 0,
        });
    }
    events.sort_by_key(|e| e.time_ms);
    events
}

fn inputs_chunk(run: &RunData, opts: &WriteOptions, ids: &mut IdWriter, w: &mut Writer) -> Result<()> {
    let events = file_events(run);
    let used: Vec<(u8, &str)> =
        ACTION_NAMES.iter().copied().filter(|(a, _)| events.iter().any(|e| e.action == *a)).collect();
    let duration = inputs_duration_ms(run);
    w.u32(0x0309_2019);
    w.u32(duration);
    if duration == 0 {
        return Ok(());
    }
    w.u32(0);
    w.u32(used.len() as u32);
    for (_, name) in &used {
        ids.write(w, &Id::Name((*name).into()));
    }
    w.u32(events.len() as u32);
    w.u32(0);
    for e in &events {
        let index = used
            .iter()
            .position(|(a, _)| *a == e.action)
            .ok_or_else(|| FormatError(format!("unknown input action {}", e.action)))?;
        let time = i64::from(e.time_ms) + i64::from(INPUT_TIME_BASE_MS);
        let time = u32::try_from(time).map_err(|_| FormatError(format!("input time {} out of range", e.time_ms)))?;
        let value = match e.kind {
            sys::FV_VALUE_ANALOG => {
                if !(-0x80_0000..0x80_0000).contains(&e.analog) {
                    return err(format!("analog value {} outside 24 bits", e.analog));
                }
                (e.analog.wrapping_neg() as u32) & 0x00FF_FFFF
            }
            sys::FV_VALUE_SWITCH => match e.switch_state {
                sys::FV_SWITCH_RELEASED => 0,
                sys::FV_SWITCH_PRESSED => 1,
                _ => 2,
            },
            _ => 0,
        };
        w.u32(time);
        w.u8(index as u8);
        w.u32(value);
    }
    w.string(&opts.origin.tag());
    w.u32(0);
    w.u32(opts.os_kind);
    w.u32(opts.cpu_kind);
    w.string(&format!("<id>Unassigned</id><laps>{}</laps><ct>{}</ct>", opts.laps.max(1), opts.context));
    w.u32(0);
    Ok(())
}

/// Returns (uncompressed size, zlib data) of the ghost sample archive.
fn samples_chunk(samples: &[GhostTick]) -> Result<(u32, Vec<u8>)> {
    let mut a = Writer::new();
    a.u32(CLASS_VEHICLE_CAR);
    a.u32(1);
    a.u32(0);
    a.u32(SAMPLE_PERIOD_MS);
    a.u32(9);
    let encoded: Vec<u8> = samples.iter().flat_map(crate::samples::encode).collect();
    a.u32(encoded.len() as u32);
    a.bytes(&encoded);
    a.u32(samples.len() as u32);
    a.u32(0);
    a.u32(if samples.is_empty() { 0 } else { crate::samples::SAMPLE_SIZE as u32 });
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(&a.out).map_err(|e| FormatError(format!("zlib: {e}")))?;
    let data = z.finish().map_err(|e| FormatError(format!("zlib: {e}")))?;
    Ok((a.out.len() as u32, data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file::ReplayFile;

    fn run(samples: usize, finish: Option<u32>) -> RunData {
        let map = MapInfo {
            ident: Ident { id: Id::Name("uid".into()), collection: Id::Name("Stadium".into()), author: Id::Name("a".into()) },
            name: "m".into(),
        };
        RunData {
            challenge: vec![1, 2, 3, 4],
            map,
            vehicle: default_vehicle("Stadium"),
            player: Player { nickname: "n".into(), login: "l".into(), ..Player::default() },
            events: Vec::new(),
            finish_ms: finish,
            end_ms: finish.unwrap_or(0),
            checkpoints: vec![1000],
            respawns: 0,
            stunt_score: 0,
            samples: vec![GhostTick::default(); samples],
        }
    }

    #[test]
    fn written_samples_read_back_for_any_count() {
        for n in 0..40 {
            for finish in [None, Some(1000)] {
                let bytes = write_replay(&run(n, finish)).unwrap();
                let c = Container::parse(&bytes).unwrap();
                let back = c.body.windows(4).count();
                assert!(back > 0);
                let file = ReplayFile::parse(&bytes).unwrap_or_else(|e| panic!("{n} samples, finish {finish:?}: {e}"));
                assert_eq!(file.ghost.samples.as_ref().map_or(0, |s| s.count()), n);
            }
        }
    }

    #[test]
    fn default_vehicle_matches_original_environments() {
        let cases = [
            ("Stadium", "StadiumCar"),
            ("Speed", "American"),
            ("Desert", "American"),
            ("Island", "SportCar"),
            ("Rally", "Rally"),
            ("Alpine", "SnowCar"),
            ("Snow", "SnowCar"),
            ("Bay", "BayCar"),
            ("Coast", "CoastCar"),
        ];
        for (env, car) in cases {
            let v = default_vehicle(env);
            assert_eq!(v.id, Id::Name(car.into()), "env {env}");
            assert_eq!(v.collection, Id::Name("Vehicles".into()));
            assert_eq!(v.author, Id::Name("Nadeo".into()));
        }
    }

    #[test]
    fn origin_switch_changes_only_input_tail_tag() {
        let data = run(3, Some(1000));
        let client = write_replay_with(&data, &WriteOptions::default()).unwrap();
        let tmforever = write_replay_with(
            &data,
            &WriteOptions { origin: ReplayOrigin::TmForever, ..WriteOptions::default() },
        )
        .unwrap();
        let f_client = ReplayFile::parse(&client).unwrap();
        let f_orig = ReplayFile::parse(&tmforever).unwrap();
        assert_eq!(f_client.ghost.inputs.as_ref().unwrap().tail_string_a, format!("{TOOL_NAME}.{TOOL_VERSION}"));
        assert_eq!(f_orig.ghost.inputs.as_ref().unwrap().tail_string_a, format!("TmForever.{GAME_EXE_VERSION}"));
        assert_eq!(f_client.ghost.inputs.as_ref().unwrap().tail_bytes[..4], [0; 4]);
        assert_eq!(f_orig.ghost.inputs.as_ref().unwrap().tail_bytes[..4], [0; 4]);
    }

    #[test]
    fn dnf_and_empty_inputs_set_validable_and_best_like_game() {
        let mut r = run(25, None);
        r.end_ms = 0;
        let bytes = write_replay(&r).unwrap();
        let parsed = ReplayFile::parse(&bytes).unwrap();
        let xml = parsed.xml.unwrap();
        assert!(xml.contains(r#"best="2500""#), "{xml}");
        assert!(xml.contains(r#"validable="0""#), "{xml}");

        r.end_ms = 3450;
        let bytes2 = write_replay(&r).unwrap();
        let parsed2 = ReplayFile::parse(&bytes2).unwrap();
        let xml2 = parsed2.xml.unwrap();
        assert!(xml2.contains(r#"best="3450""#), "{xml2}");
        assert!(xml2.contains(r#"validable="1""#), "{xml2}");

        let empty = run(0, None);
        let bytes3 = write_replay(&empty).unwrap();
        let parsed3 = ReplayFile::parse(&bytes3).unwrap();
        let xml3 = parsed3.xml.unwrap();
        assert!(xml3.contains(r#"best="-1""#), "{xml3}");
        assert!(xml3.contains(r#"validable="0""#), "{xml3}");
    }

    #[test]
    fn writes_stunt_score_and_per_checkpoint_stunts() {
        let mut r = run(25, Some(2500));
        r.checkpoints = vec![1000, 1800, 2500];
        r.stunt_score = 54;
        let bytes = write_replay_with_checkpoint_stunts(&r, &[0, 21, 54], &WriteOptions::default()).unwrap();
        let parsed = ReplayFile::parse(&bytes).unwrap();
        let xml = parsed.xml.unwrap();
        assert!(xml.contains(r#"stuntscore="54""#), "{xml}");
        assert_eq!(parsed.ghost.stunt_score, Some(54));
        assert_eq!(parsed.ghost.checkpoints, vec![(1000, 0), (1800, 21), (2500, 54)]);
    }

    #[test]
    fn horn_presses_are_written_as_their_own_action() {
        let mut r = run(1, Some(1000));
        let ev = |time_ms, action, switch_state| FvInputEvent {
            time_ms,
            action,
            kind: sys::FV_VALUE_SWITCH,
            switch_state,
            reserved: 0,
            analog: 0,
        };
        r.events = vec![
            ev(0, sys::FV_ACTION_ACCELERATE, sys::FV_SWITCH_PRESSED),
            ev(400, ACTION_HORN, sys::FV_SWITCH_PRESSED),
            ev(550, ACTION_HORN, sys::FV_SWITCH_RELEASED),
        ];
        let parsed = ReplayFile::parse(&write_replay(&r).unwrap()).unwrap();
        let inputs = parsed.ghost.inputs.unwrap();
        assert_eq!(inputs.actions, ["_FakeFinishLine", "Accelerate", "Horn"]);
        assert_eq!(inputs.horn_presses(), [400]);
    }

    #[test]
    fn non_ascii_nickname_gets_bom_in_headers_only() {
        let mut r = run(1, Some(1000));
        r.player.nickname = "$fffSmörg".into();
        let bytes = write_replay(&r).unwrap();
        let parsed = ReplayFile::parse(&bytes).unwrap();
        assert_eq!(parsed.info.unwrap().nickname, "\u{feff}$fffSmörg");
        assert_eq!(parsed.ghost.nickname, "$fffSmörg");
        let skin = parsed.ghost.raw_chunk(0x0309_2017).unwrap();
        let expected_bom = "\u{feff}$fffSmörg".as_bytes();
        assert!(skin.windows(expected_bom.len()).any(|w| w == expected_bom));
    }
}
