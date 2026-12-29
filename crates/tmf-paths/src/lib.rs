//! Where things live: the game install (read-only), the game's user folder (`Documents\TrackMania`,
//! read-only for us), TM's lightmap cache and our own data. This is the only place with
//! OS-specific default locations; other crates ask here.
//!
//! Overrides, strongest first: explicit arguments of the caller, environment variables,
//! `paths.toml` in the data folder (lines `key = "value"`), then platform defaults.
//!
//! | config key | variable | meaning |
//! |---|---|---|
//! | `packs` | `TMF_PACKS` | the game's `Packs` folder |
//! | `packs` (old name) | `TMF_PACKS_DIR` | alias of `TMF_PACKS` |
//! | `game_dir` | `TMF_GAME_DIR` | install folder (parent of `Packs`) |
//! | `user_dir` | `TMF_USER_DIR` | the game's user folder (`Documents\TrackMania`) |
//! | `lightmap_cache` | `TMF_LIGHTMAP_CACHE` | TM's lightmap cache (`ProgramData\TrackMania\Cache`) |
//! | `cache_dir` | `TMF_CACHE_DIR` | our cache (library index) |
//! | `extract_dir` | `TMF_EXTRACT_DIR` | output of the extraction tools |
//! | `fv_dist` | `TMF_FV_DIST` | folder with the built physics shim (`fv_shim.dll`/`libfv_shim.so`/`libfv_shim.dylib`) |
//! | `minecraft_dir` | `TMF_MINECRAFT_DIR` | the player's Minecraft folder ([`minecraft_jars`]) |
//! | – | `TMF_CAMPAIGNS_DIR` | `GameData/Tracks/Campaigns` ([`campaigns_dir`]) |
//! | – | `TMF_DATA_DIR` | our data (settings, replays, `paths.toml`); the mods edition keeps its own in `mods` below it |
//! | – | `TMF_PATHS_CONFIG` | the config file itself |
//!
//! | – | `TMF_ANDROID_FILES`, `TMF_ANDROID_INTERNAL` | Android: the app's external and private files folders |
//!
//! Android: our data in `Android/data/<package>/files/tmnf-rust`, the game copied by the player to
//! `Android/data/<package>/files/TmUnitedForever` (or its `Packs` folder directly into `files`).
//!
//! Windows: `Program Files`, the folder the game's installer noted in the registry, the usual folders on every fixed
//! drive ([`DRIVE_FOLDERS`]) and Steam libraries.
//!
//! Defaults outside Windows: XDG folders on Linux, `~/Library` on macOS; the game is searched in
//! Wine prefixes (`$WINEPREFIX`, `~/.wine`, Lutris `~/Games/*`, Bottles, PlayOnLinux, CrossOver)
//! and Steam libraries (native install under `steamapps/common`, Proton prefixes under
//! `steamapps/compatdata/*/pfx`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

mod edition;
pub mod pads;
pub use edition::{Edition, data_dir_of, edition, set_edition, take_over_data};

/// Folder name of our own data.
pub const APP_DIR: &str = "tmnf-rust";
const GAME_FOLDERS: [&str; 2] = ["TmUnitedForever", "TmNationsForever"];
const PROGRAM_FILES: [&str; 2] = ["Program Files (x86)", "Program Files"];
/// Where players put a game on another drive, "" being the drive itself.
const DRIVE_FOLDERS: [&str; 5] = ["Program Files (x86)", "Program Files", "Games", "Spiele", ""];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Os {
    Windows,
    Mac,
    Unix,
    Android,
}

const OS: Os = if cfg!(windows) {
    Os::Windows
} else if cfg!(target_os = "macos") {
    Os::Mac
} else if cfg!(target_os = "android") {
    Os::Android
} else {
    Os::Unix
};

/// The app's package name (`/proc/self/cmdline` of an Android app process is its package, maybe with `:process`).
#[cfg(target_os = "android")]
fn android_package() -> Option<String> {
    let raw = std::fs::read("/proc/self/cmdline").ok()?;
    let name = raw.split(|&b| b == 0).next()?;
    let name = std::str::from_utf8(name).ok()?.split(':').next()?.trim();
    (!name.is_empty() && !name.contains('/')).then(|| name.to_string())
}

#[cfg(not(target_os = "android"))]
fn android_package() -> Option<String> {
    None
}

/// `key = value` settings; values may be TOML strings (`"…"` with `\\` escapes or `'…'` literal).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    entries: Vec<(String, String)>,
}

impl Config {
    pub fn parse(text: &str) -> Config {
        let entries = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('['))
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), unquote(v.trim())))
            .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            .collect();
        Config { entries }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

fn unquote(v: &str) -> String {
    if let Some(s) = v.strip_prefix('\'').and_then(|s| s.split_once('\'')).map(|(s, _)| s) {
        return s.to_string();
    }
    let Some(body) = v.strip_prefix('"') else {
        return v.split('#').next().unwrap_or("").trim().to_string();
    };
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o @ ('"' | '\\')) => out.push(o),
                // Not TOML, but Windows paths are commonly written with single backslashes.
                Some(o) => {
                    out.push('\\');
                    out.push(o);
                }
                None => break,
            },
            c => out.push(c),
        }
    }
    out
}

type VarFn<'a> = Box<dyn Fn(&str) -> Option<OsString> + 'a>;

/// Environment lookup and filesystem probing, separated for tests.
struct Probe<'a> {
    os: Os,
    var: VarFn<'a>,
    config: &'a Config,
    /// Install folder of one of [`GAME_FOLDERS`], as its installer noted it.
    installed: fn(&str) -> Option<PathBuf>,
    /// Roots of the fixed drives.
    drives: fn() -> Vec<PathBuf>,
}

fn sys_var(key: &str) -> Option<OsString> {
    std::env::var_os(key).filter(|v| !v.is_empty())
}

fn config() -> &'static Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    CONFIG.get_or_init(|| {
        config_file()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| Config::parse(&t))
            .unwrap_or_default()
    })
}

fn system() -> Probe<'static> {
    Probe { os: OS, var: Box::new(sys_var), config: config(), installed: installed_dir, drives: fixed_drives }
}

impl Probe<'_> {
    fn var_path(&self, key: &str) -> Option<PathBuf> {
        (self.var)(key).map(PathBuf::from)
    }

    fn setting(&self, var: &str, key: &str) -> Option<PathBuf> {
        self.var_path(var).or_else(|| self.config.get(key).map(PathBuf::from))
    }

    fn home(&self) -> Option<PathBuf> {
        match self.os {
            Os::Windows => self.var_path("USERPROFILE").or_else(|| self.var_path("HOME")),
            _ => self.var_path("HOME"),
        }
    }

    /// The app's external files folder (`Android/data/<package>/files`): the player copies the game there
    /// over USB, needs no storage permission and sees our logs and replays. The app sets `TMF_ANDROID_FILES`
    /// from the activity (right for every user profile); the path of the primary user is the fallback.
    fn android_files(&self) -> Option<PathBuf> {
        self.var_path("TMF_ANDROID_FILES")
            .or_else(|| android_package().map(|p| PathBuf::from(format!("/storage/emulated/0/Android/data/{p}/files"))))
    }

    /// Private app storage (`TMF_ANDROID_INTERNAL`, else `/data/data/<package>/files`); its `cache` sibling is our cache.
    fn android_internal(&self) -> Option<PathBuf> {
        self.var_path("TMF_ANDROID_INTERNAL").or_else(|| android_package().map(|p| PathBuf::from(format!("/data/data/{p}/files"))))
    }

    /// XDG variables must be absolute; relative ones are ignored (XDG Base Directory spec).
    fn xdg(&self, var: &str, fallback: &[&str]) -> Option<PathBuf> {
        self.var_path(var)
            .filter(|p| p.is_absolute())
            .or_else(|| self.home().map(|h| fallback.iter().fold(h, |p, c| p.join(c))))
    }

    fn data_dir(&self) -> Option<PathBuf> {
        if let Some(d) = self.var_path("TMF_DATA_DIR") {
            return Some(d);
        }
        let base = match self.os {
            Os::Windows => {
                self.var_path("LOCALAPPDATA").or_else(|| self.home().map(|h| h.join("AppData").join("Local")))
            }
            Os::Mac => self.home().map(|h| h.join("Library").join("Application Support")),
            Os::Unix => self.xdg("XDG_DATA_HOME", &[".local", "share"]),
            Os::Android => self.android_files(),
        };
        base.map(|b| b.join(APP_DIR))
    }

    fn cache_dir(&self) -> Option<PathBuf> {
        if let Some(d) = self.setting("TMF_CACHE_DIR", "cache_dir") {
            return Some(d);
        }
        match self.os {
            // Same folder as the data, as before this module existed.
            Os::Windows => self.data_dir(),
            Os::Mac => self.home().map(|h| h.join("Library").join("Caches").join(APP_DIR)),
            Os::Unix => self.xdg("XDG_CACHE_HOME", &[".cache"]).map(|b| b.join(APP_DIR)),
            Os::Android => self.android_internal().and_then(|f| f.parent().map(|p| p.join("cache").join(APP_DIR))),
        }
    }

    fn minecraft_dirs(&self) -> Vec<PathBuf> {
        if let Some(d) = self.setting("TMF_MINECRAFT_DIR", "minecraft_dir") {
            return vec![d];
        }
        let home = self.home();
        match self.os {
            Os::Windows => self.var_path("APPDATA").or_else(|| home.map(|h| h.join("AppData").join("Roaming"))).map(|d| d.join(".minecraft")).into_iter().collect(),
            Os::Mac => home.map(|h| h.join("Library").join("Application Support").join("minecraft")).into_iter().collect(),
            Os::Unix => home.map_or(Vec::new(), |h| vec![h.join(".minecraft"), h.join(".var/app/com.mojang.Minecraft/.minecraft")]),
            Os::Android => Vec::new(),
        }
    }

    fn plugin_bin_dir(&self) -> Option<PathBuf> {
        match self.os {
            Os::Android => self.android_internal().map(|f| f.join("plugins-bin")),
            _ => None,
        }
    }

    fn steam_roots(&self) -> Vec<PathBuf> {
        if self.os == Os::Windows {
            return vec![self.program_files_x86().join("Steam")];
        }
        let Some(home) = self.home() else { return Vec::new() };
        match self.os {
            Os::Mac => vec![home.join("Library").join("Application Support").join("Steam")],
            _ => vec![
                home.join(".local").join("share").join("Steam"),
                home.join(".steam").join("steam"),
                home.join(".steam").join("root"),
                home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
            ],
        }
    }

    /// Steam library folders: the roots plus the `"path"` entries of `libraryfolders.vdf`.
    fn steam_libraries(&self) -> Vec<PathBuf> {
        let mut libs = Vec::new();
        for root in self.steam_roots() {
            let vdf = root.join("steamapps").join("libraryfolders.vdf");
            let extra = std::fs::read_to_string(vdf).map(|t| vdf_paths(&t)).unwrap_or_default();
            libs.push(root);
            libs.extend(extra);
        }
        dedup_existing(libs)
    }

    fn wine_prefixes(&self) -> Vec<PathBuf> {
        if matches!(self.os, Os::Windows | Os::Android) {
            return Vec::new();
        }
        let mut v: Vec<PathBuf> = self.var_path("WINEPREFIX").into_iter().collect();
        if let Some(h) = self.home() {
            v.push(h.join(".wine"));
            for dir in [
                h.join("Games"),
                h.join(".PlayOnLinux").join("wineprefix"),
                h.join(".local/share/bottles/bottles"),
                h.join(".var/app/com.usebottles.bottles/data/bottles/bottles"),
                h.join("Library/Application Support/CrossOver/Bottles"),
                h.join("Library/Containers/com.isaacmarovitz.Whisky/Bottles"),
            ] {
                v.extend(subdirs(&dir));
            }
        }
        for lib in self.steam_libraries() {
            v.extend(subdirs(&lib.join("steamapps").join("compatdata")).into_iter().map(|p| p.join("pfx")));
        }
        dedup_existing(v).into_iter().filter(|p| p.join("drive_c").is_dir()).collect()
    }

    fn program_files_x86(&self) -> PathBuf {
        self.var_path("ProgramFiles(x86)").unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"))
    }

    /// Install folders to try, most likely first. Not filtered for existence.
    fn game_dir_candidates(&self) -> Vec<PathBuf> {
        let mut v = Vec::new();
        // The installer lets the player name the folder freely.
        let mut united = None;
        if self.os == Os::Windows {
            let pf = self.var_path("ProgramFiles").unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
            for base in [self.program_files_x86(), pf] {
                v.extend(GAME_FOLDERS.iter().map(|g| base.join(g)));
            }
            v.extend(GAME_FOLDERS.iter().filter_map(|g| (self.installed)(g)));
            united = (self.installed)(GAME_FOLDERS[0]);
            for drive in (self.drives)() {
                for dir in DRIVE_FOLDERS {
                    v.extend(GAME_FOLDERS.iter().map(|g| drive.join(dir).join(g)));
                }
            }
        }
        if self.os == Os::Android {
            // The copied install inside the app's files folder, or `Packs` directly in it; then shared storage,
            // readable only with a storage permission the app does not request (kept for rooted/old devices).
            if let Some(files) = self.android_files() {
                v.extend(GAME_FOLDERS.iter().map(|g| files.join(g)));
                v.push(files);
            }
            let shared = Path::new("/storage/emulated/0");
            v.extend(GAME_FOLDERS.iter().map(|g| shared.join(g)));
            // A game ZIP downloaded (e.g. from a cloud drive) and extracted in place by the phone's file app:
            // `Download/TmUnitedForever`, or one folder deeper when the app extracts into a folder named after the ZIP.
            for g in GAME_FOLDERS {
                v.push(shared.join("Download").join(g));
                v.push(shared.join("Download").join(g).join(g));
            }
            return v;
        }
        for prefix in self.wine_prefixes() {
            let c = prefix.join("drive_c");
            for pf in PROGRAM_FILES {
                v.extend(GAME_FOLDERS.iter().map(|g| c.join(pf).join(g)));
            }
        }
        if self.os != Os::Windows {
            // A plain copy of a Windows install (no Wine), e.g. on a Mac.
            let bases = [self.data_dir(), self.home().map(|h| h.join("Games"))];
            for base in bases.into_iter().flatten() {
                v.extend(GAME_FOLDERS.iter().map(|g| base.join(g)));
            }
        }
        for lib in self.steam_libraries() {
            v.extend(
                subdirs(&lib.join("steamapps").join("common"))
                    .into_iter()
                    .filter(|d| file_name_lower(d).starts_with("trackmania")),
            );
        }
        // TMUF holds all seven environments, TMNF only Stadium: prefer it wherever it was found.
        v.sort_by_key(|d| !(file_name_lower(d).contains("united") || united.as_ref() == Some(d)));
        v
    }

    fn packs_candidates(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = self.setting("TMF_PACKS", "packs").into_iter().collect();
        // Older name used by the real-data tests.
        v.extend(self.var_path("TMF_PACKS_DIR"));
        v.extend(self.setting("TMF_GAME_DIR", "game_dir").map(|g| child_ci(&g, "Packs")));
        v.extend(self.game_dir_candidates().iter().map(|g| child_ci(g, "Packs")));
        v
    }

    fn find_packs(&self) -> Option<PathBuf> {
        self.packs_candidates().into_iter().find(|p| is_packs_dir(p))
    }

    /// Wine prefixes, the one holding the game first.
    fn prefixes_for(&self, game_dir: Option<&Path>) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = game_dir.and_then(wine_prefix_of).into_iter().collect();
        v.extend(self.wine_prefixes());
        dedup_existing(v)
    }

    fn user_dirs(&self, game_dir: Option<&Path>) -> Vec<PathBuf> {
        if let Some(d) = self.setting("TMF_USER_DIR", "user_dir") {
            return vec![d];
        }
        if self.os == Os::Android {
            // A copied `Documents\TrackMania` next to the game in the app's files folder.
            return self.android_files().map(|f| child_ci(&f, "TrackMania")).filter(|d| d.is_dir()).into_iter().collect();
        }
        if self.os == Os::Windows {
            let docs = documents_dir().or_else(|| self.home().map(|h| h.join("Documents")));
            return docs.map(|d| vec![d.join("TrackMania")]).unwrap_or_default();
        }
        let mut v = Vec::new();
        for prefix in self.prefixes_for(game_dir) {
            for user in subdirs(&prefix.join("drive_c").join("users")) {
                for docs in ["Documents", "My Documents"] {
                    let d = child_ci(&child_ci(&user, docs), "TrackMania");
                    if d.is_dir() {
                        v.push(d);
                    }
                }
            }
        }
        // A copied `Documents\TrackMania` next to a plain install copy (no Wine).
        if let Some(d) = self.home().map(|h| child_ci(&child_ci(&h, "Documents"), "TrackMania"))
            && d.is_dir()
        {
            v.push(d);
        }
        dedup_existing(v)
    }

    fn user_dirs_for_packs(&self, packs: Option<&Path>) -> Vec<PathBuf> {
        let game = match (self.os, packs) {
            (Os::Windows, _) => None,
            (_, Some(packs)) => Some(game_dir_of(packs)),
            (_, None) => self.find_packs().map(|packs| game_dir_of(&packs)),
        };
        self.user_dirs(game.as_deref())
    }

    fn lightmap_cache_dirs(&self, game_dir: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = self.setting("TMF_LIGHTMAP_CACHE", "lightmap_cache").into_iter().collect();
        v.push(child_ci(&child_ci(game_dir, "GameData"), "LightmapsCache"));
        match self.os {
            Os::Windows => {
                let pd = self.var_path("ProgramData").unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
                v.push(pd.join("TrackMania").join("Cache"));
            }
            _ => {
                for prefix in self.prefixes_for(Some(game_dir)) {
                    let pd = child_ci(&prefix.join("drive_c"), "ProgramData");
                    let d = child_ci(&child_ci(&pd, "TrackMania"), "Cache");
                    if d.is_dir() {
                        v.push(d);
                    }
                }
            }
        }
        v
    }
}

/// `true` if `p` is the game's `Packs` folder (holds `packlist.dat`).
pub fn is_packs_dir(p: &Path) -> bool {
    child_ci(p, "packlist.dat").is_file()
}

/// The game's `Packs` folder: `explicit` (unchecked), then `TMF_PACKS`, `TMF_GAME_DIR`, the
/// config file and the install locations of the platform; the first one holding `packlist.dat`.
pub fn find_packs(explicit: Option<&Path>) -> Option<PathBuf> {
    match explicit {
        Some(p) => Some(p.to_path_buf()),
        None => system().find_packs(),
    }
}

/// All places [`find_packs`] looks at, in order (for error messages).
pub fn packs_candidates() -> Vec<PathBuf> {
    system().packs_candidates()
}

/// Install folder of a `Packs` folder.
pub fn game_dir_of(packs: &Path) -> PathBuf {
    packs.parent().map_or_else(|| packs.to_path_buf(), Path::to_path_buf)
}

/// The game's user folders (`Documents\TrackMania`, under Wine `drive_c/users/*/Documents/TrackMania`).
/// On Windows exactly one entry (which may not exist); elsewhere every existing one, the one of the
/// Wine prefix holding the game first. Read-only for us.
pub fn user_dirs() -> Vec<PathBuf> {
    user_dirs_for(None)
}

/// [`user_dirs`] for the install of an explicit `Packs` folder (e.g. `--packs`): outside Windows its
/// Wine prefix is searched first; `None` = the [`find_packs`] default.
pub fn user_dirs_for(packs: Option<&Path>) -> Vec<PathBuf> {
    system().user_dirs_for_packs(packs)
}

/// `Tracks` folders inside [`user_dirs`] (tracks and replays the user made with the game).
pub fn tracks_dirs() -> Vec<PathBuf> {
    tracks_dirs_for(None)
}

/// [`tracks_dirs`] for an explicit `Packs` folder, see [`user_dirs_for`].
pub fn tracks_dirs_for(packs: Option<&Path>) -> Vec<PathBuf> {
    user_dirs_for(packs).iter().map(|d| child_ci(d, "Tracks")).collect()
}

/// Where TM keeps precomputed lightmaps for a game install: `TMF_LIGHTMAP_CACHE`/config, `GameData/LightmapsCache` of the install,
/// then TM's own cache (`ProgramData\TrackMania\Cache`, under Wine inside the prefix).
pub fn lightmap_cache_dirs(game_dir: &Path) -> Vec<PathBuf> {
    system().lightmap_cache_dirs(game_dir)
}

/// What belongs to this [`Edition`] alone: settings, profiles, records, replays, logs. The original has it in
/// [`shared_dir`] itself, the mods in a folder below.
pub fn data_dir() -> Option<PathBuf> {
    data_dir_of(edition())
}

/// Our data for both editions: `%LOCALAPPDATA%\tmnf-rust`, `$XDG_DATA_HOME/tmnf-rust`,
/// `~/Library/Application Support/tmnf-rust`. The player's identity, servers, downloads, tracks, and the folders only the
/// mods read.
pub fn shared_dir() -> Option<PathBuf> {
    system().data_dir()
}

/// Our downloads (`<shared dir>/downloads`), laid out like the game's user folder (`Skins`, `ChallengeMusics`, `Tracks`).
pub fn downloads_dir() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("downloads"))
}

/// Tracks the player saved in our editor.
pub fn editor_tracks_dir() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("editor").join("Tracks"))
}

/// Our cache: on Windows the data folder, else `$XDG_CACHE_HOME/tmnf-rust` or `~/Library/Caches/tmnf-rust`.
pub fn cache_dir() -> Option<PathBuf> {
    system().cache_dir()
}

/// Executable copies of native plugin libraries (docs/PLUGIN-API.md 6.10): Android only, `<private files>/plugins-bin`,
/// because the data folder there is external storage without exec. `None` elsewhere: plugins load from their package.
pub fn plugin_bin_dir() -> Option<PathBuf> {
    system().plugin_bin_dir()
}

pub fn settings_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("settings.toml"))
}

/// Our replays and autosaves. Never inside the game's user folder.
pub fn own_replays_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("replays"))
}

/// Performance logs of the sessions (`tmf-client` writes one small text file per race).
pub fn logs_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("logs"))
}

/// Native plugins and shader packs, one folder per package (docs/PLUGIN-API.md 3).
pub fn plugins_dir() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("plugins"))
}

/// Script packages (docs/PLUGIN-API.md 3, 7).
pub fn scripts_dir() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("scripts"))
}

/// Modes and objects of tracks that are not saved yet, one text file per track uid (`tmf_modes::objects`).
pub fn modes_dir() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("modes"))
}

/// Tracks made of 3D models, one folder per track (`tmf_track3d::library`).
pub fn tracks3d_dir() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("tracks3d"))
}

/// 3D models of the player for the track editor (`tmf_track3d::pieces::folder`).
pub fn models_dir() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("editor").join("Models"))
}

/// The game files of the versions the player has in the Minecraft folder, the newest release first. Nothing else in that
/// folder is looked at: accounts and sign-ins lie beside them.
pub fn minecraft_jars() -> Vec<PathBuf> {
    system().minecraft_dirs().iter().flat_map(|d| game_files(&d.join("versions"))).collect()
}

fn game_files(versions: &Path) -> Vec<PathBuf> {
    let Ok(all) = std::fs::read_dir(versions) else { return Vec::new() };
    // A release is only numbers; snapshots and changed versions come after all of them.
    let number = |name: &str| name.split('.').map(|p| p.parse::<u32>().ok()).collect::<Option<Vec<_>>>();
    let mut found: Vec<_> = all
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let jar = e.path().join(format!("{name}.jar"));
            jar.is_file().then(|| (number(&name), name, jar))
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|f| f.2).collect()
}

/// Cups put together by the player, one folder per cup (`tmf_library::cups`).
pub fn cups_dir() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("cups"))
}

/// Campaigns anybody made, one folder each (`tmf_library::campaign_folders`). [`campaigns_dir`] has the game's.
pub fn own_campaigns_dir() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("campaigns"))
}

/// `install.json`, read by the TM Horizon launcher to find this install (docs/PLUGIN-API.md 12).
pub fn install_file() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("install.json"))
}

/// One each: the editions look into different folders.
pub fn library_cache_file() -> Option<PathBuf> {
    let name = if data_dir() == shared_dir() { "library.bin" } else { "library-mods.bin" };
    cache_dir().map(|d| d.join(name))
}

pub fn config_file() -> Option<PathBuf> {
    // Not `system()`: that reads the config, and this runs while the config is being loaded.
    let empty = Config::default();
    let p = Probe { os: OS, var: Box::new(sys_var), config: &empty, installed: installed_dir, drives: fixed_drives };
    sys_var("TMF_PATHS_CONFIG").map(PathBuf::from).or_else(|| p.data_dir().map(|d| d.join("paths.toml")))
}

/// Output folder of the extraction tools (never inside the repo): `TMF_EXTRACT_DIR`, config
/// `extract_dir`, else `<cache>/extract`.
pub fn extract_dir() -> Option<PathBuf> {
    let p = system();
    if let Some(d) = p.setting("TMF_EXTRACT_DIR", "extract_dir") {
        return Some(d);
    }
    p.cache_dir().map(|d| d.join("extract"))
}

/// Output folder of the video export: `<data>/video`.
pub fn video_dir() -> Option<PathBuf> {
    shared_dir().map(|d| d.join("video"))
}

/// Where a user-provided `ffmpeg` may live, most specific first: `TMF_FFMPEG`, config `ffmpeg`,
/// `<data>/ffmpeg(.exe)`, `<data>/ffmpeg/bin/ffmpeg(.exe)`. A bare `ffmpeg` on PATH is the caller's last resort.
pub fn ffmpeg_candidates() -> Vec<PathBuf> {
    let p = system();
    let exe = if p.os == Os::Windows { "ffmpeg.exe" } else { "ffmpeg" };
    let mut v: Vec<PathBuf> = p.setting("TMF_FFMPEG", "ffmpeg").into_iter().collect();
    if let Some(d) = p.data_dir() {
        v.push(d.join(exe));
        v.push(d.join("ffmpeg").join(exe));
        v.push(d.join("ffmpeg").join("bin").join(exe));
    }
    v
}

/// Folders that may hold the built physics shim, most specific first: `TMF_FV_DIST`, config `fv_dist`,
/// `<data>/fv-dist`.
/// Not filtered for content; the caller picks the first one that has the library.
pub fn fv_dist_dirs() -> Vec<PathBuf> {
    let p = system();
    let mut v: Vec<PathBuf> = p.setting("TMF_FV_DIST", "fv_dist").into_iter().collect();
    v.extend(p.data_dir().map(|d| d.join("fv-dist")));
    v
}

/// Root of the Wine prefix containing `p` (the folder that holds `drive_c`).
pub fn wine_prefix_of(p: &Path) -> Option<PathBuf> {
    p.ancestors()
        .find(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case("drive_c")))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

/// `dir/name`, matching `name` case-insensitively if the exact spelling does not exist
/// (Windows names on case-sensitive file systems).
pub fn child_ci(dir: &Path, name: &str) -> PathBuf {
    let exact = dir.join(name);
    if exact.exists() {
        return exact;
    }
    std::fs::read_dir(dir)
        .ok()
        .and_then(|rd| {
            rd.flatten().map(|e| e.path()).find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(name)))
        })
        .unwrap_or(exact)
}

/// `root` + a game-style relative path (`Skins\Vehicles\StadiumCar\GER.zip`, either separator), each
/// component matched case-insensitively. `None` if it does not exist or tries to leave `root`
/// (empty, `..`, drive or stream parts with `:`).
pub fn resolve_ci(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut full = root.to_path_buf();
    let mut any = false;
    for part in rel.split(['\\', '/']).filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." || part.contains(':') {
            return None;
        }
        full = child_ci(&full, part);
        any = true;
    }
    (any && full.exists()).then_some(full)
}

/// Campaign folder of the install (`GameData/Tracks/Campaigns`): `TMF_CAMPAIGNS_DIR`, else below
/// the install of [`find_packs`]. For tools and real-data tests.
pub fn campaigns_dir() -> Option<PathBuf> {
    if let Some(d) = sys_var("TMF_CAMPAIGNS_DIR") {
        return Some(PathBuf::from(d));
    }
    let game = game_dir_of(&find_packs(None)?);
    resolve_ci(&game, "GameData/Tracks/Campaigns")
}

/// Known folder "Documents" (may be redirected, e.g. to OneDrive).
#[cfg(windows)]
fn documents_dir() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const FOLDERID_DOCUMENTS: Guid =
        Guid(0xFDD3_9AD0, 0x238F, 0x46AF, [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7]);

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: isize, out: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(p: *mut core::ffi::c_void);
    }

    let mut raw: *mut u16 = std::ptr::null_mut();
    // SAFETY: valid GUID pointer and out pointer; the buffer is freed with CoTaskMemFree whatever the
    // result (API contract), and read only on success, up to its NUL terminator.
    unsafe {
        let hr = SHGetKnownFolderPath(&FOLDERID_DOCUMENTS, 0, 0, &mut raw);
        let path = (hr == 0 && !raw.is_null()).then(|| {
            let len = (0..).take_while(|&i| *raw.add(i) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(raw, len)))
        });
        CoTaskMemFree(raw.cast());
        path
    }
}

#[cfg(not(windows))]
fn documents_dir() -> Option<PathBuf> {
    None
}

/// `"path"  "…"` entries of Steam's `libraryfolders.vdf` (backslashes escaped as `\\`).
fn vdf_paths(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|l| {
            let mut quoted = l.split('"').skip(1).step_by(2);
            (quoted.next()?.eq_ignore_ascii_case("path")).then_some(())?;
            Some(PathBuf::from(quoted.next()?.replace("\\\\", "\\")))
        })
        .collect()
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn file_name_lower(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Existing folders without duplicates (symlinked Steam roots resolve to the same folder).
fn dedup_existing(v: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for p in v {
        let Ok(c) = p.canonicalize() else { continue };
        if !seen.contains(&c) {
            seen.push(c);
            out.push(p);
        }
    }
    out
}

/// `InstallLocation` that the installer (Inno Setup) wrote for its uninstaller.
#[cfg(windows)]
fn installed_dir(game: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(root: isize, key: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut u16, bytes: *mut u32) -> i32;
    }
    // HKEY_LOCAL_MACHINE and HKEY_CURRENT_USER, sign-extended as in winreg.h.
    const ROOTS: [isize; 2] = [0x8000_0002_u32 as i32 as isize, 0x8000_0001_u32 as i32 as isize];
    const RRF_RT_REG_SZ: u32 = 2;
    const VIEWS: [u32; 2] = [0x0002_0000, 0x0001_0000]; // RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY
    let wide = |s: &str| OsString::from(s).encode_wide().chain([0]).collect::<Vec<u16>>();
    let key = wide(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{game}_is1"));
    let value = wide("InstallLocation");
    for root in ROOTS {
        for view in VIEWS {
            let mut buf = [0u16; 1024];
            let mut bytes = std::mem::size_of_val(&buf) as u32;
            // SAFETY: NUL-terminated names; `bytes` is the size of `buf`, which the call does not exceed.
            let rc = unsafe { RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ | view, std::ptr::null_mut(), buf.as_mut_ptr(), &mut bytes) };
            let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
            if rc == 0 && len > 0 {
                return Some(PathBuf::from(OsString::from_wide(&buf[..len])));
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn installed_dir(_game: &str) -> Option<PathBuf> {
    None
}

/// Network, removable and optical drives are left out: asking them can take seconds.
#[cfg(windows)]
fn fixed_drives() -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask >> i & 1 == 1)
        .map(|i| PathBuf::from(format!("{}:\\", char::from(b'A' + i))))
        .filter(|root| {
            let w: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: NUL-terminated root path.
            unsafe { GetDriveTypeW(w.as_ptr()) == DRIVE_FIXED }
        })
        .collect()
}

#[cfg(not(windows))]
fn fixed_drives() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(name: &str) -> Tmp {
            let d = std::env::temp_dir().join(format!("tmf-paths-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
        fn mk(&self, rel: &str) -> PathBuf {
            let p = self.0.join(rel);
            std::fs::create_dir_all(&p).unwrap();
            p
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn probe_with<'a>(os: Os, vars: &'a HashMap<&str, OsString>, config: &'a Config) -> Probe<'a> {
        Probe { os, var: Box::new(move |k: &str| vars.get(k).cloned()), config, installed: |_| None, drives: Vec::new }
    }

    #[test]
    fn config_parses_toml_strings() {
        let c = Config::parse(
            "# comment\n[paths]\npacks = \"C:\\\\Games\\\\TM\\\\Packs\"\nuser_dir = '/home/a/x'\ncache_dir = /tmp/c # note\nempty = \"\"\n",
        );
        assert_eq!(c.get("packs"), Some(r"C:\Games\TM\Packs"));
        assert_eq!(c.get("user_dir"), Some("/home/a/x"));
        assert_eq!(c.get("cache_dir"), Some("/tmp/c"));
        assert_eq!(c.get("empty"), None);
        assert_eq!(c.get("game_dir"), None);
    }

    #[test]
    fn config_keeps_single_backslashes() {
        let c = Config::parse("packs = \"C:\\Program Files (x86)\\TmUnitedForever\\Packs\"\n");
        assert_eq!(c.get("packs"), Some(r"C:\Program Files (x86)\TmUnitedForever\Packs"));
    }

    #[test]
    fn minecraft_per_platform_and_the_newest_release_first() {
        let cfg = Config::default();
        let vars: HashMap<&str, OsString> = [("APPDATA", "/r".into()), ("HOME", "/home/a".into())].into();
        let dirs = |os| probe_with(os, &vars, &cfg).minecraft_dirs();
        assert_eq!(dirs(Os::Windows), [PathBuf::from("/r/.minecraft")]);
        assert_eq!(dirs(Os::Mac), [PathBuf::from("/home/a/Library/Application Support/minecraft")]);
        assert_eq!(dirs(Os::Unix)[0], PathBuf::from("/home/a/.minecraft"));
        let named: HashMap<&str, OsString> = [("HOME", "/home/a".into()), ("TMF_MINECRAFT_DIR", "/mc".into())].into();
        assert_eq!(probe_with(Os::Unix, &named, &cfg).minecraft_dirs(), [PathBuf::from("/mc")]);

        let dir = std::env::temp_dir().join(format!("tmf-paths-versions-{}", std::process::id()));
        for name in ["1.9.4", "1.21.11", "26.2", "26w01a", "loader-0.19-26.3", "26.4"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            // The newest was never started: its file is not there yet.
            if name != "26.4" {
                std::fs::write(dir.join(name).join(format!("{name}.jar")), b"").unwrap();
            }
        }
        std::fs::write(dir.join("accounts.json"), b"").unwrap();
        let names: Vec<_> = game_files(&dir).iter().map(|p| p.file_stem().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["26.2", "1.21.11", "1.9.4", "loader-0.19-26.3", "26w01a"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn own_folders_per_platform() {
        let cfg = Config::default();
        let vars: HashMap<&str, OsString> =
            [("LOCALAPPDATA", r"C:\Users\a\AppData\Local".into()), ("HOME", "/home/a".into())].into();
        let w = probe_with(Os::Windows, &vars, &cfg);
        assert_eq!(w.data_dir(), Some(PathBuf::from(r"C:\Users\a\AppData\Local").join(APP_DIR)));
        assert_eq!(w.cache_dir(), w.data_dir(), "library.bin stays where it was on Windows");

        let l = probe_with(Os::Unix, &vars, &cfg);
        assert_eq!(l.data_dir(), Some(PathBuf::from("/home/a/.local/share").join(APP_DIR)));
        assert_eq!(l.cache_dir(), Some(PathBuf::from("/home/a/.cache").join(APP_DIR)));

        let xdg: HashMap<&str, OsString> = [
            ("HOME", "/home/a".into()),
            ("XDG_DATA_HOME", "relative/ignored".into()),
            ("XDG_CACHE_HOME", std::env::temp_dir().join("xc").into_os_string()),
        ]
        .into();
        let l = probe_with(Os::Unix, &xdg, &cfg);
        assert_eq!(l.data_dir(), Some(PathBuf::from("/home/a/.local/share").join(APP_DIR)));
        assert_eq!(l.cache_dir(), Some(std::env::temp_dir().join("xc").join(APP_DIR)));

        let m = probe_with(Os::Mac, &vars, &cfg);
        assert_eq!(m.data_dir(), Some(PathBuf::from("/home/a/Library/Application Support").join(APP_DIR)));
        assert_eq!(m.cache_dir(), Some(PathBuf::from("/home/a/Library/Caches").join(APP_DIR)));

        let o: HashMap<&str, OsString> = [("TMF_DATA_DIR", "/d".into()), ("TMF_CACHE_DIR", "/c".into())].into();
        let p = probe_with(Os::Unix, &o, &cfg);
        assert_eq!((p.data_dir(), p.cache_dir()), (Some("/d".into()), Some("/c".into())));
    }

    #[test]
    fn android_finds_a_game_zip_extracted_in_downloads() {
        let cfg = Config::default();
        let vars: HashMap<&str, OsString> = HashMap::new();
        let c = probe_with(Os::Android, &vars, &cfg).game_dir_candidates();
        assert!(c.contains(&PathBuf::from("/storage/emulated/0/Download/TmUnitedForever")));
        assert!(c.contains(&PathBuf::from("/storage/emulated/0/Download/TmUnitedForever/TmUnitedForever")));
    }

    #[test]
    fn android_game_copy_in_app_files() {
        let t = Tmp::new("android");
        let files = t.mk("Android/data/app.example/files");
        let internal = t.mk("data/app.example/files");
        let packs = t.mk("Android/data/app.example/files/TmUnitedForever/Packs");
        std::fs::write(packs.join("packlist.dat"), b"x").unwrap();
        let user = t.mk("Android/data/app.example/files/TrackMania");
        let cfg = Config::default();
        let vars: HashMap<&str, OsString> =
            [("TMF_ANDROID_FILES", files.clone().into()), ("TMF_ANDROID_INTERNAL", internal.clone().into())].into();
        let a = probe_with(Os::Android, &vars, &cfg);
        assert_eq!(a.find_packs(), Some(packs));
        assert_eq!(a.data_dir(), Some(files.join(APP_DIR)));
        assert_eq!(a.cache_dir(), Some(t.0.join("data/app.example/cache").join(APP_DIR)));
        assert_eq!(a.plugin_bin_dir(), Some(internal.join("plugins-bin")));
        assert_eq!(a.user_dirs(None), vec![user]);
        assert_eq!(probe_with(Os::Unix, &vars, &cfg).plugin_bin_dir(), None);

        // `Packs` copied directly into the files folder.
        let flat = t.mk("flat/Packs");
        std::fs::write(flat.join("packlist.dat"), b"x").unwrap();
        let vars: HashMap<&str, OsString> = [("TMF_ANDROID_FILES", t.0.join("flat").into())].into();
        assert_eq!(probe_with(Os::Android, &vars, &cfg).find_packs(), Some(flat));
    }

    #[test]
    fn wine_prefix_install_user_folder_and_lightmap_cache() {
        let t = Tmp::new("wine");
        let home = t.mk("home");
        let game = t.mk("home/.wine/drive_c/Program Files (x86)/TmNationsForever");
        std::fs::create_dir_all(game.join("Packs")).unwrap();
        std::fs::write(game.join("Packs").join("packlist.dat"), b"x").unwrap();
        t.mk("home/.wine/drive_c/Program Files (x86)/TmNationsForever/GameData/LightmapsCache");
        let user = t.mk("home/.wine/drive_c/users/me/Documents/TrackMania");
        let pd_cache = t.mk("home/.wine/drive_c/ProgramData/TrackMania/Cache");
        // second prefix (Lutris) without the game
        let other = t.mk("home/Games/other/drive_c/users/me/My Documents/TrackMania");

        let cfg = Config::default();
        let vars: HashMap<&str, OsString> = [("HOME", home.clone().into_os_string())].into();
        let p = probe_with(Os::Unix, &vars, &cfg);
        let packs = p.find_packs().expect("packs in ~/.wine");
        assert_eq!(packs, game.join("Packs"));
        let gd = game_dir_of(&packs);
        assert_eq!(wine_prefix_of(&gd), Some(home.join(".wine")));
        assert_eq!(p.user_dirs(Some(&gd)), vec![user, other]);
        assert_eq!(p.lightmap_cache_dirs(&gd), vec![gd.join("GameData").join("LightmapsCache"), pd_cache]);

        let ov: HashMap<&str, OsString> =
            [("HOME", home.into_os_string()), ("TMF_USER_DIR", "/mine".into())].into();
        assert_eq!(probe_with(Os::Unix, &ov, &cfg).user_dirs(Some(&gd)), vec![PathBuf::from("/mine")]);
    }

    #[test]
    fn plain_install_copy_on_a_mac() {
        let t = Tmp::new("mac-copy");
        let home = t.mk("home");
        let game = t.mk("home/Library/Application Support/tmnf-rust/TmUnitedForever");
        std::fs::create_dir_all(game.join("Packs")).unwrap();
        std::fs::write(game.join("Packs").join("packlist.dat"), b"x").unwrap();
        let user = t.mk("home/Documents/TrackMania");
        let cfg = Config::default();
        let vars: HashMap<&str, OsString> = [("HOME", home.into_os_string())].into();
        let p = probe_with(Os::Mac, &vars, &cfg);
        assert_eq!(p.find_packs(), Some(game.join("Packs")));
        assert_eq!(p.user_dirs_for_packs(None), vec![user]);
    }

    #[test]
    fn explicit_packs_pick_the_user_folder_of_their_prefix() {
        let t = Tmp::new("explicit");
        let home = t.mk("home");
        let game = t.mk("mnt/games/tm/drive_c/TmUnitedForever");
        std::fs::create_dir_all(game.join("Packs")).unwrap();
        std::fs::write(game.join("Packs").join("packlist.dat"), b"x").unwrap();
        let user = t.mk("mnt/games/tm/drive_c/users/me/Documents/TrackMania");
        let cfg = Config::default();
        let vars: HashMap<&str, OsString> = [("HOME", home.into_os_string())].into();
        let p = probe_with(Os::Unix, &vars, &cfg);
        assert!(p.user_dirs_for_packs(None).is_empty(), "prefix outside the search roots");
        assert_eq!(p.user_dirs_for_packs(Some(&game.join("Packs"))), vec![user]);
    }

    #[test]
    fn steam_library_with_native_install_and_proton_prefix() {
        let t = Tmp::new("steam");
        let home = t.mk("home");
        let steam = t.mk("home/.local/share/Steam/steamapps");
        let lib2 = t.mk("lib2");
        std::fs::write(
            steam.join("libraryfolders.vdf"),
            format!("\"libraryfolders\"\n{{\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", lib2.display()),
        )
        .unwrap();
        let game = t.mk("lib2/steamapps/common/TrackMania Nations Forever/packs");
        std::fs::write(game.join("PackList.dat"), b"x").unwrap();
        let pfx_user = t.mk("lib2/steamapps/compatdata/11020/pfx/drive_c/users/steamuser/Documents/TrackMania");

        let cfg = Config::default();
        let vars: HashMap<&str, OsString> = [("HOME", home.into_os_string())].into();
        let p = probe_with(Os::Unix, &vars, &cfg);
        let packs = p.find_packs().expect("packs in second Steam library");
        assert_eq!(file_name_lower(&game_dir_of(&packs)), "trackmania nations forever");
        assert_eq!(p.user_dirs(Some(&game_dir_of(&packs))), vec![pfx_user]);
    }

    #[test]
    fn explicit_and_configured_packs_win() {
        assert_eq!(find_packs(Some(Path::new("X:/packs"))), Some(PathBuf::from("X:/packs")));
        let t = Tmp::new("cfg");
        let packs = t.mk("custom/Packs");
        std::fs::write(packs.join("packlist.dat"), b"x").unwrap();
        let cfg = Config::parse(&format!("game_dir = '{}'", t.0.join("custom").display()));
        let vars = HashMap::new();
        let p = probe_with(Os::Unix, &vars, &cfg);
        assert_eq!(p.find_packs(), Some(packs));
        assert!(!is_packs_dir(&t.0));
    }

    #[test]
    fn windows_defaults_keep_the_old_locations() {
        let cfg = Config::default();
        let vars: HashMap<&str, OsString> = [("ProgramData", r"D:\PD".into())].into();
        let w = probe_with(Os::Windows, &vars, &cfg);
        let c = w.game_dir_candidates();
        assert_eq!(c[0], PathBuf::from(r"C:\Program Files (x86)").join("TmUnitedForever"));
        assert_eq!(c[1], PathBuf::from(r"C:\Program Files").join("TmUnitedForever"));
        assert_eq!(c[2], PathBuf::from(r"C:\Program Files (x86)").join("TmNationsForever"));
        let lm = w.lightmap_cache_dirs(Path::new("G"));
        assert_eq!(lm.last(), Some(&PathBuf::from(r"D:\PD").join("TrackMania").join("Cache")));
    }

    #[test]
    fn windows_finds_the_noted_folder_and_other_drives() {
        let cfg = Config::default();
        let vars = HashMap::new();
        let mut w = probe_with(Os::Windows, &vars, &cfg);
        let own = |g: &str| (g == "TmUnitedForever").then(|| PathBuf::from("R").join("My racing game"));
        w.installed = own;
        w.drives = || vec![PathBuf::from("D")];
        let c = w.game_dir_candidates();
        let at = |p: PathBuf| c.iter().position(|d| *d == p).unwrap_or_else(|| panic!("{} missing", p.display()));
        let (noted, nations) = (at(own("TmUnitedForever").unwrap()), at(PathBuf::from("D").join("TmNationsForever")));
        assert!(noted < nations, "United comes first whatever its folder is called");
        at(PathBuf::from("D").join("Games").join("TmUnitedForever"));
        at(PathBuf::from("D").join("Spiele").join("TmNationsForever"));
        // The other platforms ask neither.
        w.os = Os::Unix;
        assert!(!w.game_dir_candidates().iter().any(|d| d.starts_with("D") || d.starts_with("R")));
    }

    #[cfg(windows)]
    #[test]
    fn windows_has_a_fixed_drive() {
        assert!(fixed_drives().iter().any(|d| d.is_dir()));
        assert_eq!(installed_dir("no such game"), None);
    }

    #[test]
    fn vdf_and_prefix_helpers() {
        assert_eq!(vdf_paths("\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\"label\" \"\"\n"), vec![PathBuf::from(r"D:\SteamLibrary")]);
        assert_eq!(wine_prefix_of(Path::new("/h/.wine/drive_c/Program Files/X")), Some(PathBuf::from("/h/.wine")));
        assert_eq!(wine_prefix_of(Path::new("/opt/tm")), None);
    }

    #[test]
    fn public_api_reads_the_config_without_deadlock() {
        assert!(config_file().is_some());
        let _ = (data_dir(), cache_dir(), user_dirs(), packs_candidates(), fv_dist_dirs(), extract_dir());
    }

    #[test]
    fn resolve_ci_matches_each_component() {
        let t = Tmp::new("ci");
        std::fs::create_dir_all(t.0.join("GameData/Skins/Vehicles")).unwrap();
        std::fs::write(t.0.join("GameData/Skins/Vehicles/Ger.ZIP"), b"x").unwrap();
        let hit = resolve_ci(&t.0, r"gamedata\skins\VEHICLES\ger.zip").expect("found");
        assert_eq!(hit.canonicalize().unwrap(), t.0.join("GameData/Skins/Vehicles/Ger.ZIP").canonicalize().unwrap());
        assert!(resolve_ci(&t.0, r"GameData\Skins\Nope.zip").is_none());
        assert!(resolve_ci(&t.0, r"..\x").is_none());
        assert!(resolve_ci(&t.0, "C:/x").is_none());
        assert!(resolve_ci(&t.0, "").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn documents_known_folder_resolves() {
        let d = documents_dir().expect("Documents known folder");
        assert!(d.is_absolute());
    }
}
