//! `play_map_file`, `return_to_menu`, `save_replay`, `set_map_comments`, `actions_allowed` (spec 6.12, 6.12a). A call is checked against
//! the game state of the frame when it is made, then queued; the client carries the queue out at the end of the
//! frame ([`take`]). The result says "queued" or why not.

use crate::abi::*;
use crate::{host, lock, log_line, on_main, plugin_of, str_of, Plugin, PERM_GAME_CONTROL};
use std::ffi::{c_char, CStr};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const ERR_BUSY: i32 = -6;
pub const ERR_WRONG_MAP: i32 = -7;
pub const OK_GHOST_AT_RESTART: i32 = 1;

pub const PLAY_ADD_GHOST: u32 = 0x01;
pub const PLAY_AGAINST: u32 = 0x02;

/// Ghosts a race may carry besides the personal one (spec 6.12: more → `ERR_FAILED`).
pub const MAX_GHOSTS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Track,
    Replay,
}

/// What the client reads from a file's header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileInfo {
    pub kind: FileKind,
    /// The map's UID (of the embedded map for a replay).
    pub map_uid: String,
    /// "Stadium", "Island", "Bay", "Coast", "Desert"/"Speed", "Rally", "Snow"/"Alpine"; "" = unknown.
    pub environment: String,
}

pub type Inspector = fn(&Path) -> Option<FileInfo>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Play {
    Track,
    /// A replay to watch.
    Watch,
    /// The replay's map, driven against its ghost.
    Against,
    /// The replay's ghost joins the running solo race: now (`at_restart` false, the run has not begun) or from the
    /// next start. A running run is never restarted.
    AddGhost { at_restart: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Play { plugin: String, path: PathBuf, play: Play },
    ReturnToMenu { plugin: String },
    SaveReplay { plugin: String, name: String },
    SetMapComments { plugin: String, comments: String },
}

#[derive(Default)]
struct State {
    inspector: Option<Inspector>,
    roots: Vec<PathBuf>,
    queue: Vec<Command>,
    /// Plugin (tag) whose ghost was taken in this frame.
    ghost_from: Option<u64>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(Mutex::default)
}

/// The client's header reader (main thread, called inside `play_map_file`).
pub fn set_inspector(f: Inspector) {
    lock(state()).inspector = Some(f);
}

/// Folders `play_map_file` may read besides the plugin's own data folder: the player's track and replay folders,
/// our download folder and our own replays (spec 6.12a).
pub fn set_roots(roots: Vec<PathBuf>) {
    lock(state()).roots = roots;
}

/// Commands queued since the last call, in call order. Main thread, end of the frame.
pub fn take() -> Vec<Command> {
    let mut st = lock(state());
    st.ghost_from = None;
    std::mem::take(&mut st.queue)
}

/// The plugin added a ghost in this frame: its message about it answers the player's click and is not held back
/// until the run is over.
pub(crate) fn answers_ghost(tag: u64) -> bool {
    lock(state()).ghost_from == Some(tag)
}

// ------------------------------------------------------------------------------------------------ paths ----------

/// `.` and `..` resolved without touching the disk (a path that leaves a root through `..` stays outside).
fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

fn inside(p: &Path, roots: &[PathBuf]) -> bool {
    let key = |p: &Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    let k = key(p);
    roots.iter().any(|r| {
        let rk = key(r);
        let rk = rk.trim_end_matches('/');
        !rk.is_empty() && (k == rk || k.starts_with(&format!("{rk}/")))
    })
}

/// `Ok(path)` to load, or the refusal (spec 6.12a: outside the allowed folders `PERMISSION`, missing `INVALID_ARG`).
pub fn check_path(path: &str, roots: &[PathBuf]) -> Result<PathBuf, OtmfResult> {
    if path.trim().is_empty() {
        return Err(ERR_INVALID_ARG);
    }
    let p = clean(&std::path::absolute(Path::new(path)).map_err(|_| ERR_INVALID_ARG)?);
    if !inside(&p, roots) {
        return Err(ERR_PERMISSION);
    }
    let canon = std::fs::canonicalize(&p).map_err(|_| ERR_INVALID_ARG)?;
    let canon_roots: Vec<PathBuf> = roots.iter().filter_map(|r| std::fs::canonicalize(r).ok()).collect();
    if !inside(&canon, &canon_roots) {
        return Err(ERR_PERMISSION); // a link out of the folder
    }
    if !canon.is_file() || std::fs::File::open(&canon).is_err() {
        return Err(ERR_INVALID_ARG);
    }
    Ok(p)
}

/// Bit of `OtmfGameInfo.environments` for an environment name.
pub fn environment_bit(env: &str) -> Option<u32> {
    Some(match env.to_ascii_lowercase().as_str() {
        "stadium" => 0,
        "island" => 1,
        "bay" => 2,
        "coast" => 3,
        "desert" | "speed" => 4,
        "rally" => 5,
        "snow" | "alpine" => 6,
        _ => return None,
    })
}

// ------------------------------------------------------------------------------------------------ the rules ------

/// The game as `play_map_file` sees it.
#[derive(Clone, Debug, Default)]
pub struct Situation {
    pub state: u32,
    pub play_mode: u32,
    pub map_uid: String,
    /// The current run has begun (the countdown is over or the car was released).
    pub run_started: bool,
    /// Ghosts the race has besides the personal one, queued ones included.
    pub ghosts: usize,
    /// A load or leave is already queued this frame.
    pub pending: bool,
}

fn multi(s: &Situation) -> bool {
    s.play_mode == MODE_HOT_SEAT || s.play_mode == MODE_SPLIT_SCREEN
}

/// The table of spec 6.12 for a checked file.
pub fn decide_play(s: &Situation, file: &FileInfo, flags: u32) -> Result<Play, OtmfResult> {
    let add = flags & PLAY_ADD_GHOST != 0;
    let against = flags & PLAY_AGAINST != 0;
    if add && against {
        return Err(ERR_INVALID_ARG);
    }
    if (add || against) && file.kind != FileKind::Replay {
        return Err(ERR_INVALID_ARG);
    }
    let load = match (file.kind, against) {
        (FileKind::Track, _) => Play::Track,
        (FileKind::Replay, true) => Play::Against,
        (FileKind::Replay, false) => Play::Watch,
    };
    let same_map = !s.map_uid.is_empty() && s.map_uid == file.map_uid;
    match s.state {
        STATE_LOADING => Err(ERR_BUSY),
        STATE_EDITOR => Err(ERR_WRONG_STATE),
        _ if s.pending => Err(ERR_BUSY),
        STATE_MAIN_MENU | STATE_REPLAY if add => Err(ERR_WRONG_STATE),
        STATE_MAIN_MENU | STATE_REPLAY => Ok(load),
        STATE_END_RACE | STATE_SOLO_RACE if add && multi(s) => Err(ERR_NOT_SUPPORTED),
        STATE_END_RACE | STATE_SOLO_RACE if add && !same_map => Err(ERR_WRONG_MAP),
        STATE_END_RACE | STATE_SOLO_RACE if add && s.ghosts >= MAX_GHOSTS => Err(ERR_FAILED),
        STATE_END_RACE if add => Ok(Play::AddGhost { at_restart: true }),
        STATE_SOLO_RACE if add => Ok(Play::AddGhost { at_restart: s.run_started }),
        STATE_END_RACE if multi(s) => Err(ERR_WRONG_STATE),
        STATE_END_RACE => Ok(load),
        _ => Err(ERR_WRONG_STATE),
    }
}

/// The table of spec 6.12a for `return_to_menu`: `Ok(true)` = queue a leave, `Ok(false)` = nothing to do.
pub fn decide_return(s: &Situation) -> Result<bool, OtmfResult> {
    match s.state {
        STATE_LOADING => Err(ERR_BUSY),
        STATE_EDITOR => Err(ERR_WRONG_STATE),
        STATE_MAIN_MENU => Ok(false),
        _ if s.pending => Err(ERR_BUSY),
        STATE_SOLO_RACE | STATE_END_RACE if multi(s) => Err(ERR_WRONG_STATE),
        STATE_SOLO_RACE | STATE_END_RACE | STATE_REPLAY => Ok(true),
        _ => Err(ERR_WRONG_STATE),
    }
}

/// `set_map_comments`: only for the map open in the editor (the painter and the replay editor have none).
pub fn decide_comments(state: u32, map_open: bool) -> Result<(), OtmfResult> {
    match state {
        STATE_LOADING => Err(ERR_BUSY),
        STATE_EDITOR if map_open => Ok(()),
        _ => Err(ERR_WRONG_STATE),
    }
}

/// `save_replay` names: a file name without extension or path parts.
pub fn valid_replay_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && n.len() <= 200 && n != "." && n != ".." && !n.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

// ------------------------------------------------------------------------------------------------ host calls -----

fn caller(h: Handle) -> Result<&'static Plugin, OtmfResult> {
    let p = plugin_of(h).ok_or(ERR_INVALID_ARG)?;
    if !p.has(PERM_GAME_CONTROL) {
        return Err(ERR_PERMISSION);
    }
    if !on_main() {
        return Err(ERR_WRONG_THREAD);
    }
    Ok(p)
}

fn situation() -> Situation {
    let g = lock(&host().game);
    let map_uid = g
        .map
        .as_ref()
        // SAFETY: the map's own NUL-terminated string.
        .map(|m| unsafe { CStr::from_ptr(m.info.uid) }.to_string_lossy().into_owned())
        .unwrap_or_default();
    let queue = &lock(state()).queue;
    let added = queue.iter().filter(|c| matches!(c, Command::Play { play: Play::AddGhost { .. }, .. })).count();
    Situation {
        state: g.view.state,
        play_mode: g.view.play_mode,
        map_uid,
        run_started: g.view.run_started,
        ghosts: g.view.ghosts.iter().filter(|x| x.flags & GHOST_PERSONAL == 0).count() + added,
        pending: queue.iter().any(|c| matches!(c, Command::ReturnToMenu { .. } | Command::Play { play: Play::Track | Play::Watch | Play::Against, .. })),
    }
}

pub(crate) unsafe fn play_map_file(h: Handle, path: *const c_char, flags: u32) -> OtmfResult {
    let p = match caller(h) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let s = situation();
    // State-only refusals first: the file is not looked at while loading or in the editor.
    match s.state {
        STATE_LOADING => return ERR_BUSY,
        STATE_EDITOR => return ERR_WRONG_STATE,
        _ => {}
    }
    // SAFETY: the plugin's NUL-terminated string.
    let raw = unsafe { str_of(path) };
    let (inspector, mut roots) = {
        let st = lock(state());
        (st.inspector, st.roots.clone())
    };
    roots.push(crate::plugins_dir().join("data").join(&p.m.id));
    let file = match check_path(raw, &roots) {
        Ok(f) => f,
        Err(e) => {
            log_line(LOG_WARN, &p.m.id, &format!("play_map_file {raw}: refused ({})", result_name(e)));
            return e;
        }
    };
    let Some(info) = inspector.and_then(|f| f(&file)) else {
        log_line(LOG_WARN, &p.m.id, &format!("play_map_file {raw}: not a readable track or replay"));
        return ERR_INVALID_ARG;
    };
    if let Some(bit) = environment_bit(&info.environment) {
        if host().cfg.environments & (1 << bit) == 0 {
            log_line(LOG_WARN, &p.m.id, &format!("play_map_file {raw}: environment {} is not in this install", info.environment));
            return ERR_NOT_SUPPORTED;
        }
    }
    match decide_play(&s, &info, flags) {
        Ok(play) => {
            log_line(LOG_INFO, &p.m.id, &format!("play_map_file {raw} ({play:?}): queued"));
            let mut st = lock(state());
            st.queue.push(Command::Play { plugin: p.m.id.clone(), path: file, play });
            if matches!(play, Play::AddGhost { .. }) {
                st.ghost_from = Some(p.tag);
            }
            drop(st);
            if matches!(play, Play::AddGhost { at_restart: true }) { OK_GHOST_AT_RESTART } else { OK }
        }
        Err(e) => {
            log_line(LOG_INFO, &p.m.id, &format!("play_map_file {raw}: {} in game state {}", result_name(e), s.state));
            e
        }
    }
}

pub(crate) unsafe fn return_to_menu(h: Handle) -> OtmfResult {
    let p = match caller(h) {
        Ok(p) => p,
        Err(e) => return e,
    };
    match decide_return(&situation()) {
        Ok(true) => {
            log_line(LOG_INFO, &p.m.id, "return_to_menu: queued");
            lock(state()).queue.push(Command::ReturnToMenu { plugin: p.m.id.clone() });
            OK
        }
        Ok(false) => OK,
        Err(e) => e,
    }
}

pub(crate) unsafe fn save_replay(h: Handle, name: *const c_char) -> OtmfResult {
    let p = match caller(h) {
        Ok(p) => p,
        Err(e) => return e,
    };
    // SAFETY: the plugin's NUL-terminated string.
    let name = unsafe { str_of(name) }.trim().to_string();
    if !valid_replay_name(&name) {
        return ERR_INVALID_ARG;
    }
    let s = situation();
    if s.state != STATE_END_RACE || multi(&s) {
        return ERR_WRONG_STATE;
    }
    log_line(LOG_INFO, &p.m.id, &format!("save_replay \"{name}\": queued"));
    lock(state()).queue.push(Command::SaveReplay { plugin: p.m.id.clone(), name });
    OK
}

pub(crate) unsafe fn set_map_comments(h: Handle, comments: *const c_char) -> OtmfResult {
    let p = match caller(h) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if comments.is_null() {
        return ERR_INVALID_ARG;
    }
    // SAFETY: the plugin's NUL-terminated string.
    let Ok(text) = unsafe { CStr::from_ptr(comments) }.to_str() else { return ERR_INVALID_ARG };
    let (now, map_open) = {
        let g = lock(&host().game);
        (g.view.state, g.map.is_some())
    };
    if let Err(e) = decide_comments(now, map_open) {
        return e;
    }
    log_line(LOG_INFO, &p.m.id, "set_map_comments: queued");
    lock(state()).queue.push(Command::SetMapComments { plugin: p.m.id.clone(), comments: text.to_string() });
    OK
}

/// 1 while the plugin may use the control functions at all (permission granted, not a hot seat or split screen).
pub(crate) fn actions_allowed(h: Handle) -> i32 {
    let Some(p) = plugin_of(h) else { return 0 };
    if !p.has(PERM_GAME_CONTROL) {
        return 0;
    }
    let mode = lock(&host().game).view.play_mode;
    i32::from(mode != MODE_HOT_SEAT && mode != MODE_SPLIT_SCREEN)
}

fn result_name(r: OtmfResult) -> &'static str {
    match r {
        OK => "OK",
        OK_GHOST_AT_RESTART => "OK_GHOST_AT_RESTART",
        ERR_NOT_SUPPORTED => "NOT_SUPPORTED",
        ERR_WRONG_STATE => "WRONG_STATE",
        ERR_INVALID_ARG => "INVALID_ARG",
        ERR_FAILED => "FAILED",
        ERR_BUSY => "BUSY",
        ERR_WRONG_MAP => "WRONG_MAP",
        ERR_PERMISSION => "PERMISSION",
        ERR_WRONG_THREAD => "WRONG_THREAD",
        _ => "?",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sit(state: u32) -> Situation {
        Situation { state, play_mode: MODE_SOLO, map_uid: "uidA".into(), ..Default::default() }
    }
    fn track() -> FileInfo {
        FileInfo { kind: FileKind::Track, map_uid: "uidB".into(), environment: "Stadium".into() }
    }
    fn replay(uid: &str) -> FileInfo {
        FileInfo { kind: FileKind::Replay, map_uid: uid.into(), environment: "Stadium".into() }
    }

    #[test]
    fn play_table_6_12() {
        let menu = sit(STATE_MAIN_MENU);
        assert_eq!(decide_play(&menu, &track(), 0), Ok(Play::Track));
        assert_eq!(decide_play(&menu, &replay("x"), 0), Ok(Play::Watch));
        assert_eq!(decide_play(&menu, &replay("x"), PLAY_AGAINST), Ok(Play::Against));
        assert_eq!(decide_play(&menu, &replay("x"), PLAY_ADD_GHOST), Err(ERR_WRONG_STATE));
        assert_eq!(decide_play(&menu, &track(), PLAY_AGAINST), Err(ERR_INVALID_ARG));

        let end = sit(STATE_END_RACE);
        assert_eq!(decide_play(&end, &track(), 0), Ok(Play::Track));
        assert_eq!(decide_play(&end, &replay("uidA"), PLAY_ADD_GHOST), Ok(Play::AddGhost { at_restart: true }));
        assert_eq!(decide_play(&end, &replay("other"), PLAY_ADD_GHOST), Err(ERR_WRONG_MAP));

        let mut race = sit(STATE_SOLO_RACE);
        assert_eq!(decide_play(&race, &track(), 0), Err(ERR_WRONG_STATE));
        assert_eq!(decide_play(&race, &replay("uidA"), PLAY_AGAINST), Err(ERR_WRONG_STATE));
        assert_eq!(decide_play(&race, &replay("uidA"), PLAY_ADD_GHOST), Ok(Play::AddGhost { at_restart: false }));
        race.run_started = true;
        assert_eq!(decide_play(&race, &replay("uidA"), PLAY_ADD_GHOST), Ok(Play::AddGhost { at_restart: true }));
        assert_eq!(decide_play(&race, &replay("uidB"), PLAY_ADD_GHOST), Err(ERR_WRONG_MAP));
        race.ghosts = MAX_GHOSTS;
        assert_eq!(decide_play(&race, &replay("uidA"), PLAY_ADD_GHOST), Err(ERR_FAILED));

        let mut hot = sit(STATE_SOLO_RACE);
        hot.play_mode = MODE_SPLIT_SCREEN;
        assert_eq!(decide_play(&hot, &track(), 0), Err(ERR_WRONG_STATE));
        assert_eq!(decide_play(&hot, &replay("uidA"), PLAY_ADD_GHOST), Err(ERR_NOT_SUPPORTED));

        let rep = sit(STATE_REPLAY);
        assert_eq!(decide_play(&rep, &track(), 0), Ok(Play::Track));
        assert_eq!(decide_play(&rep, &replay("uidA"), PLAY_ADD_GHOST), Err(ERR_WRONG_STATE));

        assert_eq!(decide_play(&sit(STATE_EDITOR), &track(), 0), Err(ERR_WRONG_STATE));
        assert_eq!(decide_play(&sit(STATE_LOADING), &track(), 0), Err(ERR_BUSY));
        let mut pending = sit(STATE_MAIN_MENU);
        pending.pending = true;
        assert_eq!(decide_play(&pending, &track(), 0), Err(ERR_BUSY));
    }

    #[test]
    fn return_table_6_12a() {
        assert_eq!(decide_return(&sit(STATE_SOLO_RACE)), Ok(true));
        assert_eq!(decide_return(&sit(STATE_END_RACE)), Ok(true));
        assert_eq!(decide_return(&sit(STATE_REPLAY)), Ok(true));
        assert_eq!(decide_return(&sit(STATE_MAIN_MENU)), Ok(false));
        assert_eq!(decide_return(&sit(STATE_EDITOR)), Err(ERR_WRONG_STATE));
        assert_eq!(decide_return(&sit(STATE_LOADING)), Err(ERR_BUSY));
        let mut hot = sit(STATE_SOLO_RACE);
        hot.play_mode = MODE_HOT_SEAT;
        assert_eq!(decide_return(&hot), Err(ERR_WRONG_STATE));
    }

    #[test]
    fn paths_6_12a() {
        let root = std::env::temp_dir().join(format!("otmf-control-{}", std::process::id()));
        let data = root.join("data").join("p");
        let other = root.join("other");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let ok = data.join("a.Challenge.Gbx");
        std::fs::write(&ok, b"x").unwrap();
        std::fs::write(other.join("b.Challenge.Gbx"), b"x").unwrap();
        let roots = vec![data.clone()];
        assert!(check_path(&ok.to_string_lossy(), &roots).is_ok());
        assert_eq!(check_path(&other.join("b.Challenge.Gbx").to_string_lossy(), &roots), Err(ERR_PERMISSION));
        let sneaky = data.join("..").join("..").join("other").join("b.Challenge.Gbx");
        assert_eq!(check_path(&sneaky.to_string_lossy(), &roots), Err(ERR_PERMISSION));
        assert_eq!(check_path(&data.join("missing.Challenge.Gbx").to_string_lossy(), &roots), Err(ERR_INVALID_ARG));
        assert_eq!(check_path("", &roots), Err(ERR_INVALID_ARG));
        let fwd = ok.to_string_lossy().replace('\\', "/");
        assert!(check_path(&fwd, &roots).is_ok(), "forward slashes");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn comments_only_with_a_map_in_the_editor() {
        assert_eq!(decide_comments(STATE_EDITOR, true), Ok(()));
        assert_eq!(decide_comments(STATE_EDITOR, false), Err(ERR_WRONG_STATE), "painter, replay editor");
        assert_eq!(decide_comments(STATE_LOADING, true), Err(ERR_BUSY));
        for s in [STATE_MAIN_MENU, STATE_SOLO_RACE, STATE_END_RACE, STATE_REPLAY] {
            assert_eq!(decide_comments(s, true), Err(ERR_WRONG_STATE), "{s}");
        }
    }

    #[test]
    fn names_and_environments() {
        assert!(valid_replay_name("Goal 3 - 0'45\"12".replace('"', "").as_str()));
        for bad in ["", "..", "a/b", "a\\b", "c:x", "x\ny"] {
            assert!(!valid_replay_name(bad), "{bad:?}");
        }
        assert_eq!(environment_bit("Speed"), Some(4));
        assert_eq!(environment_bit("Snow"), Some(6));
        assert_eq!(environment_bit(""), None);
    }
}
