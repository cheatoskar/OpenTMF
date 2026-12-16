//! Files handed to the app with "Open with" / "Share": what they are (by content, not by name) and where the copy
//! goes. Plain Rust, tested on the host; the Android side (`intent.rs`) only fetches the bytes.

use std::path::{Path, PathBuf};

/// Larger files are no track or replay (TMX caps both far lower).
pub const MAX_BYTES: usize = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Challenge,
    Replay,
}

impl Kind {
    fn suffix(self) -> &'static str {
        match self {
            Kind::Challenge => ".Challenge.Gbx",
            Kind::Replay => ".Replay.Gbx",
        }
    }
}

/// Class of a GBX file from its header: "GBX", u16 version, format bytes (3 in version 3, 4 from version 4 on),
/// u32 class id. Old ids as in `tmf_library::gbx::normalize_id`.
pub fn kind(bytes: &[u8]) -> Option<Kind> {
    if bytes.get(..3)? != b"GBX" {
        return None;
    }
    let version = u16::from_le_bytes([*bytes.get(3)?, *bytes.get(4)?]);
    let at = match version {
        3 => 8,
        4..=6 => 9,
        _ => return None,
    };
    match u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) {
        0x0304_3000 | 0x2400_3000 => Some(Kind::Challenge),
        0x0309_3000 | 0x2407_E000 => Some(Kind::Replay),
        _ => None,
    }
}

/// File name for the copy: the sender's name without its GBX suffixes, plus the suffix of the real class. The
/// client decides live vs. replay by `.challenge` in the name (`sim_factory::is_challenge`), so the stem keeps no
/// dots: a replay called `x.Challenge (1).Gbx` must not be driven.
pub fn file_name(display: Option<&str>, kind: Kind) -> String {
    let raw = display.map(|d| d.rsplit(['/', '\\']).next().unwrap_or(d)).unwrap_or("").trim();
    let mut stem = raw;
    for suffix in [".gbx", ".challenge", ".map", ".replay"] {
        if stem.len() >= suffix.len() && stem.is_char_boundary(stem.len() - suffix.len()) && stem[stem.len() - suffix.len()..].eq_ignore_ascii_case(suffix) {
            stem = &stem[..stem.len() - suffix.len()];
        }
    }
    let mut clean: String = stem
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|.".contains(c) { '_' } else { c })
        .take(100)
        .collect();
    clean = clean.trim_matches([' ', '_']).to_string();
    if clean.is_empty() {
        clean = "Datei".to_string();
    }
    clean + kind.suffix()
}

/// Writes the copy to `<dir>/<name>` (an older copy of the same name is replaced) and returns its path; an error for
/// anything that is no track or replay.
pub fn store(dir: &Path, display: Option<&str>, bytes: &[u8]) -> Result<PathBuf, String> {
    let kind = kind(bytes).ok_or_else(|| format!("neither a track nor a replay ({} bytes)", bytes.len()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(file_name(display, kind));
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}
