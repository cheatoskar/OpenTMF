//! Keys of the servers joined last, by address: whoever answers there next time has to be the same one. Game and launcher
//! share the file. Nothing in it is secret, but it says where somebody plays: it is short and can be cleared.

use crate::invite::Invite;
use crate::secure::Id;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX: usize = 32;
const MAX_FILE: u64 = 64 * 1024;
pub const FILE: &str = "known_servers.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    address: String,
    server: String,
}

/// Another server than the one known under this address: it was set up anew, or somebody pretends to be it. Only the
/// player can find out, by asking its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stranger {
    pub address: String,
}

pub struct Known {
    path: PathBuf,
    /// The latest last.
    list: Vec<Entry>,
}

impl Known {
    /// `dir`: the data folder. A damaged file counts as empty, as on the first start.
    pub fn load(dir: &Path) -> Known {
        let path = dir.join(FILE);
        let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_FILE);
        let list = if small { std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() } else { Vec::new() };
        Known { path, list }
    }

    fn key(&self, address: &str) -> Option<Id> {
        self.list.iter().find(|e| e.address == address).and_then(|e| Id::parse(&e.server))
    }

    /// Whom to expect; `None`: nobody knows yet, the first one is remembered with [`Known::learn`].
    pub fn expected(&self, to: &Invite) -> Result<Option<Id>, Stranger> {
        match (to.server, self.key(&name(to))) {
            (Some(new), Some(old)) if new != old => Err(Stranger { address: name(to) }),
            (new, old) => Ok(new.or(old)),
        }
    }

    /// After a connection that proved the key.
    pub fn learn(&mut self, to: &Invite, server: Id) -> Result<(), String> {
        let address = name(to);
        let new = Entry { address, server: server.text() };
        if self.list.last() == Some(&new) {
            return Ok(());
        }
        self.list.retain(|e| e.address != new.address);
        self.list.push(new);
        self.list.drain(..self.list.len().saturating_sub(MAX));
        self.save()
    }

    /// The player has asked and trusts the new one.
    pub fn forget(&mut self, address: &str) -> Result<(), String> {
        self.list.retain(|e| e.address != address);
        self.save()
    }

    pub fn clear(&mut self) -> Result<(), String> {
        self.list.clear();
        self.save()
    }

    fn save(&self) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("the known servers could not be saved: {e}");
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(fail)?;
        }
        let part = self.path.with_extension(format!("{:016x}", crate::crypto::random_id()));
        std::fs::write(&part, serde_json::to_vec_pretty(&self.list).map_err(|e| e.to_string())?).map_err(fail)?;
        std::fs::rename(&part, &self.path).map_err(fail)
    }
}

/// With the port, so that two servers on one machine are two.
fn name(to: &Invite) -> String {
    format!("{} {}", to.host.to_ascii_lowercase(), to.port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_key_under_a_known_address_is_noticed() {
        let dir = std::env::temp_dir().join(format!("opentmf-known-{}", std::process::id()));
        let mut k = Known::load(&dir);
        let to = |key: Option<u8>, port| Invite { host: "Example.org".into(), port, server: key.map(|k| Id([k; 32])) };
        assert_eq!(k.expected(&to(None, 5)), Ok(None));
        k.learn(&to(None, 5), Id([1; 32])).unwrap();
        let mut k = Known::load(&dir);
        assert_eq!(k.expected(&to(None, 5)), Ok(Some(Id([1; 32]))));
        assert_eq!(k.expected(&to(Some(1), 5)), Ok(Some(Id([1; 32]))));
        assert_eq!(k.expected(&to(Some(2), 6)), Ok(Some(Id([2; 32]))), "another port, another server");
        let Err(s) = k.expected(&to(Some(2), 5)) else { panic!("silently accepted") };
        k.forget(&s.address).unwrap();
        assert_eq!(k.expected(&to(Some(2), 5)), Ok(Some(Id([2; 32]))));
        (0..100).for_each(|p| k.learn(&to(None, p + 10), Id([3; 32])).unwrap());
        assert_eq!(Known::load(&dir).list.len(), MAX);
        k.clear().unwrap();
        assert!(Known::load(&dir).list.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
