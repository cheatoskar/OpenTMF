//! Servers the player keeps. Launcher and game share the list, which lies in the launcher's file next to its other
//! fields; those are left as they are.

use crate::invite::Invite;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const MAX: usize = 100;
const MAX_FILE: u64 = 4 * 1024 * 1024;
const KEY: &str = "favourites";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Favourite {
    pub name: String,
    /// An invitation or an address.
    pub address: String,
}

/// The same server: by its key when both have one, else by the address.
pub fn same(a: &str, b: &str) -> bool {
    match (Invite::parse(a), Invite::parse(b)) {
        (Ok(a), Ok(b)) => match (a.server, b.server) {
            (Some(x), Some(y)) => x == y,
            _ => a.host.eq_ignore_ascii_case(&b.host) && a.port == b.port,
        },
        _ => a.trim() == b.trim(),
    }
}

/// `dir`: the data folder.
fn file(dir: &Path) -> PathBuf {
    dir.join("server").join("launcher.json")
}

/// `Ok(None)`: no file yet.
fn read(path: &Path) -> Result<Option<Value>, String> {
    let fail = |e: String| format!("the favourites could not be read: {e}");
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(fail(e.to_string())),
        Ok(m) if m.len() > MAX_FILE => return Err(fail("the file is too large".into())),
        Ok(_) => {}
    }
    let bytes = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
    serde_json::from_slice(&bytes).map(Some).map_err(|e| fail(e.to_string()))
}

fn list(v: &Value) -> Vec<Favourite> {
    let all = v.get(KEY).and_then(Value::as_array).into_iter().flatten();
    all.filter_map(|f| serde_json::from_value(f.clone()).ok()).filter(|f: &Favourite| Invite::parse(&f.address).is_ok()).take(MAX).collect()
}

/// What can be read of the list; a damaged file is an empty one.
pub fn load(dir: &Path) -> Vec<Favourite> {
    read(&file(dir)).ok().flatten().map(|v| list(&v)).unwrap_or_default()
}

/// Whole or not at all.
fn write(dir: &Path, all: &Value) -> Result<(), String> {
    let path = file(dir);
    let fail = |e: std::io::Error| format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy());
    std::fs::create_dir_all(dir.join("server")).map_err(fail)?;
    let part = path.with_extension(format!("{:016x}", crate::crypto::random_id()));
    std::fs::write(&part, serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?).map_err(fail)?;
    std::fs::rename(&part, &path).map_err(fail)
}

/// Changes the list on disk and returns it. A damaged file is not overwritten: it holds more than the favourites.
fn change(dir: &Path, f: impl FnOnce(&mut Vec<Favourite>)) -> Result<Vec<Favourite>, String> {
    let mut all = read(&file(dir))?.unwrap_or_else(|| Value::Object(Default::default()));
    let mut favourites = list(&all);
    f(&mut favourites);
    favourites.truncate(MAX);
    let fields = all.as_object_mut().ok_or("the favourites could not be read: not an object")?;
    fields.insert(KEY.into(), serde_json::to_value(&favourites).map_err(|e| e.to_string())?);
    write(dir, &all)?;
    Ok(favourites)
}

/// The launcher's other fields, all of them; the favourites in the file stay as they are now.
pub fn save_others(dir: &Path, others: &impl Serialize) -> Result<(), String> {
    let mut all = serde_json::to_value(others).map_err(|e| e.to_string())?;
    let fields = all.as_object_mut().ok_or("not an object")?;
    let path = file(dir);
    let old = match read(&path) {
        Ok(v) => v,
        Err(_) => {
            // It may still hold something worth saving by hand.
            let _ = std::fs::rename(&path, path.with_extension("damaged.json"));
            None
        }
    };
    fields.insert(KEY.into(), old.and_then(|v| v.get(KEY).cloned()).unwrap_or_else(|| Value::Array(Vec::new())));
    write(dir, &all)
}

pub fn add(dir: &Path, new: Favourite) -> Result<Vec<Favourite>, String> {
    change(dir, |l| {
        l.retain(|f| !same(&f.address, &new.address));
        l.insert(0, new);
    })
}

pub fn remove(dir: &Path, address: &str) -> Result<Vec<Favourite>, String> {
    change(dir, |l| l.retain(|f| !same(&f.address, address)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secure::Id;

    #[test]
    fn the_other_fields_of_the_file_stay() {
        let dir = std::env::temp_dir().join(format!("opentmf-favourites-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(load(&dir).is_empty());
        let f = |n: &str, a: &str| Favourite { name: n.into(), address: a.into() };
        add(&dir, f("A", "192.0.2.1")).unwrap();
        let text = std::fs::read_to_string(file(&dir)).unwrap().replacen('{', "{ \"port\": 4000, \"tracks\": [\"x\"],", 1);
        std::fs::write(file(&dir), text).unwrap();
        let key = Invite { host: "example.org".into(), port: 5, server: Some(Id([1; 32])) }.to_string();
        assert_eq!(add(&dir, f("B", &key)).unwrap().len(), 2);
        let v: Value = serde_json::from_slice(&std::fs::read(file(&dir)).unwrap()).unwrap();
        assert_eq!((v["port"].as_u64(), v["tracks"][0].as_str()), (Some(4000), Some("x")));
        let moved = Invite { host: "192.0.2.9".into(), port: 5, server: Some(Id([1; 32])) }.to_string();
        assert_eq!(add(&dir, f("B2", &moved)).unwrap().len(), 2, "the same server at a new address");
        assert_eq!(remove(&dir, "opentmf://192.0.2.1").unwrap(), load(&dir));
        assert_eq!(load(&dir).iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["B2"]);
        save_others(&dir, &serde_json::json!({ "port": 4001, "favourites": [] })).unwrap();
        let v: Value = serde_json::from_slice(&std::fs::read(file(&dir)).unwrap()).unwrap();
        assert_eq!((v["port"].as_u64(), v.get("tracks"), load(&dir)[0].name.as_str()), (Some(4001), None, "B2"));
        for bad in ["", "[]", "{", "{\"favourites\": 5}", "{\"favourites\": [5, {\"address\": \"a b\"}, {}]}"] {
            std::fs::write(file(&dir), bad).unwrap();
            assert!(load(&dir).is_empty(), "{bad}");
        }
        std::fs::write(file(&dir), "{").unwrap();
        assert!(add(&dir, f("C", "192.0.2.3")).is_err() && std::fs::read(file(&dir)).unwrap() == b"{", "a damaged file is not overwritten");
        save_others(&dir, &serde_json::json!({ "port": 1 })).unwrap();
        assert_eq!(std::fs::read(file(&dir).with_extension("damaged.json")).unwrap(), b"{");
        assert_eq!(add(&dir, f("C", "192.0.2.3")).unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
