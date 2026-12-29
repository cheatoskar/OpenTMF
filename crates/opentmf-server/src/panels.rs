//! `panels.json` beside `server.toml`: the owner's own panels, read again whenever the file changes.

use crate::stop::STOP;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};
use tmf_mp::admin::{Admin, Reply, Request, Role};
use tmf_mp::panel::{self, Panel};

const FILE: &str = "panels.json";
/// Name of the file among the sources of panels.
const SOURCE: &str = "file";
const EVERY: Duration = Duration::from_secs(2);

#[cfg(test)]
pub const EXAMPLE: &str = include_str!("../panels.example.json");

/// `None`: there is no such file.
pub fn read(path: &Path) -> Result<Option<Vec<Panel>>, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let file = match std::fs::File::open(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        f => f.map_err(|e| format!("{name}: {e}"))?,
    };
    let mut bytes = Vec::new();
    file.take(panel::MAX_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|e| format!("{name}: {e}"))?;
    panel::parse(&bytes).map(Some).map_err(|e| format!("{name}: {e}"))
}

struct Watcher {
    path: PathBuf,
    /// Of the last look; `None`: no file.
    seen: Option<(SystemTime, u64)>,
}

impl Watcher {
    /// What to say in the log, if anything has changed. With a mistake in the file the panels stay as they are.
    fn look(&mut self, admin: &dyn Admin) -> Option<String> {
        let now = std::fs::metadata(&self.path).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        if now == self.seen {
            return None;
        }
        self.seen = now;
        let panels = match read(&self.path) {
            Ok(p) => p.unwrap_or_default(),
            Err(e) => return Some(format!("{e}; the panels stay as they are")),
        };
        let n = panels.len();
        Some(match admin.handle(Role::Owner, Request::SetPanels { from: SOURCE.into(), panels, seconds: None }) {
            Reply::Error { text, .. } => format!("{FILE}: {text}"),
            _ => format!("{FILE}: {n} panels"),
        })
    }
}

pub fn watch(config: &Path, admin: Arc<dyn Admin>, log: fn(&str)) {
    let mut w = Watcher { path: config.with_file_name(FILE), seen: None };
    let run = move || {
        while !STOP.load(Ordering::Relaxed) {
            if let Some(line) = w.look(&*admin) {
                log(&line);
            }
            std::thread::sleep(EVERY);
        }
    };
    if let Err(e) = std::thread::Builder::new().name("panels".into()).spawn(run) {
        log(&format!("{FILE} is not read: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake(Mutex<Vec<Vec<String>>>);

    impl Admin for Fake {
        fn handle(&self, _: Role, r: Request) -> Reply {
            let Request::SetPanels { from, panels, .. } = r else { panic!() };
            assert_eq!(from, SOURCE);
            self.0.lock().unwrap().push(panels.into_iter().map(|p| p.id).collect());
            Reply::Done
        }
        fn upload(&self, _: Role, _: &str, _: Vec<u8>) -> Reply {
            Reply::Done
        }
        fn check_code(&self, _: &str) -> bool {
            false
        }
    }

    #[test]
    fn the_file_is_read_again_when_it_changes() {
        let dir = std::env::temp_dir().join(format!("opentmf-panels-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, admin) = (dir.join(FILE), Fake::default());
        let mut w = Watcher { path: path.clone(), seen: None };
        assert_eq!(w.look(&admin), None, "no file, nothing to do");
        std::fs::write(&path, EXAMPLE).unwrap();
        assert_eq!(w.look(&admin).unwrap(), "panels.json: 2 panels");
        assert_eq!(w.look(&admin), None);
        std::fs::write(&path, "[{\"id\":\"club\"").unwrap();
        assert!(w.look(&admin).unwrap().contains("stay as they are"));
        assert_eq!(w.look(&admin), None, "said once");
        std::fs::write(&path, vec![b' '; panel::MAX_BYTES * 4]).unwrap();
        assert!(w.look(&admin).unwrap().contains("more than"));
        std::fs::remove_file(&path).unwrap();
        w.look(&admin);
        assert_eq!(*admin.0.lock().unwrap(), [vec!["club".to_string(), "join".into()], Vec::new()]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_example_is_the_one_of_the_manual() {
        let docs = include_str!("../../../docs/SERVER-PANELS.md").replace('\r', "");
        assert!(docs.contains(EXAMPLE.replace('\r', "").trim()));
        assert_eq!(panel::parse(EXAMPLE.as_bytes()).unwrap().len(), 2);
    }
}
