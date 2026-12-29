//! `install.json` (docs/PLUGIN-API.md 12, template `docs/plugin-api/install.example.json`): tells the TM Horizon
//! launcher where OpenTMF is installed. Written only by OpenTMF, only from a real install (the launcher
//! `OpenTMF.exe`/`opentmf` next to the client), never from a build folder or an automated run.

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// Marker file in the install folder: TM Horizon installed and updates OpenTMF.
pub const MANAGED_MARKER: &str = ".tm-horizon-managed";
pub const UPDATE_LOCK: &str = ".opentmf-update.lock";

/// Plugin ABI of this build (opentmf_plugin.h `OTMF_ABI`/`OTMF_ABI_MINOR`).
pub const PLUGIN_ABI: u32 = 1;
pub const PLUGIN_ABI_MINOR: u32 = 0;

pub struct InstallInfo {
    pub version: String,
    /// The install folder (where `OpenTMF.exe` and `tmf-client.exe` are).
    pub dir: PathBuf,
    pub data_dir: PathBuf,
    pub packs: Option<PathBuf>,
    /// `--managed-by tm-horizon` was given: the marker file is created.
    pub managed_by_horizon: bool,
}

fn launcher_name() -> &'static str {
    if cfg!(windows) { "OpenTMF.exe" } else { "opentmf" }
}

/// The program that loads plugins. Up to 0.4 there was one for everything.
fn client_name(dir: &Path) -> &'static str {
    let mods = if cfg!(windows) { "tmf-client-mods.exe" } else { "tmf-client-mods" };
    let one = if cfg!(windows) { "tmf-client.exe" } else { "tmf-client" };
    if dir.join(mods).is_file() { mods } else { one }
}

/// The install folder of the running program, when it is one: the launcher sits next to it. `None` for build
/// folders (`target/release` has `tmf-launcher.exe`, not `OpenTMF.exe`).
pub fn install_dir_of_current_exe() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    dir.join(launcher_name()).is_file().then_some(dir)
}

fn platform() -> &'static str {
    if cfg!(all(windows, target_arch = "x86_64")) {
        "windows-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "linux-arm64"
    } else {
        "unknown"
    }
}

/// UTC `YYYY-MM-DDTHH:MM:SSZ` (days-from-civil by H. Hinnant).
pub fn utc_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// The content as it should be; `previous` keeps `installed_at` and unknown keys.
pub fn content(info: &InstallInfo, previous: Option<&Map<String, Value>>) -> Map<String, Value> {
    let managed = info.managed_by_horizon || info.dir.join(MANAGED_MARKER).exists();
    let mut m = previous.cloned().unwrap_or_default();
    let installed_at = m.get("installed_at").and_then(Value::as_str).map(str::to_string).unwrap_or_else(utc_now);
    let mut set = |k: &str, v: Value| {
        m.insert(k.to_string(), v);
    };
    set("format", json!(1));
    set("version", json!(info.version));
    set("path", json!(path_text(&info.dir)));
    set("exe", json!(path_text(&info.dir.join(launcher_name()))));
    set("plugins", json!(path_text(&info.data_dir.join("plugins"))));
    set("abi", json!(PLUGIN_ABI));
    set("installed_at", json!(installed_at));
    set("client_exe", json!(path_text(&info.dir.join(client_name(&info.dir)))));
    set("abi_minor", json!(PLUGIN_ABI_MINOR));
    set("script_abi", json!(1));
    set("shader_abi", json!(1));
    set("platform", json!(platform()));
    set("data_dir", json!(path_text(&info.data_dir)));
    set("packs", info.packs.as_deref().map_or(Value::Null, |p| json!(path_text(p))));
    set("updated_by", json!("opentmf"));
    set("updates", json!(if managed { "tm-horizon" } else { "self" }));
    set("managed_marker", json!(MANAGED_MARKER));
    set("update_lock", json!(path_text(&info.dir.join(UPDATE_LOCK))));
    m
}

fn read(path: &Path) -> Option<Map<String, Value>> {
    match serde_json::from_slice::<Value>(&std::fs::read(path).ok()?).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Writes `install.json` when a value differs (`only_if_missing`: only when there is none, the client's rule).
/// Returns whether it wrote. `written_at` changes only with a write.
pub fn refresh(file: &Path, info: &InstallInfo, only_if_missing: bool) -> std::io::Result<bool> {
    let previous = read(file);
    if only_if_missing && file.exists() {
        return Ok(false);
    }
    if info.managed_by_horizon && !info.dir.join(MANAGED_MARKER).exists() {
        std::fs::write(info.dir.join(MANAGED_MARKER), b"tm-horizon\n")?;
    }
    let mut want = content(info, previous.as_ref());
    if let Some(p) = &previous {
        let mut old = p.clone();
        old.remove("written_at");
        let mut new = want.clone();
        new.remove("written_at");
        if old == new {
            return Ok(false);
        }
    }
    want.insert("written_at".into(), json!(utc_now()));
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&Value::Object(want))?)?;
    std::fs::rename(&tmp, file)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_once_and_keeps_installed_at_and_foreign_keys() {
        let root = std::env::temp_dir().join(format!("tmf-install-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("OpenTMF");
        std::fs::create_dir_all(&dir).unwrap();
        let file = root.join("data").join("install.json");
        let info = InstallInfo { version: "0.4.0".into(), dir: dir.clone(), data_dir: root.join("data"), packs: None, managed_by_horizon: false };
        assert!(refresh(&file, &info, false).unwrap());
        assert!(!refresh(&file, &info, false).unwrap(), "nothing changed");
        let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(v["updates"], "self");
        assert_eq!(v["abi"], 1);
        let installed = v["installed_at"].clone();
        v["foreign"] = json!("kept");
        std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
        std::fs::write(dir.join(MANAGED_MARKER), "").unwrap();
        assert!(refresh(&file, &info, false).unwrap());
        let v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(v["updates"], "tm-horizon");
        assert_eq!(v["installed_at"], installed);
        assert_eq!(v["foreign"], "kept");
        assert!(!refresh(&file, &InstallInfo { version: "9".into(), ..info }, true).unwrap(), "client: only when missing");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn utc_format() {
        let s = utc_now();
        assert_eq!(s.len(), 20);
        assert!(s.ends_with('Z') && s.as_bytes()[10] == b'T');
    }
}
