//! Test hook `TMF_PARTLOG=<file>`: where the moving parts of the track are in every picture, to compare two computers or two
//! seats. A line: ms of the clock of the computer, seat, what.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

static LOG: LazyLock<Option<Mutex<BufWriter<File>>>> = LazyLock::new(|| {
    let path = std::env::var_os("TMF_PARTLOG")?;
    File::create(path).inspect_err(|e| eprintln!("TMF_PARTLOG: {e}")).ok().map(|f| Mutex::new(BufWriter::new(f)))
});

pub fn note(seat: usize, line: impl FnOnce() -> String) {
    let Some(log) = &*LOG else { return };
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let mut f = log.lock().unwrap_or_else(|e| e.into_inner());
    // Whoever ends the program does not wait for this file.
    let _ = writeln!(f, "{ms} {seat} {}", line()).and_then(|()| f.flush());
}
