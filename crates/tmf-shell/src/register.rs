//! Per-user association of `tmtp://` and `.Gbx` files with this client.
//!
//! The original registers both machine-wide at install time. This module only
//! ever writes below the current user's class keys, backs up what stood there first, and `unregister` puts it
//! back. It never touches the machine hive and never runs unless the user asks (`--register`).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::registry::{Hive, Registry, Tree, Value};

/// ProgID of our `.Gbx` handler.
pub const PROG_ID: &str = "TMNFRust.gbx";
const LINK_KEY: &str = "tmtp";
const EXT_KEY: &str = ".gbx";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Targets {
    /// `tmtp://` links (TMX "Play" button).
    pub links: bool,
    /// `.Gbx` files (double click on `.Challenge.Gbx` / `.Replay.Gbx`).
    pub files: bool,
}

impl Targets {
    pub const ALL: Targets = Targets { links: true, files: true };
}

#[derive(Serialize, Deserialize, Default)]
struct Backup {
    version: u32,
    exe: String,
    entries: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    key: String,
    /// What stood in the user hive before our first registration (`None`: nothing).
    before: Option<Tree>,
    /// What we wrote; `unregister` only removes it while it is still exactly this.
    written: Tree,
}

fn command_for(exe: &str) -> String {
    format!("\"{exe}\" \"%1\"")
}

fn link_tree(exe: &str) -> Tree {
    let mut t = Tree::default();
    t.set("", "", Value::Str("URL:tmtp protocol".into()));
    t.set("", "URL Protocol", Value::Str(String::new()));
    t.set("DefaultIcon", "", Value::Str(format!("\"{exe}\",0")));
    t.set(r"shell\open\command", "", Value::Str(command_for(exe)));
    t
}

fn progid_tree(exe: &str) -> Tree {
    let mut t = Tree::default();
    t.set("", "", Value::Str("TMNF Rust: Gbx file".into()));
    t.set("DefaultIcon", "", Value::Str(format!("\"{exe}\",0")));
    t.set(r"shell\open\command", "", Value::Str(command_for(exe)));
    t
}

fn ext_tree(before: Option<&Tree>) -> Tree {
    let mut t = before.cloned().unwrap_or_default();
    t.set("", "", Value::Str(PROG_ID.into()));
    t.set("OpenWithProgids", PROG_ID, Value::Str(String::new()));
    t
}

fn load_backup(path: &Path) -> Result<Backup, String> {
    match std::fs::read_to_string(path) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Backup { version: 1, ..Default::default() }),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn save_backup(path: &Path, b: &Backup) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(b).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// One German line per step, for the console.
    pub lines: Vec<String>,
}

/// Registers this client for the chosen targets. The backup is written before the first change, and a key
/// that is already ours keeps its original backup.
pub fn register(reg: &mut dyn Registry, exe: &Path, backup: &Path, targets: Targets) -> Result<Report, String> {
    let exe = exe.to_str().ok_or("path of the executable is not UTF-8")?;
    let mut b = load_backup(backup)?;
    b.version = 1;
    b.exe = exe.to_string();
    let mut report = Report::default();
    let mut plan: Vec<(String, Option<Tree>, Tree)> = Vec::new();
    // `before` is what stood there at our very first registration, `current` what is there now.
    let state = |b: &Backup, key: &str| -> Result<(Option<Tree>, Option<Tree>), String> {
        let current = reg.read_tree(Hive::User, key)?;
        match b.entries.iter().find(|e| e.key == key) {
            Some(e) => Ok((e.before.clone(), current)),
            None => Ok((current.clone(), current)),
        }
    };
    if targets.links {
        let (before, _) = state(&b, LINK_KEY)?;
        plan.push((LINK_KEY.into(), before, link_tree(exe)));
    }
    if targets.files {
        let (before, _) = state(&b, PROG_ID)?;
        plan.push((PROG_ID.into(), before, progid_tree(exe)));
        // The extension key keeps its other content; only the default value and the Open-with entry change.
        let (before, current) = state(&b, EXT_KEY)?;
        plan.push((EXT_KEY.into(), before, ext_tree(current.as_ref())));
    }
    // Everything is planned: persist the backup first, then change the registry.
    for (key, before, written) in &plan {
        match b.entries.iter_mut().find(|e| &e.key == key) {
            Some(e) => e.written = written.clone(),
            None => b.entries.push(Entry { key: key.clone(), before: before.clone(), written: written.clone() }),
        }
    }
    save_backup(backup, &b)?;
    for (key, before, written) in &plan {
        reg.write_tree(key, written)?;
        report.lines.push(match before {
            Some(_) => format!("{key}: registered (previous user entry backed up)"),
            None => format!("{key}: registered (no previous user entry)"),
        });
    }
    reg.notify_changed();
    Ok(report)
}

/// Undoes `register`: removes what we wrote and restores the saved entries. A key that was changed by someone
/// else since is left alone and reported.
pub fn unregister(reg: &mut dyn Registry, backup: &Path) -> Result<Report, String> {
    let mut b = load_backup(backup)?;
    let mut report = Report::default();
    if b.entries.is_empty() {
        report.lines.push("Nothing to do: there is no backup (nothing registered).".into());
        return Ok(report);
    }
    let mut left = Vec::new();
    for e in std::mem::take(&mut b.entries) {
        let current = reg.read_tree(Hive::User, &e.key)?;
        if current.as_ref().is_some_and(|c| *c != e.written) {
            report.lines.push(format!("{}: changed since registration, left untouched", e.key));
            left.push(e);
            continue;
        }
        match &e.before {
            Some(t) => {
                reg.write_tree(&e.key, t)?;
                report.lines.push(format!("{}: old entry restored", e.key));
            }
            None => {
                reg.delete_tree(&e.key)?;
                report.lines.push(format!("{}: removed", e.key));
            }
        }
    }
    reg.notify_changed();
    if left.is_empty() {
        let _ = std::fs::remove_file(backup);
    } else {
        b.entries = left;
        save_backup(backup, &b)?;
    }
    Ok(report)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Assoc {
    /// Open command that is in effect (user hive wins over machine hive), if any.
    pub command: Option<String>,
    pub hive: Option<Hive>,
    /// The command starts with our own program.
    pub ours: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Status {
    pub links: Assoc,
    pub files: Assoc,
}

fn open_command(t: &Tree, base: &str) -> Option<String> {
    t.get_str(&format!(r"{base}shell\open\command"), "").map(str::to_string)
}

fn effective_link(reg: &dyn Registry, exe: &str) -> Result<Assoc, String> {
    for hive in [Hive::User, Hive::Machine] {
        if let Some(c) = reg.read_tree(hive, LINK_KEY)?.and_then(|t| open_command(&t, "")) {
            let ours = c.contains(exe);
            return Ok(Assoc { command: Some(c), hive: Some(hive), ours });
        }
    }
    Ok(Assoc { command: None, hive: None, ours: false })
}

fn effective_files(reg: &dyn Registry, exe: &str) -> Result<Assoc, String> {
    for hive in [Hive::User, Hive::Machine] {
        let Some(ext) = reg.read_tree(hive, EXT_KEY)? else { continue };
        let Some(prog) = ext.get_str("", "").filter(|p| !p.is_empty()) else { continue };
        // The ProgID is looked up in the same hive first, then in the other one, like HKCR does.
        for h in [hive, Hive::User, Hive::Machine] {
            if let Some(c) = reg.read_tree(h, prog)?.and_then(|t| open_command(&t, "")) {
                let ours = c.contains(exe);
                return Ok(Assoc { command: Some(c), hive: Some(hive), ours });
            }
        }
    }
    Ok(Assoc { command: None, hive: None, ours: false })
}

pub fn status(reg: &dyn Registry, exe: &Path) -> Result<Status, String> {
    let exe = exe.to_str().ok_or("path of the executable is not UTF-8")?;
    Ok(Status { links: effective_link(reg, exe)?, files: effective_files(reg, exe)? })
}

impl Status {
    pub fn describe(&self) -> Vec<String> {
        let one = |name: &str, a: &Assoc| match (&a.command, a.hive) {
            (Some(c), Some(h)) => format!(
                "{name}: {} ({}) {c}",
                if a.ours { "this client" } else { "other program" },
                if h == Hive::User { "user" } else { "machine" }
            ),
            _ => format!("{name}: not registered"),
        };
        vec![one("tmtp:// links", &self.links), one(".Gbx files", &self.files)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::MemRegistry;

    const EXE: &str = r"C:\Games\tmnf-rust\tmf-client.exe";

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("tmf-shell-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("backup.json")
    }

    fn original() -> MemRegistry {
        let mut r = MemRegistry::default();
        let mut t = Tree::default();
        t.set(r"shell\open\command", "", Value::Str(r#""C:\TM\TmForever.exe" /useexedir /singleinst /url="%1""#.into()));
        r.machine.insert("tmtp".into(), t);
        let mut ext = Tree::default();
        ext.set("", "", Value::Str("TrackMania.gbx".into()));
        r.machine.insert(".gbx".into(), ext);
        let mut p = Tree::default();
        p.set(r"shell\open\command", "", Value::Str(r#""C:\TM\TmForever.exe" /useexedir /singleinst /file="%1""#.into()));
        r.machine.insert("trackmania.gbx".into(), p);
        r
    }

    #[test]
    fn register_and_unregister_restore_a_clean_user_hive() {
        let mut reg = original();
        let backup = tmp("clean");
        let before = reg.machine.clone();
        let rep = register(&mut reg, Path::new(EXE), &backup, Targets::ALL).unwrap();
        assert_eq!(rep.lines.len(), 3);
        let st = status(&reg, Path::new(EXE)).unwrap();
        assert!(st.links.ours && st.files.ours);
        assert_eq!(st.links.command.as_deref(), Some(r#""C:\Games\tmnf-rust\tmf-client.exe" "%1""#));
        assert_eq!(reg.machine, before, "machine hive is never written");
        unregister(&mut reg, &backup).unwrap();
        assert!(reg.user.is_empty(), "{:?}", reg.user.keys().collect::<Vec<_>>());
        let st = status(&reg, Path::new(EXE)).unwrap();
        assert!(!st.links.ours && !st.files.ours);
        assert!(st.links.command.unwrap().contains("TmForever.exe"));
        assert!(!backup.exists());
    }

    #[test]
    fn existing_user_entries_come_back() {
        let mut reg = original();
        let mut mine = Tree::default();
        mine.set("", "", Value::Str("URL:tmtp protocol".into()));
        mine.set(r"shell\open\command", "", Value::Str("other.exe %1".into()));
        reg.user.insert("tmtp".into(), mine.clone());
        let mut ext = Tree::default();
        ext.set("", "", Value::Str("Other.gbx".into()));
        ext.set("PerceivedType", "", Value::Str("text".into()));
        reg.user.insert(".gbx".into(), ext.clone());
        let backup = tmp("existing");
        register(&mut reg, Path::new(EXE), &backup, Targets::ALL).unwrap();
        assert_ne!(reg.user["tmtp"], mine);
        let written_ext = &reg.user[".gbx"];
        assert_eq!(written_ext.get_str("", ""), Some(PROG_ID));
        assert!(written_ext.children.contains_key("PerceivedType"), "other content of the key stays");
        // registering twice keeps the very first backup
        register(&mut reg, Path::new(EXE), &backup, Targets::ALL).unwrap();
        unregister(&mut reg, &backup).unwrap();
        assert_eq!(reg.user["tmtp"], mine);
        assert_eq!(reg.user[".gbx"], ext);
        assert!(!reg.user.contains_key(&PROG_ID.to_ascii_lowercase()));
    }

    #[test]
    fn changed_key_is_left_alone() {
        let mut reg = original();
        let backup = tmp("changed");
        register(&mut reg, Path::new(EXE), &backup, Targets { links: true, files: false }).unwrap();
        let mut other = reg.user["tmtp"].clone();
        other.set(r"shell\open\command", "", Value::Str("someone-else.exe".into()));
        reg.user.insert("tmtp".into(), other.clone());
        let rep = unregister(&mut reg, &backup).unwrap();
        assert!(rep.lines[0].contains("changed"));
        assert_eq!(reg.user["tmtp"], other);
        assert!(backup.exists(), "entry stays in the backup");
    }

    #[test]
    fn only_selected_targets_are_written() {
        let mut reg = original();
        let backup = tmp("links");
        register(&mut reg, Path::new(EXE), &backup, Targets { links: true, files: false }).unwrap();
        assert!(reg.user.contains_key("tmtp") && !reg.user.contains_key(".gbx"));
        let st = status(&reg, Path::new(EXE)).unwrap();
        assert!(st.links.ours && !st.files.ours);
    }

    #[test]
    fn unregister_without_backup_is_harmless() {
        let mut reg = original();
        let rep = unregister(&mut reg, &tmp("none")).unwrap();
        assert!(rep.lines[0].contains("Nothing to do"));
        assert!(reg.user.is_empty());
    }
}
