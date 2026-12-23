//! Installed packages: `plugin.json` (docs/PLUGIN-API.md 11.1) and why a package cannot load on this machine.
//! Mirrors the host's rules in `tmf-plugins/src/loader.rs`; the launcher does not link that crate (it builds C++).

use std::path::{Path, PathBuf};

use serde_json::Value;
use tmf_update::Version;

/// The plugin ABI major this launcher and the host understand.
pub const ABI: u64 = 1;

/// Folder names the host's scan skips; a package must not use them as its id.
const RESERVED: [&str; 2] = ["settings", "data"];

/// The `binaries` key of this machine (spec 11.1, 11.2 platform names).
pub fn platform_key() -> &'static str {
    if cfg!(all(windows, target_arch = "x86_64")) {
        "windows-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x64"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-arm64"
    } else if cfg!(all(target_os = "android", target_arch = "aarch64")) {
        "android-arm64"
    } else {
        "unknown"
    }
}

pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !RESERVED.contains(&id)
}

fn valid_file(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':']) && name != ".." && name != "."
}

#[derive(Clone, Debug, Default)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    pub abi: u64,
    pub games_ok: bool,
    /// The library for this platform (`binaries[platform]`, on Windows also Horizon's `dll`).
    pub binary: Option<String>,
    pub description: String,
    pub author: String,
    pub enabled_by_default: bool,
    pub permissions: Vec<String>,
    pub net_hosts: Vec<String>,
    pub net_why: String,
    pub min_host: Option<String>,
    pub icon: Option<String>,
    /// 16:9 picture for the Mods page.
    pub cover: Option<String>,
}

impl Manifest {
    /// Every right as one list: permissions as they are, hosts as `host:<name>`.
    pub fn rights(&self) -> Vec<String> {
        self.permissions.iter().cloned().chain(self.net_hosts.iter().map(|h| format!("host:{h}"))).collect()
    }

    pub fn wants_network(&self) -> bool {
        self.permissions.iter().any(|p| p == "network")
    }

    /// Why the host would not load this package here, `None` if it can load.
    pub fn failure(&self, dir: &Path, host: &Version) -> Option<String> {
        if !self.games_ok {
            return Some("not for OpenTMF (games lacks \"opentmf\")".into());
        }
        if self.abi != ABI {
            return Some(format!("needs plugin API {}, this OpenTMF has {ABI}", self.abi));
        }
        if let Some(min) = self.min_host.as_deref() {
            match Version::parse(min) {
                Some(v) if !host.satisfies_min(&v) => return Some(format!("needs OpenTMF {v} or newer")),
                Some(_) => {}
                None => return Some(format!("min_host \"{min}\" is not a version")),
            }
        }
        if self.kind == "native" {
            let platform = platform_key();
            match &self.binary {
                None => return Some(format!("no library for {platform}")),
                Some(b) if !dir.join(b).is_file() => return Some(format!("library {b} is missing")),
                Some(_) => {}
            }
        }
        None
    }
}

/// `folder`: the package folder name, which must equal the id (`None` while the package is still being staged).
pub fn parse_manifest(folder: Option<&str>, text: &str) -> Result<Manifest, String> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("plugin.json: {e}"))?;
    if !v.is_object() {
        return Err("plugin.json: not an object".into());
    }
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let id = s("id");
    if !valid_id(&id) {
        return Err(format!("plugin.json: invalid id \"{}\"", id.chars().take(40).collect::<String>()));
    }
    if let Some(folder) = folder
        && folder != id
    {
        return Err(format!("plugin.json: id \"{id}\" differs from the folder name \"{folder}\""));
    }
    let kind = s("kind");
    if !matches!(kind.as_str(), "native" | "script" | "shader") {
        return Err(format!("plugin.json: unknown kind \"{}\"", kind.chars().take(20).collect::<String>()));
    }
    let strings = |val: Option<&Value>| -> Vec<String> {
        val.and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default()
    };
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
    if let Some(b) = &binary
        && !valid_file(b)
    {
        return Err(format!("plugin.json: invalid binary name \"{}\"", b.chars().take(40).collect::<String>()));
    }
    let enabled_by_default = match v.get("enabled_by_default") {
        Some(Value::Bool(b)) => *b,
        Some(_) => false, // "paired" counts as false on OpenTMF
        None => true,
    };
    let net = v.get("network");
    let picture = |key: &str| v.get(key).and_then(Value::as_str).filter(|n| valid_file(n)).map(str::to_string);
    Ok(Manifest {
        name: if s("name").is_empty() { id.clone() } else { s("name") },
        id,
        version: s("version"),
        kind,
        abi: v.get("abi").and_then(Value::as_u64).unwrap_or(0),
        games_ok,
        binary,
        description: s("description"),
        author: s("author"),
        enabled_by_default,
        permissions: strings(v.get("permissions")),
        net_hosts: strings(net.and_then(|n| n.get("hosts"))),
        net_why: net.and_then(|n| n.get("why")).and_then(Value::as_str).unwrap_or("").to_string(),
        min_host: v.get("min_host").and_then(Value::as_str).map(str::to_string),
        icon: picture("icon"),
        cover: picture("cover"),
    })
}

pub struct Package {
    /// Folder name, the id the host uses.
    pub folder: String,
    pub dir: PathBuf,
    pub manifest: Result<Manifest, String>,
}

impl Package {
    pub fn name(&self) -> &str {
        self.manifest.as_ref().map_or(self.folder.as_str(), |m| m.name.as_str())
    }

    pub fn failure(&self, host: &Version) -> Option<String> {
        match &self.manifest {
            Ok(m) => m.failure(&self.dir, host),
            Err(e) => Some(e.clone()),
        }
    }
}

/// Every package folder with a `plugin.json`, sorted by name. Same folder rules as the host's scan.
pub fn scan(plugins_dir: &Path) -> Vec<Package> {
    let Ok(rd) = std::fs::read_dir(plugins_dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let dir = e.path();
        let folder = e.file_name().to_string_lossy().into_owned();
        if !dir.is_dir() || RESERVED.contains(&folder.as_str()) || folder.starts_with('.') {
            continue;
        }
        let Ok(bytes) = read_capped(&dir.join("plugin.json"), 1 << 20) else { continue };
        let manifest = String::from_utf8(bytes)
            .map_err(|_| "plugin.json: not UTF-8".to_string())
            .and_then(|t| parse_manifest(Some(&folder), &t));
        out.push(Package { folder, dir, manifest });
    }
    out.sort_by_cached_key(|p| (p.name().to_lowercase(), p.folder.clone()));
    out
}

pub fn read_capped(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)?.take(max + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(std::io::Error::other("file too large"));
    }
    Ok(buf)
}
