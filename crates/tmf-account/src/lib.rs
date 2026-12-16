//! Read-only view of the original game's accounts for the client: which profiles exist, whether each one is linked
//! to an online account, and whether the original would run as United here. Nothing is written and no secret
//! (player key, password, key blobs, login hashes) is read beyond the two header strings of a profile; the login
//! is a [`profiles::Secret`] that does not print itself.
//!
//! The United status is a property of the install (see [`entitlement`]), not of a profile: offline the original
//! asks only the install. Whether an online account is a United account is decided by the master server and
//! cannot be known here.

pub mod advanced;
pub mod config;
pub mod entitlement;
pub mod gbx;
pub mod install;
pub mod profiles;
pub mod scores;

use std::path::{Path, PathBuf};

pub use entitlement::{Basis, Edition, Entitlement, Notice, msgid};
pub use install::{Install, InstallKind};
pub use profiles::{OriginalProfile, Secret};

/// A local (own) profile, for linking: id and name as in `profiles/index.txt`.
#[derive(Clone, Copy, Debug)]
pub struct LocalProfile<'a> {
    pub id: &'a str,
    pub name: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountEntry {
    pub profile: OriginalProfile,
    /// Name shown for the profile.
    pub display_name: String,
    /// The original would run as United for this profile (the install's status, see the crate docs).
    pub united: bool,
    /// Id of the local profile with the same name (case-insensitive), if there is one.
    pub local_id: Option<String>,
}

impl AccountEntry {
    pub fn login_present(&self) -> bool {
        self.profile.has_login()
    }

    pub fn online_linked(&self) -> bool {
        self.profile.online_linked()
    }
}

pub fn link(
    entitlement: &Entitlement,
    originals: Vec<OriginalProfile>,
    local: &[LocalProfile],
) -> Vec<AccountEntry> {
    originals
        .into_iter()
        .map(|profile| {
            let local_id = local
                .iter()
                .find(|l| l.name.eq_ignore_ascii_case(&profile.name))
                .map(|l| l.id.to_string());
            AccountEntry {
                display_name: profile.name.clone(),
                profile,
                united: entitlement.united(),
                local_id,
            }
        })
        .collect()
}

/// Entitlement and the account list of the original install (`game_dir` holds `Nadeo.ini`, `user_dirs` the
/// `Profiles` and `Config` folders).
pub fn load(
    game_dir: &Path,
    user_dirs: &[PathBuf],
    local: &[LocalProfile],
) -> (Entitlement, Vec<AccountEntry>) {
    let ent = Entitlement::detect(game_dir, user_dirs);
    let list = link(&ent, profiles::list(user_dirs), local);
    (ent, list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gbx::testing::profile_file;

    #[test]
    fn list_links_local_profiles_by_name() {
        let d = std::env::temp_dir().join(format!("tmf-account-load-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (g, u) = (d.join("game"), d.join("user"));
        std::fs::create_dir_all(u.join("Profiles")).unwrap();
        std::fs::create_dir_all(&g).unwrap();
        std::fs::write(g.join("Nadeo.ini"), "[TmForever]\nDistro=Q\n").unwrap();
        std::fs::write(
            u.join("Profiles").join("Mia.Profile.Gbx"),
            profile_file("mia-login", "0123456789abcdef"),
        )
        .unwrap();
        std::fs::write(
            u.join("Profiles").join("Ole.Profile.Gbx"),
            profile_file("", ""),
        )
        .unwrap();
        let local = [
            LocalProfile {
                id: "mia-2",
                name: "MIA",
            },
            LocalProfile {
                id: "x",
                name: "Other",
            },
        ];
        let (ent, list) = load(&g, &[u], &local);
        assert_eq!(ent.edition, Edition::Nations);
        let row: Vec<_> = list
            .iter()
            .map(|e| {
                (
                    e.display_name.as_str(),
                    e.login_present(),
                    e.online_linked(),
                    e.united,
                    e.local_id.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            row,
            [
                ("Mia", true, true, false, Some("mia-2")),
                ("Ole", false, false, false, None)
            ]
        );
        assert!(
            !format!("{list:?}").contains("mia-login"),
            "the login must not show up in Debug output"
        );
    }
}
