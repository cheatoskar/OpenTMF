//! Optional access log: with `TMF_PAK_TRACE=<file>` every file that is opened is appended once:
//! `P<TAB>pack<TAB>path` (read whole), `S<TAB>pack<TAB>path<TAB>consumed<TAB>len` (stream, written
//! when it is dropped; a bulk header scan consumes only a prefix) and `L<TAB>path` (loose game
//! file). Without the variable only one cached lookup of the environment happens.

use std::collections::HashSet;
use std::fs::File;
use std::io::Write as _;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

struct Sink {
    file: File,
    seen: HashSet<String>,
}

static SINK: OnceLock<Option<Mutex<Sink>>> = OnceLock::new();

fn sink() -> Option<&'static Mutex<Sink>> {
    SINK.get_or_init(|| {
        let path = std::env::var_os("TMF_PAK_TRACE")?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()?;
        Some(Mutex::new(Sink {
            file,
            seen: HashSet::new(),
        }))
    })
    .as_ref()
}

fn emit(line: String) {
    let Some(sink) = sink() else { return };
    let Ok(mut s) = sink.lock() else { return };
    if s.seen.insert(line.clone()) {
        let _ = writeln!(s.file, "{line}");
    }
}

pub(crate) fn enabled() -> bool {
    sink().is_some()
}

pub(crate) fn pak(pack: &str, path: &str) {
    if enabled() {
        emit(format!("P\t{pack}\t{path}"));
    }
}

pub(crate) fn stream(pack: &str, path: &str, consumed: usize, len: usize) {
    emit(format!("S\t{pack}\t{path}\t{consumed}\t{len}"));
}

pub(crate) fn loose(path: &Path) {
    if enabled() {
        emit(format!("L\t{}", path.display()));
    }
}
