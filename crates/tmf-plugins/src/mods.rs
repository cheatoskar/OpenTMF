//! `get_mod_packs` (spec 8.6): the environment mods the client can choose for the `ResourcePacks.*` settings.

use crate::abi::OtmfModPack;
use crate::{cstring, lock, Plugin};
use std::ffi::CString;
use std::sync::Mutex;

/// A mod ZIP as the client finds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModFile {
    /// Folder name of the game (`Speed` for Desert).
    pub environment: &'static str,
    pub file: String,
    pub path: String,
}

type Lister = Box<dyn Fn() -> Vec<ModFile> + Send>;

static LISTER: Mutex<Option<Lister>> = Mutex::new(None);
/// By plugin tag: the strings of its last answer, which it may still read.
static KEPT: Mutex<Vec<(u64, Vec<[CString; 3]>)>> = Mutex::new(Vec::new());

/// Said once at start: how the client looks the ZIPs up.
pub fn set_lister(f: impl Fn() -> Vec<ModFile> + Send + 'static) {
    *lock(&LISTER) = Some(Box::new(f));
}

pub(crate) fn list<R>(p: &Plugin, give: impl FnOnce(&[OtmfModPack]) -> R) -> R {
    let files = lock(&LISTER).as_ref().map(|f| f()).unwrap_or_default();
    let strings: Vec<_> = files.iter().map(|m| [cstring(m.environment), cstring(&m.file), cstring(&m.path)]).collect();
    let rows: Vec<_> = strings.iter().map(|[e, f, p]| OtmfModPack { environment: e.as_ptr(), file: f.as_ptr(), path: p.as_ptr() }).collect();
    let mut kept = lock(&KEPT);
    kept.retain(|k| k.0 != p.tag);
    kept.push((p.tag, strings));
    give(&rows)
}
