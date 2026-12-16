//! Which edition the install is, from its `Nadeo.ini`.
//!
//! The original reads the key `Key` of `Nadeo.ini`: the value `Ask` makes the
//! install a paying one. The United install carries
//! `Key=Ask`, the free Nations install has no `Key` line. The `Distro` line only names the distribution.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallKind {
    /// `Key=Ask`: the install asks for a player key (TrackMania United Forever).
    Paying,
    /// `Nadeo.ini` without `Key=Ask` (TrackMania Nations Forever, free).
    Free,
    /// No readable `Nadeo.ini`.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    pub kind: InstallKind,
    /// `Distro`, e.g. the distribution tag of the shop; informational.
    pub distro: Option<String>,
    /// Folder name below `Documents` (`UserSubDir`, default `TrackMania`).
    pub user_sub_dir: String,
}

/// Value of `key` in an INI text (keys compare case-insensitively, values are trimmed).
pub fn ini_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_string())
}

pub fn parse(text: &str) -> Install {
    let paying = ini_value(text, "Key").is_some_and(|k| k.eq_ignore_ascii_case("Ask"));
    Install {
        kind: if paying {
            InstallKind::Paying
        } else {
            InstallKind::Free
        },
        distro: ini_value(text, "Distro").filter(|d| !d.is_empty()),
        user_sub_dir: ini_value(text, "UserSubDir")
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "TrackMania".into()),
    }
}

/// Reads `<game_dir>/Nadeo.ini` (read only).
pub fn read(game_dir: &Path) -> Install {
    match std::fs::read(tmf_paths::child_ci(game_dir, "Nadeo.ini")) {
        Ok(b) => parse(&String::from_utf8_lossy(&b)),
        Err(_) => Install {
            kind: InstallKind::Unknown,
            distro: None,
            user_sub_dir: "TrackMania".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_ask_makes_a_paying_install() {
        let t =
            "[TmForever]\r\nVersion=2.11.26\r\nUserSubDir=TrackMania\r\nKey=Ask\r\nDistro=XYZ\r\n";
        assert_eq!(
            parse(t),
            Install {
                kind: InstallKind::Paying,
                distro: Some("XYZ".into()),
                user_sub_dir: "TrackMania".into()
            }
        );
        assert_eq!(parse("[TmForever]\nkey = ask\n").kind, InstallKind::Paying);
    }

    #[test]
    fn no_key_line_is_the_free_install() {
        let i = parse("[TmForever]\nVersion=2.11.26\nDistro=ABC\n");
        assert_eq!(
            (i.kind, i.user_sub_dir.as_str()),
            (InstallKind::Free, "TrackMania")
        );
        assert_eq!(parse("Key=Other\n").kind, InstallKind::Free);
    }

    #[test]
    fn missing_file_is_unknown() {
        let d = std::env::temp_dir().join(format!("tmf-account-ini-{}", std::process::id()));
        assert_eq!(read(&d).kind, InstallKind::Unknown);
    }
}
