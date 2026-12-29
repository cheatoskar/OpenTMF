//! Local player profiles: create, choose, rename; per profile the player settings (name, avatar, horn,
//! skins), the personal bests and the play statistics, all in our own data folder.
//!
//! The layer is a [`ProfileBackend`]: [`OfflineProfiles`] is the only source today. An online login would be
//! a second backend that maps an account to a local profile (same ids, same per-profile files), so nothing
//! above this module changes. The original game's profiles (`Documents\TrackMania\Profiles`) are read only
//! (`tmf-account`): names as import suggestions, the account state and the United entitlement for the account list.
//!
//! Layout below `<data dir>/profiles`: `index.txt` (active id, one `id<TAB>name` line per profile) and one
//! folder per profile with `profile.toml`, `records/` and `stats.txt`. The profile that existed before this
//! layer (`default`) keeps its records and statistics where they always were (`<data dir>/records`,
//! `<data dir>/stats.txt`): nothing is moved or deleted.

use std::path::{Path, PathBuf};
use tmf_ui::settings::Profile;

pub const DEFAULT_ID: &str = "default";
pub const MAX_NAME_CHARS: usize = 24;
/// Name of the profile before the original's profiles are known (`Profile::default`).
const PLACEHOLDER_NAME: &str = "Player";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Offline,
    #[allow(dead_code)]
    Online,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileInfo {
    pub id: String,
    pub name: String,
    pub source: SourceKind,
    /// File name (up to `.Profile`) of the original game's profile this one was taken over from; links the
    /// account of that profile to this one even when the player name differs from the file name.
    pub original: Option<String>,
    /// The name with its colour codes (`$09f`), when it has some: `name` itself stays the plain identity
    /// (account link, uniqueness, folder id). Shown coloured by the menu ([`coded_of`]).
    pub coded: Option<String>,
}

pub trait ProfileBackend: Send {
    #[allow(dead_code)]
    fn kind(&self) -> SourceKind;
    fn list(&self) -> Vec<ProfileInfo>;
    fn active(&self) -> String;
    fn set_active(&mut self, id: &str) -> Result<(), String>;
    fn create(&mut self, name: &str) -> Result<ProfileInfo, String>;
    fn rename(&mut self, id: &str, name: &str) -> Result<(), String>;
    fn remove(&mut self, id: &str) -> Result<(), String>;
    fn load(&self, id: &str) -> Option<Profile>;
    fn save(&mut self, id: &str, profile: &Profile) -> Result<(), String>;
    /// Personal bests of the profile (`None`: nothing is stored, automated runs).
    fn records_dir(&self, id: &str) -> Option<PathBuf>;
    fn stats_file(&self, id: &str) -> Option<PathBuf>;
}

/// Test hook `TMF_LOCAL_PROFILES`: an automated run uses the profiles and party seats of the scratch folder
/// `TMF_DATA_DIR`.
pub fn scratch_profiles() -> bool {
    std::env::var_os("TMF_LOCAL_PROFILES").is_some() && std::env::var_os("TMF_DATA_DIR").is_some()
}

/// Trimmed name or the reason it is not allowed.
pub fn clean_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("Name missing".into());
    }
    if n.chars().count() > MAX_NAME_CHARS {
        return Err(format!("Name has more than {MAX_NAME_CHARS} characters"));
    }
    if n.chars().any(char::is_control) {
        return Err("Name contains control characters".into());
    }
    Ok(n.to_string())
}

/// Folder-safe id of a name: lower-case letters and digits, `-` between; `p` if nothing is left.
fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s = s.trim_end_matches('-');
    if s.is_empty() { "p".into() } else { s.chars().take(32).collect() }
}

pub struct OfflineProfiles {
    /// `<data dir>/profiles`; `None`: everything stays in memory (automated runs never write).
    root: Option<PathBuf>,
    /// Where the pre-profile records and statistics live, for [`DEFAULT_ID`].
    legacy: Option<PathBuf>,
    entries: Vec<ProfileInfo>,
    active: String,
    /// No index existed at open: the first start, the one moment the original's profiles are taken over.
    fresh: bool,
}

impl OfflineProfiles {
    /// Opens the index under `root` (`legacy` = the data dir); a missing index starts with the `default`
    /// profile named `default_name`. On that first start the original's profiles are taken over
    /// ([`OfflineProfiles::seed`]).
    pub fn open(root: Option<PathBuf>, legacy: Option<PathBuf>, default_name: &str) -> OfflineProfiles {
        Self::open_with(root, legacy, default_name, || original_seeds(&tmf_paths::user_dirs_for(None)))
    }

    /// [`OfflineProfiles::open`] with the source of the original's profiles given (`Vec::new` for none).
    pub fn open_with(root: Option<PathBuf>, legacy: Option<PathBuf>, default_name: &str, originals: impl FnOnce() -> Vec<OriginalSeed>) -> OfflineProfiles {
        let text = root.as_ref().and_then(|r| std::fs::read_to_string(r.join("index.txt")).ok()).unwrap_or_default();
        let (entries, active) = parse_index(&text);
        let fresh = entries.is_empty();
        let mut p = OfflineProfiles { root, legacy, entries, active, fresh };
        if p.entries.is_empty() {
            let name = clean_name(default_name).unwrap_or_else(|_| PLACEHOLDER_NAME.into());
            p.entries.push(ProfileInfo { id: DEFAULT_ID.into(), name, source: SourceKind::Offline, original: None, coded: None });
            p.active = DEFAULT_ID.into();
        }
        if !p.entries.iter().any(|e| e.id == p.active) {
            p.active = p.entries[0].id.clone();
        }
        p.publish_coded();
        if p.is_fresh() {
            let seeds = originals();
            if let Some(taken) = p.seed(&seeds) {
                *SEEDED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(taken);
            }
        }
        p
    }

    /// First start with a writable data folder (never in automated runs).
    pub fn is_fresh(&self) -> bool {
        self.fresh && self.root.is_some()
    }

    /// Takes over the original's profiles on the first start: the placeholder `default` profile (it owns the
    /// records that exist from before profiles) becomes the original profile used last, the others are added.
    /// A default profile the player already renamed keeps its name and the original's profiles are all added.
    /// Returns the seed the default profile took over; `None` when it kept its own.
    pub fn seed(&mut self, seeds: &[OriginalSeed]) -> Option<OriginalSeed> {
        if !self.is_fresh() || seeds.is_empty() {
            return None;
        }
        self.fresh = false;
        let placeholder = self.entries[0].name == PLACEHOLDER_NAME;
        let taken = placeholder.then(|| seeds[0].clone());
        if let Some(t) = &taken {
            if let Ok(first) = clean_name(&t.name) {
                self.entries[0].name = first;
            }
            self.entries[0].original = Some(t.original.clone()).filter(|o| !o.is_empty());
            self.entries[0].coded = t.coded.clone();
        }
        for s in seeds.iter().skip(usize::from(taken.is_some())) {
            let Ok(info) = self.create(&s.name) else { continue };
            if let Some(e) = self.entries.iter_mut().find(|e| e.id == info.id) {
                e.original = Some(s.original.clone()).filter(|o| !o.is_empty());
                e.coded = s.coded.clone();
            }
            let _ = self.save(&info.id, &s.to_profile(s.coded.as_deref().unwrap_or(&info.name)));
        }
        let _ = self.write_index();
        taken
    }

    /// Updates the registry for the names of this list; names of profiles that were renamed or removed are
    /// dropped by [`OfflineProfiles::forget_coded`].
    fn publish_coded(&self) {
        let mut rows = CODED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for e in &self.entries {
            let key = e.name.to_ascii_lowercase();
            rows.retain(|(k, _)| *k != key);
            if let Some(c) = &e.coded {
                rows.push((key, c.clone()));
            }
        }
    }

    fn forget_coded(name: &str) {
        let key = name.to_ascii_lowercase();
        CODED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|(k, _)| *k != key);
    }

    fn dir(&self, id: &str) -> Option<PathBuf> {
        let ok = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        ok.then(|| self.root.as_ref().map(|r| r.join(id))).flatten()
    }

    fn write_index(&self) -> Result<(), String> {
        let Some(root) = &self.root else { return Ok(()) };
        std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
        let mut t = format!("active={}\n", self.active);
        for e in &self.entries {
            match (&e.original, &e.coded) {
                (o, Some(c)) => t.push_str(&format!("{}\t{}\t{}\t{c}\n", e.id, e.name, o.as_deref().unwrap_or(""))),
                (Some(o), None) => t.push_str(&format!("{}\t{}\t{o}\n", e.id, e.name)),
                (None, None) => t.push_str(&format!("{}\t{}\n", e.id, e.name)),
            }
        }
        self.publish_coded();
        let tmp = root.join("index.txt.tmp");
        std::fs::write(&tmp, t).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, root.join("index.txt")).map_err(|e| format!("index.txt: {e}"))
    }
}

fn parse_index(text: &str) -> (Vec<ProfileInfo>, String) {
    let mut entries: Vec<ProfileInfo> = Vec::new();
    let mut active = String::new();
    for line in text.lines() {
        if let Some(a) = line.strip_prefix("active=") {
            active = a.trim().to_string();
        } else if let mut cols = line.split('\t')
            && let (Some(id), Some(name)) = (cols.next(), cols.next())
            && !id.is_empty()
            && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !entries.iter().any(|e| e.id == id)
            && let Ok(name) = clean_name(name)
        {
            let original = cols.next().filter(|o| !o.is_empty()).map(str::to_string);
            let coded = cols.next().filter(|c| !c.is_empty()).map(str::to_string);
            entries.push(ProfileInfo { id: id.to_string(), name, source: SourceKind::Offline, original, coded });
        }
    }
    (entries, active)
}

impl ProfileBackend for OfflineProfiles {
    fn kind(&self) -> SourceKind {
        SourceKind::Offline
    }

    fn list(&self) -> Vec<ProfileInfo> {
        self.entries.clone()
    }

    fn active(&self) -> String {
        self.active.clone()
    }

    fn set_active(&mut self, id: &str) -> Result<(), String> {
        if !self.entries.iter().any(|e| e.id == id) {
            return Err(format!("Profile {id} does not exist"));
        }
        self.active = id.to_string();
        self.write_index()
    }

    fn create(&mut self, name: &str) -> Result<ProfileInfo, String> {
        let name = clean_name(name)?;
        if self.entries.iter().any(|e| e.name.eq_ignore_ascii_case(&name)) {
            return Err("A profile with this name already exists".into());
        }
        let base = slug(&name);
        let mut id = base.clone();
        let mut n = 2;
        while self.entries.iter().any(|e| e.id == id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        let info = ProfileInfo { id, name, source: SourceKind::Offline, original: None, coded: None };
        self.entries.push(info.clone());
        self.write_index()?;
        Ok(info)
    }

    fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = clean_name(name)?;
        if self.entries.iter().any(|e| e.id != id && e.name.eq_ignore_ascii_case(&name)) {
            return Err("A profile with this name already exists".into());
        }
        let e = self.entries.iter_mut().find(|e| e.id == id).ok_or_else(|| format!("Profile {id} does not exist"))?;
        Self::forget_coded(&e.name);
        e.name = name;
        e.coded = None;
        self.write_index()
    }

    /// Takes the profile out of the list. Its files stay on disk (records are the player's data).
    fn remove(&mut self, id: &str) -> Result<(), String> {
        if self.entries.len() <= 1 {
            return Err("The last profile stays".into());
        }
        let before = self.entries.len();
        if let Some(e) = self.entries.iter().find(|e| e.id == id) {
            Self::forget_coded(&e.name);
        }
        self.entries.retain(|e| e.id != id);
        if self.entries.len() == before {
            return Err(format!("Profile {id} does not exist"));
        }
        if self.active == id {
            self.active = self.entries[0].id.clone();
        }
        self.write_index()
    }

    fn load(&self, id: &str) -> Option<Profile> {
        let text = std::fs::read_to_string(self.dir(id)?.join("profile.toml")).ok()?;
        Profile::from_toml(&text).ok()
    }

    fn save(&mut self, id: &str, profile: &Profile) -> Result<(), String> {
        let Some(dir) = self.dir(id) else { return Ok(()) };
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let text = profile.to_toml()?;
        let tmp = dir.join("profile.toml.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, dir.join("profile.toml")).map_err(|e| format!("profile.toml: {e}"))
    }

    fn records_dir(&self, id: &str) -> Option<PathBuf> {
        self.root.as_ref()?;
        if id == DEFAULT_ID {
            return self.legacy.as_ref().map(|d| d.join("records"));
        }
        self.dir(id).map(|d| d.join("records"))
    }

    fn stats_file(&self, id: &str) -> Option<PathBuf> {
        self.root.as_ref()?;
        if id == DEFAULT_ID {
            return self.legacy.as_ref().map(|d| d.join("stats.txt"));
        }
        self.dir(id).map(|d| d.join("stats.txt"))
    }
}

/// Coloured names by lower-case plain name, kept in step with the index. The menu receives profile rows from
/// `main.rs` with the plain name only; it asks here for the coloured one.
static CODED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// The name with its colour codes for the profile shown as `name`, if it has codes.
pub fn coded_of(name: &str) -> Option<String> {
    let key = name.to_ascii_lowercase();
    CODED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().find(|(k, _)| *k == key).map(|(_, c)| c.clone())
}

/// What the default profile took over from the original on this start; the menu hands it to the app once
/// ([`take_seeded`]), because the app's own copy of the active profile was loaded before.
static SEEDED: std::sync::Mutex<Option<OriginalSeed>> = std::sync::Mutex::new(None);

pub fn take_seeded() -> Option<OriginalSeed> {
    SEEDED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
}

/// What the original's profile file gives a local profile: name, avatar, horn and chosen skins.
/// Account fields (login, key, password) are never part of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OriginalSeed {
    /// Player name shown for the profile: the nickname of the player's newest replay, else the file name.
    pub name: String,
    /// File name of the original profile (up to `.Profile`).
    pub original: String,
    /// `name` with its colour codes, when the nickname has some.
    pub coded: Option<String>,
    pub avatar: String,
    pub horn: String,
    /// Vehicle folder (`StadiumCar`) to skin file (`GER.zip`).
    pub skins: std::collections::BTreeMap<String, String>,
    /// The options of the advanced profile page as the file stores them.
    pub advanced: tmf_account::advanced::Advanced,
}

impl OriginalSeed {
    pub fn to_profile(&self, nickname: &str) -> Profile {
        let mut p = Profile { nickname: nickname.to_string(), avatar: self.avatar.clone(), horn: self.horn.clone(), skins: self.skins.clone(), ..Profile::default() };
        self.apply_advanced(&mut p);
        p
    }

    /// The stored options of the advanced page replace ours; options the file lacks keep their value.
    pub fn apply_advanced(&self, p: &mut Profile) {
        let a = &self.advanced;
        for (from, to) in [
            (a.ask_opponents, &mut p.solo_opponents),
            (a.avatars, &mut p.show_avatars),
            (a.chat, &mut p.chat),
            (a.car_skin_geom, &mut p.custom_car_models),
            (a.unlimited_horns, &mut p.unlimited_horns),
        ] {
            if let Some(v) = from {
                *to = v;
            }
        }
        if let Some(rgb) = a.trail_rgb {
            p.trail_hue = tmf_account::advanced::hue(rgb);
        }
    }
}

/// Every length-prefixed string of a profile body that starts with `prefix` and ends with one of `exts`
/// (compared case-insensitively), as stored.
fn body_strings(body: &[u8], prefix: &str, exts: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 4 < body.len() {
        let n = u32::from_le_bytes([body[i], body[i + 1], body[i + 2], body[i + 3]]) as usize;
        if (prefix.len()..256).contains(&n)
            && let Some(s) = body.get(i + 4..i + 4 + n).and_then(|b| std::str::from_utf8(b).ok())
        {
            let l = s.to_ascii_lowercase();
            if l.starts_with(prefix) && exts.iter().any(|e| l.ends_with(e)) {
                out.push(s.to_string());
                i += 4 + n;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn seed_of(profile: &tmf_account::OriginalProfile) -> OriginalSeed {
    let body = std::fs::read(&profile.file).ok().and_then(|b| tmf_account::gbx::Container::parse(&b)?.body()).unwrap_or_default();
    let first = |prefix: &str, exts: &[&str]| body_strings(&body, prefix, exts).into_iter().next().unwrap_or_default();
    let skins = seed_skins(&body);
    let advanced = std::fs::read(&profile.file).ok().and_then(|b| tmf_account::advanced::read(&b)).unwrap_or_default();
    OriginalSeed {
        advanced,
        coded: None,
        name: profile.name.clone(),
        original: profile.name.clone(),
        avatar: first("skins\\avatars\\", &[".dds", ".tga", ".png", ".jpg"]),
        horn: first("skins\\horns\\", &[".wav", ".ogg"]),
        skins,
    }
}

/// Chosen skin per vehicle in a profile body, as the vehicle entry names it. A skin of another folder (`CarCommon`)
/// keeps that folder in the value (see `skin_rel`).
fn seed_skins(body: &[u8]) -> std::collections::BTreeMap<String, String> {
    let mut skins = std::collections::BTreeMap::new();
    for folder in VEHICLE_IDS {
        let Some(path) = profile_skin(body, folder) else { continue };
        let parts: Vec<&str> = path.split('\\').collect();
        let (Some(file), Some(dir)) = (parts.last(), parts.get(2)) else { continue };
        let value = if parts.len() == 4 && dir.eq_ignore_ascii_case(folder) { file.to_string() } else { format!("{dir}\\{file}") };
        skins.insert(folder.to_string(), value);
    }
    skins
}

/// Newest replays of the user folders first (`Tracks\\Replays`, three levels), at most `limit`.
#[cfg(feature = "fv")]
fn newest_replays(user_dirs: &[PathBuf], limit: usize) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: u32, out: &mut Vec<(std::time::SystemTime, PathBuf)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let path = e.path();
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                if depth > 0 {
                    walk(&path, depth - 1, out);
                }
            } else if path.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx")
                && let Ok(t) = meta.modified()
            {
                out.push((t, path));
            }
        }
    }
    let mut files = Vec::new();
    for d in user_dirs {
        walk(&tmf_paths::child_ci(&tmf_paths::child_ci(d, "Tracks"), "Replays"), 3, &mut files);
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.into_iter().take(limit).map(|f| f.1).collect()
}

/// `(login, nickname)` pairs of the newest own replays: the profile file stores no readable nickname in its header,
/// the replays a player recorded carry it.
#[cfg(feature = "fv")]
fn replay_nicknames(user_dirs: &[PathBuf]) -> Vec<(String, String)> {
    newest_replays(user_dirs, 120)
        .iter()
        .filter_map(|p| tmf_replay::ReplayFile::read_path(p).ok())
        .filter_map(|f| f.info.map(|i| (i.login, i.nickname)))
        .filter(|(l, n)| !l.is_empty() && !n.is_empty())
        .collect()
}

#[cfg(not(feature = "fv"))]
fn replay_nicknames(_: &[PathBuf]) -> Vec<(String, String)> {
    Vec::new()
}

/// Display name of an original profile: its nickname from the newest replay recorded under its file name or its
/// account login (colour codes stripped), else the file name; second the nickname with its codes, when it has
/// some and the plain name is all of it (a truncated name keeps no codes).
fn display_name(profile: &tmf_account::OriginalProfile, nicks: &[(String, String)]) -> (String, Option<String>) {
    let logins = [Some(profile.name.as_str()), profile.login.as_ref().map(|l| l.expose())];
    // Nicknames of replays can start with a byte order mark.
    let nick = nicks.iter().find(|(l, _)| logins.iter().flatten().any(|m| m.eq_ignore_ascii_case(l))).map(|(_, n)| n.replace('\u{feff}', ""));
    let nick = nick.as_deref().map(str::trim);
    let plain = nick
        .map(tmf_ui::colorcode::strip)
        .and_then(|n| clean_name(&n.chars().take(MAX_NAME_CHARS).collect::<String>()).ok());
    match (nick, plain) {
        (Some(n), Some(p)) => {
            let coded = (n.contains('$') && tmf_ui::colorcode::strip(n) == p && n.chars().count() <= 8 * MAX_NAME_CHARS && !n.chars().any(char::is_control))
                .then(|| n.to_string());
            (p, coded)
        }
        _ => (profile.name.clone(), None),
    }
}

/// The original's score table (`Scores\<name>.Scores.Gbx`) of a local profile: the original profile it was taken
/// over from, else the original profile of the same name. Read only.
pub fn original_scores(info: &ProfileInfo) -> Option<tmf_account::scores::PlayerScores> {
    let dirs = tmf_paths::user_dirs_for(None);
    let name = info.original.as_deref().unwrap_or(&info.name);
    let file = tmf_account::scores::PlayerScores::file_for(&dirs, name)?;
    tmf_account::scores::PlayerScores::read(&file)
}

/// The original's profiles as seeds, the one saved last first (the original writes the profile on leaving).
/// Variants of one name (`-e`) count once; the plain file wins.
pub fn original_seeds(user_dirs: &[PathBuf]) -> Vec<OriginalSeed> {
    let mut found: Vec<(std::time::SystemTime, tmf_account::OriginalProfile)> = tmf_account::profiles::list(user_dirs)
        .into_iter()
        .map(|p| (std::fs::metadata(&p.file).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
        .collect();
    found.sort_by_key(|(t, p)| (p.variant, std::cmp::Reverse(*t)));
    let mut unique: Vec<(std::time::SystemTime, tmf_account::OriginalProfile)> = Vec::new();
    for f in found {
        if !unique.iter().any(|u| u.1.name.eq_ignore_ascii_case(&f.1.name)) {
            unique.push(f);
        }
    }
    unique.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    let nicks = replay_nicknames(user_dirs);
    let mut out: Vec<OriginalSeed> = Vec::new();
    for (_, p) in &unique {
        let mut seed = seed_of(p);
        seed.original = p.name.clone();
        (seed.name, seed.coded) = display_name(p, &nicks);
        // Two profiles of one player show one nickname: the later one keeps its file name.
        if out.iter().any(|o| o.name.eq_ignore_ascii_case(&seed.name)) {
            seed.name = p.name.clone();
            seed.coded = None;
        }
        out.push(seed);
    }
    out
}

/// Names of the original game's profiles (`Profiles\<name>.Profile.Gbx` and its variants, names only), as
/// suggestions for new local profiles. Names already used as a local profile name are left out.
pub fn import_suggestions(user_dirs: &[PathBuf], taken: &[ProfileInfo]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in tmf_account::profiles::list(user_dirs) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&p.name)) && !taken.iter().any(|t| t.name.eq_ignore_ascii_case(&p.name)) {
            out.push(p.name);
        }
    }
    out.sort_by_key(|s| s.to_ascii_lowercase());
    out
}

/// What the original would offer here (United or Nations) and its profiles with their account state, linked to the
/// local profiles by name. Read only.
#[allow(dead_code)]
pub fn original_accounts(packs: Option<&Path>, local: &[ProfileInfo]) -> (tmf_account::Entitlement, Vec<tmf_account::AccountEntry>) {
    let Some(packs) = packs else { return (tmf_account::Entitlement::from_parts(tmf_account::InstallKind::Unknown, None), Vec::new()) };
    accounts_in(&tmf_paths::game_dir_of(packs), &tmf_paths::user_dirs_for(Some(packs)), local)
}

fn accounts_in(game_dir: &Path, user_dirs: &[PathBuf], local: &[ProfileInfo]) -> (tmf_account::Entitlement, Vec<tmf_account::AccountEntry>) {
    let refs: Vec<tmf_account::LocalProfile> = local.iter().map(|p| tmf_account::LocalProfile { id: &p.id, name: &p.name }).collect();
    let (ent, mut list) = tmf_account::load(game_dir, user_dirs, &refs);
    // A profile taken over from the original keeps showing that profile's account under its own (nickname) name.
    for a in &mut list {
        if let Some(l) = local.iter().find(|l| l.original.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(&a.profile.name))) {
            a.display_name = l.name.clone();
            a.local_id = Some(l.id.clone());
        }
    }
    (ent, list)
}

/// `(name, login)` of the original's profiles that carry an online login, for display only (never stored or logged).
pub fn account_logins(accounts: &[tmf_account::AccountEntry]) -> Vec<(String, String)> {
    accounts
        .iter()
        .filter_map(|a| a.profile.login.as_ref().map(|l| (a.display_name.clone(), l.expose().to_string())))
        .filter(|(_, l)| !l.is_empty())
        .collect()
}

/// The edition the original would run as on this install (no profile needed).
#[allow(dead_code)]
pub fn entitlement(packs: Option<&Path>) -> tmf_account::Entitlement {
    original_accounts(packs, &[]).0
}

/// Vehicle Ids as the profile names its per-vehicle skin entries.
pub(crate) const VEHICLE_IDS: [&str; 7] = ["American", "Rally", "SnowCar", "SportCar", "CoastCar", "BayCar", "StadiumCar"];

/// The skin of `folder`'s vehicle in a decompressed profile body. Each vehicle entry is its Id (`CoastCar`), two
/// more Ids (collection, author) and the length-prefixed path, which may lie in another folder: `CarCommon` skins
/// serve every vehicle (e.g. `CoastCar` -> `Skins\Vehicles\CarCommon\<name>.zip`). Without such an
/// entry, the first path below the vehicle's own folder.
pub(crate) fn profile_skin(body: &[u8], folder: &str) -> Option<String> {
    let paths: Vec<(usize, String)> = (0..body.len().saturating_sub(4))
        .filter_map(|i| {
            let n = u32::from_le_bytes(body[i..i + 4].try_into().ok()?) as usize;
            let s = body.get(i + 4..i + 4 + n).filter(|_| (16..256).contains(&n))?;
            let s = std::str::from_utf8(s).ok()?;
            let l = s.to_ascii_lowercase();
            (l.starts_with("skins\\vehicles\\") && l.ends_with(".zip")).then(|| (i, s.to_string()))
        })
        .collect();
    let owner = |at: usize| {
        let window = &body[at.saturating_sub(48)..at];
        VEHICLE_IDS
            .iter()
            .filter_map(|v| {
                let mut pat = (v.len() as u32).to_le_bytes().to_vec();
                pat.extend(v.as_bytes());
                window.windows(pat.len()).rposition(|w| w == pat.as_slice()).map(|p| (p, *v))
            })
            .max_by_key(|(p, _)| *p)
            .map(|(_, v)| v)
    };
    let prefix = format!("skins\\vehicles\\{}\\", folder.to_ascii_lowercase());
    paths
        .iter()
        .find(|(at, _)| owner(*at).is_some_and(|v| v.eq_ignore_ascii_case(folder)))
        .or_else(|| paths.iter().find(|(_, s)| s.to_ascii_lowercase().starts_with(&prefix)))
        .map(|(_, s)| s.clone())
}

/// Folder of the skins that serve every vehicle.
pub const COMMON_SKIN_FOLDER: &str = "CarCommon";

/// Path components below `Skins\Vehicles` of a chosen skin: a plain file name lies in the vehicle's `folder`, a
/// value with a separator (`CarCommon\<file>`) names its own folder.
#[cfg(any(feature = "fv", test))]
pub fn skin_rel(folder: &str, value: &str) -> Vec<String> {
    let parts: Vec<String> = value.split(['\\', '/']).filter(|c| !c.is_empty()).map(str::to_string).collect();
    if parts.len() > 1 { parts } else { vec![folder.to_string(), value.to_string()] }
}

/// Name shown for a skin entry: the file name up to the first dot, without folder.
pub fn skin_title(value: &str) -> &str {
    let name = value.rsplit(['\\', '/']).next().unwrap_or(value);
    name.split('.').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    #[test]
    fn seed_files_common_skins_under_their_vehicle() {
        let lp = |s: &str| {
            let mut v = (s.len() as u32).to_le_bytes().to_vec();
            v.extend(s.as_bytes());
            v
        };
        let mut body = Vec::new();
        for (id, path) in [("CoastCar", r"Skins\Vehicles\CarCommon\Some Body.zip"), ("BayCar", r"Skins\Vehicles\BayCar\U_Red.zip")] {
            for part in [id, "Stadium", "Nadeo", path] {
                body.extend(lp(part));
            }
        }
        let skins = seed_skins(&body);
        assert_eq!(skins.get("CoastCar").map(String::as_str), Some(r"CarCommon\Some Body.zip"));
        assert_eq!(skins.get("BayCar").map(String::as_str), Some("U_Red.zip"));
        assert_eq!(skins.len(), 2);
    }

    #[test]
    fn skin_values_name_their_folder_only_for_common_skins() {
        use super::{skin_rel, skin_title};
        assert_eq!(skin_rel("CoastCar", "Red.zip"), ["CoastCar", "Red.zip"]);
        assert_eq!(skin_rel("CoastCar", r"CarCommon\Red.zip"), ["CarCommon", "Red.zip"]);
        assert_eq!(skin_title(r"CarCommon\Red.v2.zip"), "Red");
    }

    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tmf-profiles-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn first_start_has_the_default_profile_on_the_legacy_paths() {
        let d = tmp("first");
        let p = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "Oskar", Vec::new);
        assert_eq!(p.list(), [ProfileInfo { id: DEFAULT_ID.into(), name: "Oskar".into(), source: SourceKind::Offline, original: None, coded: None }]);
        assert_eq!(p.active(), DEFAULT_ID);
        assert_eq!(p.records_dir(DEFAULT_ID), Some(d.join("records")));
        assert_eq!(p.stats_file(DEFAULT_ID), Some(d.join("stats.txt")));
    }

    /// The launcher finds the records of the active profile without this module.
    #[test]
    fn the_shared_reader_agrees_on_the_active_profile() {
        let d = tmp("active");
        let mut p = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "Oskar", Vec::new);
        let read = || tmf_library::bests::ActiveProfile::read(&d);
        assert_eq!(Some(read().records), p.records_dir(DEFAULT_ID));
        let new = p.create("Ann B").unwrap();
        p.set_active(&new.id).unwrap();
        assert_eq!((Some(read().records), read().original), (p.records_dir(&new.id), Some("Ann B".into())));
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn bs(s: &str) -> String {
        s.replace('/', &char::from(92).to_string())
    }

    fn seed(name: &str, avatar: &str) -> OriginalSeed {
        OriginalSeed { name: name.into(), original: name.into(), avatar: bs(avatar), ..OriginalSeed::default() }
    }

    #[test]
    fn first_start_takes_over_the_originals_profiles() {
        let d = tmp("seed");
        let mut p = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "Player", Vec::new);
        assert!(p.is_fresh());
        let taken = p.seed(&[seed("Zed", "Skins/Avatars/Flags/GER.dds"), seed("Amy", ""), seed("zed", "")]);
        assert_eq!(taken.map(|t| t.avatar), Some(bs("Skins/Avatars/Flags/GER.dds")));
        let names: Vec<String> = p.list().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Zed", "Amy"]);
        assert_eq!(p.active(), DEFAULT_ID);
        assert_eq!(p.load("amy").map(|x| x.nickname), Some("Amy".into()));
        // The index exists now: the next start takes nothing over.
        let q = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "ignored", || panic!("not fresh"));
        assert_eq!(q.list().len(), 2);
        assert!(!q.is_fresh());
    }

    #[test]
    fn a_renamed_default_profile_keeps_its_name() {
        let d = tmp("seed-renamed");
        let mut p = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "Mine", Vec::new);
        assert!(p.seed(&[seed("Zed", ""), seed("Amy", "")]).is_none());
        let names: Vec<String> = p.list().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Mine", "Zed", "Amy"]);
    }

    #[test]
    fn automated_runs_take_nothing_over() {
        let p = OfflineProfiles::open_with(None, None, "Player", || panic!("never read"));
        assert_eq!(p.list().len(), 1);
        assert!(!p.is_fresh());
    }

    #[test]
    fn body_strings_find_skin_paths() {
        let lp = |s: &str| {
            let mut v = (s.len() as u32).to_le_bytes().to_vec();
            v.extend_from_slice(s.as_bytes());
            v
        };
        let mut body = vec![9, 9, 9];
        body.extend(lp(&bs("Skins/Vehicles/StadiumCar/GER.zip")));
        body.extend(lp(&bs("Skins/Horns/hornA1.wav")));
        assert_eq!(body_strings(&body, &bs("skins/vehicles/"), &[".zip"]), [bs("Skins/Vehicles/StadiumCar/GER.zip")]);
        assert_eq!(body_strings(&body, &bs("skins/horns/"), &[".wav"]), [bs("Skins/Horns/hornA1.wav")]);
    }

    #[test]
    fn create_rename_choose_and_persist() {
        let d = tmp("crud");
        let mut p = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "A", Vec::new);
        let b = p.create("Bea M\u{fc}ller").unwrap();
        assert_eq!(b.id, "bea-m-ller");
        assert!(p.create("bea m\u{fc}ller").is_err(), "names are unique");
        assert!(p.create("  ").is_err() && p.create("a\tb").is_err() && p.create(&"x".repeat(25)).is_err());
        p.set_active(&b.id).unwrap();
        p.rename(&b.id, "Bea").unwrap();
        assert_eq!(p.records_dir(&b.id), Some(d.join("profiles").join("bea-m-ller").join("records")));
        let q = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "ignored", Vec::new);
        assert_eq!(q.active(), b.id);
        assert_eq!(q.list().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["A", "Bea"]);
    }

    #[test]
    fn same_slug_gets_a_number_and_the_last_profile_stays() {
        let d = tmp("slug");
        let mut p = OfflineProfiles::open_with(Some(d.join("profiles")), None, "x", Vec::new);
        let a = p.create("A!").unwrap();
        let b = p.create("A?").unwrap();
        assert_eq!((a.id.as_str(), b.id.as_str()), ("a", "a-2"));
        p.remove("a").unwrap();
        p.remove("a-2").unwrap();
        assert!(p.remove(DEFAULT_ID).is_err());
        assert_eq!(p.active(), DEFAULT_ID);
    }

    #[test]
    fn profile_data_round_trips_per_profile() {
        let d = tmp("data");
        let mut p = OfflineProfiles::open_with(Some(d.join("profiles")), None, "x", Vec::new);
        let b = p.create("B").unwrap();
        let pr = Profile { nickname: "B".into(), trail_hue: 0.9, ..Profile::default() };
        p.save(&b.id, &pr).unwrap();
        assert_eq!(p.load(&b.id), Some(pr));
        assert_eq!(p.load("nope"), None);
    }

    #[test]
    fn memory_only_without_a_root() {
        let mut p = OfflineProfiles::open(None, None, "x");
        let b = p.create("B").unwrap();
        p.set_active(&b.id).unwrap();
        assert_eq!(p.records_dir(&b.id), None);
        assert_eq!(p.stats_file(DEFAULT_ID), None);
    }

    #[test]
    fn import_suggestions_list_logins_without_the_taken_ones() {
        let d = tmp("imp");
        let pr = d.join("Profiles");
        std::fs::create_dir_all(&pr).unwrap();
        for f in ["zed.Profile.Gbx", "amy.profile.gbx", "readme.txt"] {
            std::fs::write(pr.join(f), b"").unwrap();
        }
        let taken = [ProfileInfo { id: "z".into(), name: "ZED".into(), source: SourceKind::Offline, original: None, coded: None }];
        assert_eq!(import_suggestions(&[d.clone()], &taken), ["amy"]);
    }

    #[test]
    fn original_accounts_link_by_name_and_give_the_install_status() {
        let d = tmp("acc");
        let (game, user) = (d.join("game"), d.join("user"));
        std::fs::create_dir_all(game.join("Packs")).unwrap();
        std::fs::create_dir_all(user.join("Profiles")).unwrap();
        std::fs::write(game.join("Nadeo.ini"), "[TmForever]\nDistro=Z\n").unwrap();
        std::fs::write(user.join("Profiles").join("Eve.Profile.Gbx"), b"").unwrap();
        let local = [ProfileInfo { id: "eve".into(), name: "eve".into(), source: SourceKind::Offline, original: None, coded: None }];
        let (ent, rows) = accounts_in(&game, std::slice::from_ref(&user), &local);
        assert!(!ent.united());
        assert_eq!((rows.len(), rows[0].local_id.as_deref(), rows[0].profile.readable), (1, Some("eve"), false));
        assert_eq!(original_accounts(None, &local).1.len(), 0);
        assert!(!entitlement(None).united());
    }

    #[test]
    fn a_taken_over_profile_keeps_its_account_under_its_own_name() {
        let d = tmp("acc-orig");
        let (game, user) = (d.join("game"), d.join("user"));
        std::fs::create_dir_all(game.join("Packs")).unwrap();
        std::fs::create_dir_all(user.join("Profiles")).unwrap();
        std::fs::write(user.join("Profiles").join("file-name.Profile.Gbx"), b"").unwrap();
        let local = [ProfileInfo { id: "default".into(), name: "Shown Name".into(), source: SourceKind::Offline, original: Some("File-Name".into()), coded: None }];
        let (_, rows) = accounts_in(&game, std::slice::from_ref(&user), &local);
        assert_eq!((rows[0].display_name.as_str(), rows[0].local_id.as_deref()), ("Shown Name", Some("default")));
    }

    #[test]
    fn the_original_of_a_profile_survives_the_index() {
        let d = tmp("index-orig");
        let mut p = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "Player", Vec::new);
        let mut one = seed("Shown", "");
        one.original = "file".into();
        assert!(p.seed(&[one, seed("Amy", "")]).is_some());
        let q = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "x", || panic!("not fresh"));
        let l = q.list();
        assert_eq!((l[0].name.as_str(), l[0].original.as_deref()), ("Shown", Some("file")));
        assert_eq!(l[1].original.as_deref(), Some("Amy"));
    }

    #[test]
    fn a_coloured_name_keeps_its_codes_next_to_the_plain_name() {
        let d = tmp("index-coded");
        let mut p = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "Player", Vec::new);
        let mut one = seed("Coded Zed", "");
        one.coded = Some("$f00Coded $zZed".into());
        let mut two = seed("Coded Amy", "");
        two.coded = Some("$09fCoded Amy".into());
        assert!(p.seed(&[one, two]).is_some());
        assert_eq!(coded_of("coded zed").as_deref(), Some("$f00Coded $zZed"));
        let q = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "x", || panic!("not fresh"));
        let l = q.list();
        assert_eq!((l[0].name.as_str(), l[0].coded.as_deref()), ("Coded Zed", Some("$f00Coded $zZed")));
        assert_eq!(q.load(&l[1].id).map(|x| x.nickname), Some("$09fCoded Amy".into()));
    }

    #[test]
    fn renaming_drops_the_coded_name() {
        let d = tmp("rename-coded");
        let mut p = OfflineProfiles::open_with(Some(d.join("profiles")), Some(d.clone()), "Player", Vec::new);
        let mut one = seed("Rename Me", "");
        one.coded = Some("$f00Rename Me".into());
        let _ = p.seed(&[one, seed("Other", "")]);
        p.rename(DEFAULT_ID, "Renamed").unwrap();
        assert_eq!(p.list()[0].coded, None);
        assert_eq!(coded_of("renamed"), None);
    }

    #[test]
    fn a_nickname_with_codes_gives_a_plain_name_and_a_coded_one_without_byte_order_mark() {
        let profile = tmf_account::OriginalProfile {
            name: "file".into(),
            file: PathBuf::new(),
            variant: false,
            readable: false,
            login: None,
            support_key: false,
        };
        let nicks = [("file".to_string(), "\u{feff}$o$09fK$fff7$z tester".to_string())];
        let (plain, coded) = display_name(&profile, &nicks);
        assert_eq!(plain, "K7 tester");
        assert_eq!(coded.as_deref(), Some("$o$09fK$fff7$z tester"));
        assert_eq!(display_name(&profile, &[("file".to_string(), "Plain".to_string())]), ("Plain".to_string(), None));
        assert_eq!(display_name(&profile, &[]), ("file".to_string(), None));
    }
}
