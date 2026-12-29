//! Packages under `<data>/plugins/<id>/`: `plugin.json` (spec 11.1), `profile.json` (Horizon format 1) and loading the
//! library (spec 6.1, 6.10).

use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    pub abi: u32,
    pub games_ok: bool,
    pub binary: Option<String>,
    pub description: String,
    pub author: String,
    pub enabled_by_default: bool,
    pub permissions: Vec<String>,
    /// `network.hosts` and `network.media` (spec 6.9).
    pub net_hosts: Vec<String>,
    pub net_media: Vec<String>,
    /// Oldest OpenTMF that may load the package (`min_host`, semver).
    pub min_host: Option<String>,
    /// `ui` of plugin.json: min_w, min_h, pref_w, pref_h of the plugin's own window (px at scale 1).
    pub ui_size: [f32; 4],
    pub dir: PathBuf,
}

/// The `binaries` key of this build (spec 11.1).
pub fn platform_key() -> &'static str {
    if cfg!(all(windows, target_arch = "x86_64")) {
        "windows-x64"
    } else if cfg!(all(target_os = "android", target_arch = "aarch64")) {
        "android-arm64"
    } else if cfg!(all(target_os = "android", target_arch = "x86_64")) {
        "android-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "linux-arm64"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "unknown"
    }
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_file(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':']) && name != ".." && name != "."
}

pub fn parse_manifest(dir: &Path, text: &str) -> Result<Manifest, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("plugin.json: {e}"))?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let id = s("id");
    if !valid_id(&id) {
        return Err(format!("plugin.json: invalid id \"{id}\""));
    }
    let folder = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if folder != id {
        return Err(format!("plugin.json: id \"{id}\" differs from the folder name \"{folder}\""));
    }
    let games_ok = v
        .get("games")
        .and_then(Value::as_array)
        .is_some_and(|g| g.iter().filter_map(Value::as_str).any(|g| g == "opentmf" || g == "all"));
    let binary = v
        .get("binaries")
        .and_then(|b| b.get(platform_key()))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| if cfg!(windows) { v.get("dll").and_then(Value::as_str).map(str::to_string) } else { None });
    if let Some(b) = &binary {
        if !valid_file(b) {
            return Err(format!("plugin.json: invalid binary name \"{b}\""));
        }
    }
    let enabled_by_default = match v.get("enabled_by_default") {
        Some(Value::Bool(b)) => *b,
        Some(_) => false, // "paired" counts as false on OpenTMF
        None => true,
    };
    Ok(Manifest {
        name: if s("name").is_empty() { id.clone() } else { s("name") },
        id,
        version: s("version"),
        kind: s("kind"),
        abi: v.get("abi").and_then(Value::as_u64).unwrap_or(0) as u32,
        games_ok,
        binary,
        description: s("description"),
        author: s("author"),
        enabled_by_default,
        permissions: v
            .get("permissions")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default(),
        net_hosts: strings(v.pointer("/network/hosts")),
        net_media: strings(v.pointer("/network/media")),
        ui_size: ui_size(&v),
        min_host: v.get("min_host").and_then(Value::as_str).map(str::to_string),
        dir: dir.to_path_buf(),
    })
}

/// Why a package needing `min_host` cannot load on `host`, if it cannot. The host's pre-release tag does not count
/// (`0.4.0-dev` loads `min_host` 0.4.0).
pub fn host_too_old(min_host: Option<&str>, host: &str) -> Option<String> {
    use tmf_update::semver::Version;
    let min = min_host?;
    let Some(need) = Version::parse(min) else { return Some(format!("min_host \"{min}\" is not a version")) };
    match Version::parse(host) {
        Some(h) if !h.satisfies_min(&need) => Some(format!("needs OpenTMF {min}")),
        _ => None,
    }
}

fn ui_size(v: &Value) -> [f32; 4] {
    let f = |k: &str, d: f32| v.pointer(&format!("/ui/{k}")).and_then(Value::as_f64).map_or(d, |x| x as f32).clamp(1.0, 8192.0);
    let (min_w, min_h) = (f("min_w", 480.0), f("min_h", 320.0));
    [min_w, min_h, f("pref_w", 820.0).max(min_w), f("pref_h", 560.0).max(min_h)]
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// Every package folder with a readable `plugin.json`, sorted by id. Broken manifests come back as errors with the
/// folder name so the menu can list them.
pub fn scan(plugins_dir: &Path) -> Vec<Result<Manifest, (String, String)>> {
    let Ok(rd) = std::fs::read_dir(plugins_dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let dir = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if !dir.is_dir() || name == "settings" || name == "data" || name.starts_with('.') {
            continue;
        }
        let mf = dir.join("plugin.json");
        let Ok(text) = std::fs::read_to_string(&mf) else { continue };
        out.push(parse_manifest(&dir, text.trim_start_matches('\u{feff}')).map_err(|e| (name, e)));
    }
    out.sort_by(|a, b| key(a).cmp(key(b)));
    out
}

fn key(r: &Result<Manifest, (String, String)>) -> &str {
    match r {
        Ok(m) => &m.id,
        Err((n, _)) => n,
    }
}

/// `<data>/plugins/profile.json`, kept whole so fields of other writers (TM Horizon, the launcher) survive.
#[derive(Default)]
pub struct Profile {
    pub raw: serde_json::Map<String, Value>,
}

impl Profile {
    pub fn load(path: &Path) -> Profile {
        let raw = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| if let Value::Object(m) = v { Some(m) } else { None })
            .unwrap_or_default();
        Profile { raw }
    }

    /// Takes what is in the file now, which the launcher writes too; an unreadable one changes nothing.
    pub fn refresh(&mut self, path: &Path) {
        let now = Profile::load(path);
        if !now.raw.is_empty() {
            *self = now;
        }
    }

    pub fn safe_mode(&self) -> bool {
        self.raw.get("safe_mode").and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn set_safe_mode(&mut self, on: bool) {
        self.raw.entry("format").or_insert(Value::from(1));
        self.raw.entry("game").or_insert(Value::from("opentmf"));
        self.raw.insert("safe_mode".into(), Value::from(on));
    }

    pub fn menu_key(&self) -> Option<String> {
        self.raw.get("menu_key").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
    }

    pub fn enabled(&self, id: &str) -> Option<bool> {
        self.raw
            .get("plugins")?
            .as_array()?
            .iter()
            .find(|p| p.get("id").and_then(Value::as_str) == Some(id))?
            .get("enabled")?
            .as_bool()
    }

    pub fn set_enabled(&mut self, id: &str, version: &str, on: bool) {
        self.raw.entry("format").or_insert(Value::from(1));
        self.raw.entry("game").or_insert(Value::from("opentmf"));
        let list = self.raw.entry("plugins").or_insert_with(|| Value::Array(Vec::new()));
        if !list.is_array() {
            *list = Value::Array(Vec::new());
        }
        let arr = list.as_array_mut().unwrap();
        match arr.iter_mut().find(|p| p.get("id").and_then(Value::as_str) == Some(id)) {
            Some(Value::Object(p)) => {
                p.insert("enabled".into(), Value::from(on));
            }
            _ => arr.push(serde_json::json!({ "id": id, "version": version, "enabled": on })),
        }
    }

    pub fn save(&mut self, path: &Path, written_by: &str) -> std::io::Result<()> {
        self.raw.insert("written_by".into(), Value::from(written_by));
        crate::settings::write_atomic(path, serde_json::to_string_pretty(&Value::Object(self.raw.clone()))?.as_bytes())
    }
}

static BIN_DIR: std::sync::Mutex<Option<Option<PathBuf>>> = std::sync::Mutex::new(None);

/// Where libraries are loaded from when the package folder cannot be (spec 6.10): `tmf_paths::plugin_bin_dir()`, so
/// Android only. `Some` before [`crate::start`] forces the copy on any platform (tests of the Android path).
pub fn set_bin_dir(dir: Option<PathBuf>) {
    *BIN_DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
}

pub fn bin_dir() -> Option<PathBuf> {
    BIN_DIR.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(tmf_paths::plugin_bin_dir).clone()
}

fn is_library(name: &str) -> bool {
    name.starts_with(std::env::consts::DLL_PREFIX) && name.ends_with(std::env::consts::DLL_SUFFIX) && valid_file(name)
}

/// Copies every library of the package (`lib*.so` on Android) and `binary` to `<root>/<id>/<sha256 prefix>/`, read
/// and execute for the app only, and returns the copy of `binary` (spec 6.10). The folder name follows the content,
/// so an unchanged package reuses its copy and an update never writes over a loaded library; older copies of the
/// package are removed.
pub fn executable_copy(pkg: &Path, id: &str, binary: &str, root: &Path) -> Result<PathBuf, String> {
    use sha2::{Digest, Sha256};
    let mut names: Vec<String> = std::fs::read_dir(pkg)
        .map_err(|e| format!("{}: {e}", pkg.display()))?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| is_library(n))
        .collect();
    if !names.iter().any(|n| n == binary) {
        names.push(binary.to_string());
    }
    names.sort();
    let mut hash = Sha256::new();
    let mut files = Vec::new();
    for n in &names {
        let bytes = std::fs::read(pkg.join(n)).map_err(|e| format!("{n}: {e}"))?;
        hash.update((n.len() as u64).to_le_bytes());
        hash.update(n.as_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
        files.push((n.as_str(), bytes));
    }
    let prefix: String = hash.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect();
    let base = root.join(id);
    let dir = base.join(&prefix);
    let complete = files.iter().all(|(n, b)| std::fs::metadata(dir.join(n)).is_ok_and(|m| m.len() == b.len() as u64));
    if !complete {
        std::fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
        let tmp = base.join(format!(".{prefix}-{}", std::process::id()));
        remove_tree(&tmp);
        remove_tree(&dir);
        std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        for (n, b) in &files {
            let f = tmp.join(n);
            std::fs::write(&f, b).map_err(|e| format!("{}: {e}", f.display()))?;
            read_exec_only(&f).map_err(|e| format!("{}: {e}", f.display()))?;
        }
        std::fs::rename(&tmp, &dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    if let Ok(rd) = std::fs::read_dir(&base) {
        for e in rd.flatten() {
            if e.file_name().to_str() != Some(prefix.as_str()) {
                remove_tree(&e.path());
            }
        }
    }
    Ok(dir.join(binary))
}

fn read_exec_only(f: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o500))
    }
    #[cfg(not(unix))]
    {
        let mut p = std::fs::metadata(f)?.permissions();
        p.set_readonly(true);
        std::fs::set_permissions(f, p)
    }
}

/// Removes a copy folder; its files are read-only, which Windows refuses to delete as they are.
fn remove_tree(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            #[cfg(not(unix))]
            if let Ok(m) = e.metadata() {
                let mut p = m.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                p.set_readonly(false);
                let _ = std::fs::set_permissions(e.path(), p);
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                remove_tree(&e.path());
            } else {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// Loads a plugin library with the search rules of spec 6.1: Windows finds dependent DLLs in the package folder and
/// the system folders only (not the working folder or `PATH`), Linux/Android `RTLD_NOW | RTLD_LOCAL`.
pub fn open_library(path: &Path) -> Result<libloading::Library, String> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{Library, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR};
        // SAFETY: loading runs the library's initialisers; the package is trusted by the player (spec 6.7).
        unsafe { Library::load_with_flags(path, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) }
            .map(Into::into)
            .map_err(|e| e.to_string())
    }
    #[cfg(unix)]
    {
        use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW};
        // SAFETY: as above.
        unsafe { Library::open(Some(path), RTLD_NOW | RTLD_LOCAL) }.map(Into::into).map_err(|e| e.to_string())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
        Err("plugins are not supported on this platform".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_rules() {
        let dir = Path::new("x/wr-hunter");
        let ok = r#"{"id":"wr-hunter","name":"WR","version":"0.3.0","kind":"native","abi":1,"games":["opentmf"],
            "binaries":{"windows-x64":"wr.dll","linux-x64":"libwr.so","macos":"libwr.dylib"},"permissions":["ui","network"],"enabled_by_default":"paired"}"#;
        let m = parse_manifest(dir, ok).unwrap();
        assert!(m.games_ok);
        assert!(!m.enabled_by_default);
        assert_eq!(m.permissions, ["ui", "network"]);
        assert!(parse_manifest(Path::new("x/other"), ok).is_err(), "folder must equal id");
        let forever = ok.replace("\"opentmf\"", "\"forever\"");
        assert!(!parse_manifest(dir, &forever).unwrap().games_ok, "Horizon's forever family is not OpenTMF");
        let bad = ok.replace("wr.dll", "../wr.dll").replace("libwr.", "../libwr.");
        assert!(parse_manifest(dir, &bad).is_err());
    }

    #[test]
    fn profile_keeps_foreign_fields() {
        let mut p = Profile::default();
        p.raw = serde_json::from_str(r#"{"format":1,"profile":"X","bar":true,"plugins":[{"id":"a","enabled":false,"x":1}]}"#).unwrap();
        assert_eq!(p.enabled("a"), Some(false));
        assert_eq!(p.enabled("b"), None);
        p.set_enabled("a", "1.0.0", true);
        p.set_enabled("b", "2.0.0", false);
        assert_eq!(p.enabled("a"), Some(true));
        assert_eq!(p.enabled("b"), Some(false));
        assert_eq!(p.raw["plugins"][0]["x"], 1);
        assert_eq!(p.raw["bar"], true);
    }

    #[test]
    fn ui_size_reads_the_manifest_with_defaults() {
        let v: Value = serde_json::from_str(r#"{"ui":{"min_w":520,"min_h":360,"pref_w":860,"pref_h":600}}"#).unwrap();
        assert_eq!(ui_size(&v), [520.0, 360.0, 860.0, 600.0]);
        assert_eq!(ui_size(&serde_json::json!({})), [480.0, 320.0, 820.0, 560.0]);
        assert_eq!(ui_size(&serde_json::json!({"ui":{"min_w":900}}))[2], 900.0);
    }

    #[test]
    fn min_host_uses_semver_order() {
        assert_eq!(host_too_old(None, "0.3.0"), None);
        assert_eq!(host_too_old(Some("0.3.0"), "0.3.0"), None);
        assert_eq!(host_too_old(Some("0.3.1"), "0.3.0").as_deref(), Some("needs OpenTMF 0.3.1"));
        assert_eq!(host_too_old(Some("0.10.0"), "0.9.0").as_deref(), Some("needs OpenTMF 0.10.0"));
        assert_eq!(host_too_old(Some("0.9.0"), "0.10.0"), None);
        assert!(host_too_old(Some("x"), "1.0.0").unwrap().contains("not a version"));
    }

    #[test]
    fn executable_copy_follows_the_content() {
        let t = std::env::temp_dir().join(format!("otmf-bincopy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let pkg = t.join("pkg").join("demo");
        let root = t.join("plugins-bin");
        std::fs::create_dir_all(&pkg).unwrap();
        let lib = |s: &str| format!("{}{s}{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
        std::fs::write(pkg.join(lib("core")), b"core v1").unwrap();
        std::fs::write(pkg.join(lib("module")), b"module").unwrap();
        std::fs::write(pkg.join("plugin.json"), b"{}").unwrap();

        let first = executable_copy(&pkg, "demo", &lib("core"), &root).unwrap();
        let dir = first.parent().unwrap().to_path_buf();
        assert_eq!(dir.parent().unwrap(), root.join("demo"));
        assert_eq!(std::fs::read(&first).unwrap(), b"core v1");
        assert!(dir.join(lib("module")).is_file(), "every library of the package comes along");
        assert!(!dir.join("plugin.json").exists());
        assert!(std::fs::metadata(&first).unwrap().permissions().readonly());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&first).unwrap().permissions().mode() & 0o777, 0o500);
        }
        assert_eq!(executable_copy(&pkg, "demo", &lib("core"), &root).unwrap(), first, "unchanged package: same copy");

        std::fs::write(pkg.join(lib("core")), b"core v2").unwrap();
        let second = executable_copy(&pkg, "demo", &lib("core"), &root).unwrap();
        assert_ne!(second.parent(), first.parent());
        assert_eq!(std::fs::read(&second).unwrap(), b"core v2");
        assert!(!dir.exists(), "the older copy is removed");
        assert_eq!(std::fs::read_dir(root.join("demo")).unwrap().count(), 1);
        assert!(executable_copy(&pkg, "demo", &lib("missing"), &root).is_err());
        remove_tree(&t);
    }

    #[test]
    fn min_host_ignores_the_hosts_pre_release_tag() {
        assert_eq!(host_too_old(Some("0.4.0"), "0.4.0-dev"), None);
        assert_eq!(host_too_old(Some("1.0.0"), "1.0.0-rc.1"), None);
        assert_eq!(host_too_old(Some("0.4.0"), "0.3.1").as_deref(), Some("needs OpenTMF 0.4.0"));
        assert_eq!(host_too_old(Some("0.4.1"), "0.4.0-dev").as_deref(), Some("needs OpenTMF 0.4.1"));
    }
}
