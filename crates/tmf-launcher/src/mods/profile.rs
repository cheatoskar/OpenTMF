//! `<data>/plugins/profile.json` (Horizon format 1, `game: "opentmf"`), kept whole so fields of other writers (the game
//! host, TM Horizon) survive. Read by the host in `tmf-plugins/src/loader.rs`.

use std::path::Path;

use serde_json::{Map, Value};

#[derive(Default, Debug, Clone)]
pub struct Profile {
    raw: Map<String, Value>,
}

fn entry_id(p: &Value) -> Option<&str> {
    p.get("id").and_then(Value::as_str)
}

impl Profile {
    /// A missing file is an empty profile; a file that exists but is not a JSON object is an error, so a write never
    /// replaces something this launcher cannot read.
    pub fn load(path: &Path) -> Result<Profile, String> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Profile::default()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let text = String::from_utf8_lossy(&bytes);
        match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
            Ok(Value::Object(raw)) => Ok(Profile { raw }),
            Ok(_) => Err("profile.json is not a JSON object".into()),
            Err(e) => Err(format!("profile.json: {e}")),
        }
    }

    fn entry(&self, id: &str) -> Option<&Value> {
        self.raw.get("plugins")?.as_array()?.iter().find(|p| entry_id(p) == Some(id))
    }

    pub fn safe_mode(&self) -> bool {
        self.raw.get("safe_mode").and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn set_safe_mode(&mut self, on: bool) {
        self.raw.insert("safe_mode".into(), Value::from(on));
    }

    /// `None`: no entry or no `enabled` field, the package's `enabled_by_default` decides.
    pub fn enabled(&self, id: &str) -> Option<bool> {
        self.entry(id)?.get("enabled")?.as_bool()
    }

    /// Network access of a package that has the permission; missing = true.
    pub fn network(&self, id: &str) -> bool {
        self.entry(id).and_then(|p| p.get("network")).and_then(Value::as_bool).unwrap_or(true)
    }

    /// The entry of `id`, created with `version` and `enabled_if_new` when missing. Foreign fields stay.
    fn entry_mut(&mut self, id: &str, version: &str, enabled_if_new: bool) -> &mut Map<String, Value> {
        self.raw.entry("format").or_insert(Value::from(1));
        self.raw.entry("game").or_insert(Value::from("opentmf"));
        let list = self.raw.entry("plugins").or_insert_with(|| Value::Array(Vec::new()));
        if !list.is_array() {
            *list = Value::Array(Vec::new());
        }
        let arr = list.as_array_mut().expect("array");
        let at = match arr.iter().position(|p| entry_id(p) == Some(id) && p.is_object()) {
            Some(i) => i,
            None => {
                arr.push(serde_json::json!({ "id": id, "version": version, "enabled": enabled_if_new }));
                arr.len() - 1
            }
        };
        arr[at].as_object_mut().expect("object")
    }

    pub fn set_enabled(&mut self, id: &str, version: &str, on: bool) {
        self.entry_mut(id, version, on).insert("enabled".into(), Value::from(on));
    }

    /// `enabled_now`: the state the package has without this change, written if the entry is new.
    pub fn set_network(&mut self, id: &str, version: &str, enabled_now: bool, on: bool) {
        self.entry_mut(id, version, enabled_now).insert("network".into(), Value::from(on));
    }

    /// A fresh install: off until the player turns it on, whatever an old entry or `enabled_by_default` says.
    pub fn reset_new(&mut self, id: &str, version: &str) {
        let e = self.entry_mut(id, version, false);
        e.insert("version".into(), Value::from(version));
        e.insert("enabled".into(), Value::from(false));
    }

    pub fn save(&mut self, path: &Path, written_by: &str) -> std::io::Result<()> {
        self.raw.insert("written_by".into(), Value::from(written_by));
        let text = serde_json::to_string_pretty(&Value::Object(self.raw.clone()))?;
        write_atomic(path, text.as_bytes())
    }
}

/// Temp file next to the target, then rename over it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}
