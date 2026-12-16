//! Linux/BSD association via `.desktop` file and `xdg-mime` (draft, not tested on a real desktop).
//!
//! Same contract as the registry version: the previous default handlers are saved, `unregister` restores them,
//! nothing happens unless the user asks.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DESKTOP_NAME: &str = "tmnf-rust.desktop";
const MIMES: [&str; 2] = ["x-scheme-handler/tmtp", "application/x-gbx"];

/// The system calls the module needs, replaceable in tests.
pub trait Xdg {
    fn query_default(&mut self, mime: &str) -> Option<String>;
    fn set_default(&mut self, mime: &str, desktop: &str) -> Result<(), String>;
    fn write_file(&mut self, path: &Path, content: &str) -> Result<(), String>;
    fn remove_file(&mut self, path: &Path);
    fn applications_dir(&self) -> PathBuf;
}

/// Runs `xdg-mime` and writes into `$XDG_DATA_HOME/applications`.
pub struct SystemXdg;

impl Xdg for SystemXdg {
    fn query_default(&mut self, mime: &str) -> Option<String> {
        let out = std::process::Command::new("xdg-mime").args(["query", "default", mime]).output().ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (!s.is_empty()).then_some(s)
    }
    fn set_default(&mut self, mime: &str, desktop: &str) -> Result<(), String> {
        let st = std::process::Command::new("xdg-mime")
            .args(["default", desktop, mime])
            .status()
            .map_err(|e| format!("xdg-mime: {e}"))?;
        st.success().then_some(()).ok_or_else(|| format!("xdg-mime default {desktop} {mime}: {st}"))
    }
    fn write_file(&mut self, path: &Path, content: &str) -> Result<(), String> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(path, content).map_err(|e| format!("{}: {e}", path.display()))
    }
    fn remove_file(&mut self, path: &Path) {
        let _ = std::fs::remove_file(path);
    }
    fn applications_dir(&self) -> PathBuf {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_default();
        base.join("applications")
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Backup {
    /// mime type -> previous default `.desktop` name (None: there was none)
    previous: Vec<(String, Option<String>)>,
}

pub fn desktop_entry(exe: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=TMNF Rust\nExec=\"{exe}\" %u\nNoDisplay=true\nTerminal=false\n\
         MimeType={};\n",
        MIMES.join(";")
    )
}

pub fn register(x: &mut dyn Xdg, exe: &Path, backup: &Path) -> Result<Vec<String>, String> {
    let exe = exe.to_str().ok_or("path is not UTF-8")?;
    let mut b: Backup = std::fs::read_to_string(backup).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    for m in MIMES {
        if !b.previous.iter().any(|(k, _)| k == m) {
            let prev = x.query_default(m).filter(|d| d != DESKTOP_NAME);
            b.previous.push((m.to_string(), prev));
        }
    }
    if let Some(d) = backup.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(backup, serde_json::to_string_pretty(&b).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let file = x.applications_dir().join(DESKTOP_NAME);
    x.write_file(&file, &desktop_entry(exe))?;
    let mut lines = vec![format!("{}: written", file.display())];
    for m in MIMES {
        x.set_default(m, DESKTOP_NAME)?;
        lines.push(format!("{m}: default set"));
    }
    Ok(lines)
}

pub fn unregister(x: &mut dyn Xdg, backup: &Path) -> Result<Vec<String>, String> {
    let Some(b) = std::fs::read_to_string(backup).ok().and_then(|s| serde_json::from_str::<Backup>(&s).ok()) else {
        return Ok(vec!["Nothing to do: no backup present.".into()]);
    };
    let mut lines = Vec::new();
    for (m, prev) in &b.previous {
        match prev {
            Some(d) => {
                x.set_default(m, d)?;
                lines.push(format!("{m}: {d} restored"));
            }
            None => lines.push(format!("{m}: no default before (stays without an entry once the file is missing)")),
        }
    }
    x.remove_file(&x.applications_dir().join(DESKTOP_NAME));
    let _ = std::fs::remove_file(backup);
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Fake {
        defaults: BTreeMap<String, String>,
        files: BTreeMap<PathBuf, String>,
    }

    impl Xdg for Fake {
        fn query_default(&mut self, m: &str) -> Option<String> {
            self.defaults.get(m).cloned()
        }
        fn set_default(&mut self, m: &str, d: &str) -> Result<(), String> {
            self.defaults.insert(m.into(), d.into());
            Ok(())
        }
        fn write_file(&mut self, p: &Path, c: &str) -> Result<(), String> {
            self.files.insert(p.to_path_buf(), c.into());
            Ok(())
        }
        fn remove_file(&mut self, p: &Path) {
            self.files.remove(p);
        }
        fn applications_dir(&self) -> PathBuf {
            PathBuf::from("/apps")
        }
    }

    #[test]
    fn round_trip_restores_previous_defaults() {
        let backup = std::env::temp_dir().join(format!("tmf-xdg-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&backup);
        let mut x = Fake::default();
        x.defaults.insert("x-scheme-handler/tmtp".into(), "wine-tm.desktop".into());
        register(&mut x, Path::new("/opt/tmf-client"), &backup).unwrap();
        assert_eq!(x.defaults["x-scheme-handler/tmtp"], DESKTOP_NAME);
        assert!(x.files.values().next().unwrap().contains("Exec=\"/opt/tmf-client\" %u"));
        unregister(&mut x, &backup).unwrap();
        assert_eq!(x.defaults["x-scheme-handler/tmtp"], "wine-tm.desktop");
        assert!(x.files.is_empty() && !backup.exists());
    }
}
