//! Settings files with Horizon's `SettingsFile` behaviour (spec 6.8): values stay number or text as set, `get_int` on a
//! text reads the number in it, unknown keys survive, writes merge into what is on disk, are throttled to 1/s and
//! atomic (temp + rename). A re-implementation from the spec: horizon-ui-core 1.0.0 does not carry `setup.h`.

use serde_json::{Map, Number, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MIN_GAP: Duration = Duration::from_secs(1);

pub struct SettingsFile {
    path: PathBuf,
    values: Map<String, Value>,
    dirty: Vec<String>,
    last_write: Option<Instant>,
}

/// Leading integer of a text, like `strtol(text, &end, 0)` in Horizon's `getInt` (`"12px"` = 12, `"0x10"` = 16);
/// `None` without digits.
fn int_of(s: &str) -> Option<i64> {
    let t = s.trim_start();
    let (neg, rest) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let (radix, body) = if let Some(h) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        (16, h)
    } else if rest.len() > 1 && rest.starts_with('0') {
        (8, &rest[1..])
    } else {
        (10, rest)
    };
    let digits: String = body.chars().take_while(|c| c.is_digit(radix)).collect();
    let v = if digits.is_empty() {
        if radix == 10 {
            return None;
        }
        0
    } else {
        i64::from_str_radix(&digits, radix).ok()?
    };
    Some(if neg { -v } else { v })
}

/// Horizon's `getString` on a number: `%lld` when whole, else `%.9g`.
fn number_text(v: f64) -> String {
    if v == (v as i64) as f64 {
        return format!("{}", v as i64);
    }
    let s = format!("{:.8e}", v);
    // %.9g without exponent for the usual magnitudes; the shortest round-trip text otherwise
    let short = format!("{}", v as f32);
    if v.abs() >= 1e-4 && v.abs() < 1e9 { short } else { s }
}

fn float_of(s: &str) -> Option<f64> {
    let t = s.trim();
    let end = t
        .char_indices()
        .take_while(|(i, c)| c.is_ascii_digit() || *c == '.' || ((*c == '-' || *c == '+') && *i == 0))
        .count();
    t[..end].parse().ok()
}

/// Short decimal text without exponent (Rust's `Display` for f32 never uses one).
pub fn float_text(v: f32) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    format!("{v}")
}

impl SettingsFile {
    pub fn open(path: &Path) -> SettingsFile {
        SettingsFile { path: path.to_path_buf(), values: read(path), dirty: Vec::new(), last_write: None }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get_string(&self, key: &str) -> Option<String> {
        match self.values.get(key)? {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(number_text(n.as_f64().unwrap_or(0.0))),
            Value::Bool(b) => Some(if *b { "1" } else { "0" }.into()),
            _ => None,
        }
    }

    /// Every setting whose name starts with `prefix`, the prefix cut off, as [`Self::get_string`] reads it.
    pub fn with_prefix(&self, prefix: &str) -> Vec<(String, String)> {
        self.values.keys().filter_map(|k| Some((k.strip_prefix(prefix)?.to_string(), self.get_string(k)?))).collect()
    }

    pub fn get_int(&self, key: &str, fallback: i32) -> i32 {
        match self.values.get(key) {
            Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).map_or(fallback, |v| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32),
            Some(Value::String(s)) => int_of(s).map_or(fallback, |v| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32),
            Some(Value::Bool(b)) => i32::from(*b),
            _ => fallback,
        }
    }

    pub fn get_float(&self, key: &str, fallback: f32) -> f32 {
        match self.values.get(key) {
            Some(Value::Number(n)) => n.as_f64().map_or(fallback, |v| v as f32),
            Some(Value::String(s)) => float_of(s).map_or(fallback, |v| v as f32),
            _ => fallback,
        }
    }

    fn set(&mut self, key: &str, v: Value) {
        if self.values.get(key) == Some(&v) {
            return;
        }
        self.values.insert(key.to_string(), v);
        if !self.dirty.iter().any(|k| k == key) {
            self.dirty.push(key.to_string());
        }
    }

    pub fn set_string(&mut self, key: &str, v: &str) {
        self.set(key, Value::String(v.to_string()));
    }

    pub fn set_int(&mut self, key: &str, v: i32) {
        self.set(key, Value::Number(v.into()));
    }

    pub fn set_float(&mut self, key: &str, v: f32) {
        let n = float_text(v).parse::<f64>().ok().and_then(Number::from_f64).unwrap_or_else(|| 0.into());
        self.set(key, Value::Number(n));
    }

    pub fn is_dirty(&self) -> bool {
        !self.dirty.is_empty()
    }

    /// Writes when something changed and the last write is at least 1 s ago (`force`: now).
    pub fn save(&mut self, force: bool) -> std::io::Result<bool> {
        if self.dirty.is_empty() || (!force && self.last_write.is_some_and(|t| t.elapsed() < MIN_GAP)) {
            return Ok(false);
        }
        let mut merged = read(&self.path);
        for k in self.dirty.drain(..) {
            if let Some(v) = self.values.get(&k) {
                merged.insert(k, v.clone());
            }
        }
        self.values = merged.clone();
        self.last_write = Some(Instant::now());
        write_atomic(&self.path, serde_json::to_string_pretty(&Value::Object(merged))?.as_bytes())?;
        Ok(true)
    }
}

fn read(path: &Path) -> Map<String, Value> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_keep_their_kind_and_unknown_keys_survive() {
        let dir = std::env::temp_dir().join(format!("otmf-settings-{}", std::process::id()));
        let p = dir.join("x.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&p, r#"{"other": {"deep": 1}, "n": "12px"}"#).unwrap();
        let mut s = SettingsFile::open(&p);
        assert_eq!(s.get_int("n", 0), 12);
        assert_eq!(s.get_string("missing"), None);
        s.set_int("a", 5);
        s.set_string("b", "text");
        s.set_float("c", 0.25);
        assert!(s.save(true).unwrap());
        // someone else wrote meanwhile: merged, not overwritten
        let mut v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        v["foreign"] = Value::String("kept".into());
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        s.set_int("a", 6);
        assert!(!s.save(false).unwrap(), "throttled within 1 s");
        assert!(s.save(true).unwrap());
        let s2 = SettingsFile::open(&p);
        assert_eq!(s2.get_int("a", 0), 6);
        assert_eq!(s2.get_string("b").as_deref(), Some("text"));
        assert_eq!(s2.get_float("c", 0.0), 0.25);
        assert_eq!(s2.get_string("foreign").as_deref(), Some("kept"));
        assert!(s2.values.contains_key("other"));
        // the scripts' fallback trick: "\x01" means "not set"
        assert_eq!(s2.get_string("nope").unwrap_or_else(|| "\x01".into()), "\x01");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_to_number_like_strtol() {
        assert_eq!(int_of(" -3x"), Some(-3));
        assert_eq!(int_of("x"), None);
        assert_eq!(int_of("0x10"), Some(16));
        assert_eq!(number_text(3.0), "3");
        assert_eq!(number_text(0.25), "0.25");
        assert_eq!(float_of("1.5em"), Some(1.5));
        assert_eq!(float_text(0.1), "0.1");
    }
}
