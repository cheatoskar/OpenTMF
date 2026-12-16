//! What the original would offer on this machine: United (all environments and game modes) or Nations (Stadium,
//! pure race tracks). The status is the install plus one switch of the system configuration, nothing else is
//! checked offline.
//!
//! Sources: `Nadeo.ini` `Key=Ask` makes the install a paying one;
//! a paying install only starts if the launcher registered the player key (the flag of
//! chunk `0x0B00504D`); the paying-solo check is the paying-install check and not "online with a free
//! account". The online half needs the master server and is not available (online is out of scope), so offline the
//! answer is the install's.
//!
//! What the original does without it (callers of the paying-solo check): a new track in the editor goes straight to
//! Stadium, the challenge type choice of the objectives dialog is disabled,
//! and starting a track that is not a pure race track is refused with
//! "In TrackMania Nations, you can only play on pure race tracks". The free install
//! has no data of the other environments at all (its `GameData\Tracks\Campaigns` holds only `Nations`).

use std::path::{Path, PathBuf};

use crate::config;
use crate::install::{self, InstallKind};

/// Original message ids (English source strings; translate through the game's `.mo` files).
pub mod msgid {
    /// Shown at startup by a paying install without a registered key; the game then quits.
    pub const REGISTER_KEY: &str = "Please register your player key with the game launcher.";
    /// `ChallengeMainLoop`: shown when a non-race track is started without United.
    pub const NATIONS_RACE_ONLY: &str =
        "In TrackMania Nations, you can only play on pure race tracks";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edition {
    Nations,
    United,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    /// Paying install with a registered key: runs as United.
    PayingInstallRegistered,
    /// Free install: Nations.
    FreeInstall,
    /// Paying install without a registered key (or without a readable configuration): the original refuses to start.
    KeyNotRegistered,
    /// No `Nadeo.ini` found: treated as Nations.
    InstallUnknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entitlement {
    pub edition: Edition,
    pub basis: Basis,
}

/// What to tell a player who does not have United.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notice {
    /// The original's message (English id), if it has one for this case.
    pub original: &'static str,
    /// Draft hint of ours (no original text exists for it).
    pub hint: &'static str,
}

impl Entitlement {
    pub fn from_parts(install: InstallKind, key_registered: Option<bool>) -> Entitlement {
        let (edition, basis) = match (install, key_registered) {
            (InstallKind::Paying, Some(true)) => (Edition::United, Basis::PayingInstallRegistered),
            (InstallKind::Paying, _) => (Edition::Nations, Basis::KeyNotRegistered),
            (InstallKind::Free, _) => (Edition::Nations, Basis::FreeInstall),
            (InstallKind::Unknown, _) => (Edition::Nations, Basis::InstallUnknown),
        };
        Entitlement { edition, basis }
    }

    /// Reads `Nadeo.ini` of `game_dir` and the system configuration of the first of `user_dirs` that has one.
    pub fn detect(game_dir: &Path, user_dirs: &[PathBuf]) -> Entitlement {
        let kind = install::read(game_dir).kind;
        let registered = (kind == InstallKind::Paying)
            .then(|| {
                user_dirs.iter().find_map(|d| {
                    let file = tmf_paths::resolve_ci(d, "Config/Default.SystemConfig.Gbx")?;
                    Some(
                        std::fs::read(file)
                            .ok()
                            .and_then(|b| config::player_key_registered(&b)),
                    )
                })
            })
            .flatten()
            .flatten();
        Entitlement::from_parts(kind, registered)
    }

    pub fn united(&self) -> bool {
        self.edition == Edition::United
    }

    /// Campaign folder below `GameData\Tracks\Campaigns` (`Nations`, `United`, `StarTrack`, ...).
    pub fn allows_campaign(&self, folder: &str) -> bool {
        self.united() || folder.eq_ignore_ascii_case("Nations")
    }

    /// Environment by its menu name or collection (`Stadium`, `Snow`/`Alpine`, ...).
    pub fn allows_environment(&self, name: &str) -> bool {
        self.united() || name.eq_ignore_ascii_case("Stadium")
    }

    /// Game mode (`Race`, `Platform`, `Stunts`, `Puzzle`).
    pub fn allows_mode(&self, mode: &str) -> bool {
        self.united() || mode.eq_ignore_ascii_case("Race")
    }

    /// Message for a player without United, `None` for United.
    pub fn notice(&self) -> Option<Notice> {
        let hint = "Unlock United in the original game (register the player key in the launcher); this client only reads the status.";
        match self.basis {
            Basis::PayingInstallRegistered => None,
            Basis::KeyNotRegistered => Some(Notice {
                original: msgid::REGISTER_KEY,
                hint,
            }),
            Basis::FreeInstall | Basis::InstallUnknown => Some(Notice {
                original: msgid::NATIONS_RACE_ONLY,
                hint,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gbx::testing::*;

    #[test]
    fn status_follows_install_and_registration() {
        use InstallKind::*;
        let e = |i, k| Entitlement::from_parts(i, k);
        assert_eq!(
            e(Paying, Some(true)),
            Entitlement {
                edition: Edition::United,
                basis: Basis::PayingInstallRegistered
            }
        );
        assert_eq!(e(Paying, Some(false)).basis, Basis::KeyNotRegistered);
        assert_eq!(e(Paying, None).edition, Edition::Nations);
        assert_eq!(
            e(Free, Some(true)).edition,
            Edition::Nations,
            "a registered flag does not turn a free install into United"
        );
        assert_eq!(e(Unknown, Some(true)).basis, Basis::InstallUnknown);
    }

    #[test]
    fn nations_gets_stadium_race_and_the_nations_campaign() {
        let n = Entitlement::from_parts(InstallKind::Free, None);
        let u = Entitlement::from_parts(InstallKind::Paying, Some(true));
        assert!(
            n.allows_environment("Stadium")
                && !n.allows_environment("Snow")
                && !n.allows_environment("Alpine")
        );
        assert!(n.allows_mode("Race") && !n.allows_mode("Stunts") && !n.allows_mode("Platform"));
        assert!(
            n.allows_campaign("Nations")
                && !n.allows_campaign("United")
                && !n.allows_campaign("StarTrack")
        );
        assert!(
            u.allows_environment("Bay")
                && u.allows_mode("Puzzle")
                && u.allows_campaign("StarTrack")
        );
        assert!(u.notice().is_none());
        assert_eq!(n.notice().unwrap().original, msgid::NATIONS_RACE_ONLY);
        assert_eq!(
            Entitlement::from_parts(InstallKind::Paying, None)
                .notice()
                .unwrap()
                .original,
            msgid::REGISTER_KEY
        );
    }

    fn game(tag: &str, ini: &str, registered: Option<u32>) -> (PathBuf, Vec<PathBuf>) {
        let d = std::env::temp_dir().join(format!("tmf-account-ent-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (g, u) = (d.join("game"), d.join("user"));
        std::fs::create_dir_all(u.join("Config")).unwrap();
        std::fs::create_dir_all(&g).unwrap();
        std::fs::write(g.join("Nadeo.ini"), ini).unwrap();
        if let Some(flag) = registered {
            let mut data = lp("");
            for v in [flag, 0, 1] {
                data.extend(v.to_le_bytes());
            }
            let mut body = skippable(0x0B00_504D, &data);
            body.extend(0xFACA_DE01u32.to_le_bytes());
            std::fs::write(
                u.join("Config").join("Default.SystemConfig.Gbx"),
                file(0x0B00_5000, &[], &body),
            )
            .unwrap();
        }
        (g, vec![u])
    }

    #[test]
    fn detect_reads_the_install_files() {
        let ini = "[TmForever]\nKey=Ask\nDistro=X\n";
        let (g, u) = game("reg", ini, Some(1));
        assert!(Entitlement::detect(&g, &u).united());
        let (g, u) = game("unreg", ini, Some(0));
        assert_eq!(Entitlement::detect(&g, &u).basis, Basis::KeyNotRegistered);
        let (g, u) = game("noconf", ini, None);
        assert_eq!(Entitlement::detect(&g, &u).basis, Basis::KeyNotRegistered);
        let (g, u) = game("free", "[TmForever]\nDistro=X\n", Some(1));
        assert_eq!(Entitlement::detect(&g, &u).basis, Basis::FreeInstall);
        assert_eq!(
            Entitlement::detect(&g.join("none"), &u).basis,
            Basis::InstallUnknown
        );
    }
}
