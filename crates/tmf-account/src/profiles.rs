//! The original game's profiles (`Documents\TrackMania\Profiles\<name>.Profile.Gbx`), read only.
//!
//! The online link sits in the GBX header chunk `0x0308C000` (`CGamePlayerProfile` header chunk): two strings, the online login (empty if
//! the profile is not linked to an online account) and the support key derived from
//! the account. The profile choice shows the login as "Account: <login>" (`None` = "Ohne"). The body (progress, keys,
//! the crypted password) is not touched.
//!
//! The name of a profile is the file name up to `.Profile`. Besides `<name>.Profile.Gbx` the original counts
//! variants such as `<name>.Profile-e.Gbx` as profiles of their own (`docs/referenz-original.md`).

use std::fmt;
use std::path::{Path, PathBuf};

use crate::gbx::{Container, lp_string};

const HEADER_CHUNK: u32 = 0x0308_C000;

/// A string that must not leak into logs, messages or files: `Debug` shows only its length.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{} chars>", self.len())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginalProfile {
    /// Name of the profile (file name up to `.Profile`).
    pub name: String,
    pub file: PathBuf,
    /// Not the plain `<name>.Profile.Gbx` (e.g. `-e`, `-e-2`).
    pub variant: bool,
    /// The header could be read; otherwise the account fields are `false`/`None`.
    pub readable: bool,
    /// Online login stored in the profile; `None` = "Ohne".
    pub login: Option<Secret>,
    /// The account's support key is stored too.
    pub support_key: bool,
}

impl OriginalProfile {
    pub fn has_login(&self) -> bool {
        self.login.is_some()
    }

    /// Linked to an online account: login and the support key derived from it are both stored.
    pub fn online_linked(&self) -> bool {
        self.login.is_some() && self.support_key
    }
}

/// `(name, variant)` of `<name>.Profile<-suffix>.Gbx`.
pub fn parse_file_name(file: &str) -> Option<(String, bool)> {
    let lower = file.to_ascii_lowercase();
    let stem = lower.strip_suffix(".gbx")?;
    let at = stem.rfind(".profile")?;
    let suffix = &stem[at + ".profile".len()..];
    let ok = suffix.is_empty()
        || suffix.starts_with('-')
            && suffix[1..]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-');
    (ok && at > 0 && file.is_char_boundary(at))
        .then(|| (file[..at].to_string(), !suffix.is_empty()))
}

/// Login and support key from a profile file; `None` if the header is not readable.
pub fn read_header(bytes: &[u8]) -> Option<(Option<Secret>, bool)> {
    let c = Container::parse(bytes)?;
    let data = c
        .header
        .iter()
        .find(|(id, _)| *id == HEADER_CHUNK)
        .map(|(_, d)| *d)?;
    let (login, after) = lp_string(data, 0)?;
    let (key, _) = lp_string(data, after)?;
    let login = String::from_utf8_lossy(login).into_owned();
    Some((
        (!login.is_empty()).then_some(Secret(login)),
        !key.is_empty(),
    ))
}

fn read_profile(path: &Path, name: String, variant: bool) -> OriginalProfile {
    let header = std::fs::read(path).ok().and_then(|b| read_header(&b));
    let (login, support_key, readable) = match header {
        Some((l, k)) => (l, k, true),
        None => (None, false, false),
    };
    OriginalProfile {
        name,
        file: path.to_path_buf(),
        variant,
        readable,
        login,
        support_key,
    }
}

/// All profiles of the given user folders, sorted by name (case-insensitive), plain files before variants.
pub fn list(user_dirs: &[PathBuf]) -> Vec<OriginalProfile> {
    let mut out: Vec<OriginalProfile> = Vec::new();
    for d in user_dirs {
        let Ok(rd) = std::fs::read_dir(tmf_paths::child_ci(d, "Profiles")) else {
            continue;
        };
        for e in rd.flatten() {
            let path = e.path();
            let Some((name, variant)) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(parse_file_name)
            else {
                continue;
            };
            if path.is_file() && !out.iter().any(|o| o.file == path) {
                out.push(read_profile(&path, name, variant));
            }
        }
    }
    out.sort_by_key(|p| (p.name.to_ascii_lowercase(), p.variant, p.file.clone()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gbx::testing::*;

    fn profile(login: &str, key: &str) -> Vec<u8> {
        profile_file(login, key)
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tmf-account-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Profiles")).unwrap();
        d
    }

    #[test]
    fn file_names() {
        assert_eq!(
            parse_file_name("Anna.Profile.Gbx"),
            Some(("Anna".into(), false))
        );
        assert_eq!(
            parse_file_name("anna.profile.gbx"),
            Some(("anna".into(), false))
        );
        assert_eq!(
            parse_file_name("Anna.Profile-e-2.Gbx"),
            Some(("Anna".into(), true))
        );
        assert_eq!(parse_file_name("Anna.Profile.bak"), None);
        assert_eq!(parse_file_name("Anna.Profiles.Gbx"), None);
        assert_eq!(parse_file_name(".Profile.Gbx"), None);
        assert_eq!(parse_file_name("Anna.Profile-.x.Gbx"), None);
    }

    #[test]
    fn header_tells_login_and_key_without_exposing_them() {
        let (l, k) = read_header(&profile("account-x", "KEY1234567890123")).unwrap();
        assert_eq!(l.as_ref().map(Secret::expose), Some("account-x"));
        assert!(k);
        assert_eq!(format!("{l:?}"), "Some(<9 chars>)");
        assert_eq!(read_header(&profile("", "")).unwrap(), (None, false));
        assert!(read_header(b"nope").is_none());
        let other = file(0x240b_5000, &[(0x0308_c001, vec![0; 8])], b"");
        assert!(read_header(&other).is_none());
    }

    #[test]
    fn list_covers_variants_unreadable_files_and_ignores_the_rest() {
        let d = tmp("list");
        let p = d.join("Profiles");
        std::fs::write(p.join("Zed.Profile.Gbx"), profile("", "")).unwrap();
        std::fs::write(
            p.join("Amy.Profile.Gbx"),
            profile("amy-online", "K0123456789ABCDE"),
        )
        .unwrap();
        std::fs::write(p.join("Amy.Profile-e.Gbx"), profile("", "")).unwrap();
        std::fs::write(p.join("Bob.profile.gbx"), b"").unwrap();
        std::fs::write(p.join("readme.txt"), b"x").unwrap();
        let l = list(std::slice::from_ref(&d));
        let names: Vec<_> = l
            .iter()
            .map(|p| (p.name.as_str(), p.variant, p.readable, p.online_linked()))
            .collect();
        assert_eq!(
            names,
            [
                ("Amy", false, true, true),
                ("Amy", true, true, false),
                ("Bob", false, false, false),
                ("Zed", false, true, false)
            ]
        );
        assert!(l[0].has_login() && !l[1].has_login());
    }
}
