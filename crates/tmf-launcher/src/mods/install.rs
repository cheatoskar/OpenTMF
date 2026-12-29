//! Install, update and uninstall of packages in `<data>/plugins` (docs/PLUGIN-API.md 11.3): download, SHA-256, unpack
//! into `.staging-<id>`, check `plugin.json`, swap folders. The ZIP rules (no `..`, no links, no device names, limits)
//! are those of the launcher's own updater (`update/install.rs`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tmf_net::budget::{Budget, Lane, Permit};
use tmf_update::Version;
use tmf_update::net::Client;
#[cfg(test)]
pub use tmf_update::packages::previous_name;
pub use tmf_update::packages::remove_path;
use tmf_update::packages::{swap_in, waiting_name};
use tmf_update::release::Source;
use tmf_update::sums;

use super::hub::{self, HubSource};
use super::index::{self, Offer};
use super::package::{self, Manifest};
use super::profile::Profile;
use crate::update::install::{Limits, extract_with};

const MAX_INDEX: u64 = 2 << 20;
pub const MAX_ICON: u64 = 256 << 10;
const MAX_ZIP: u64 = 256 << 20;
const MAX_MANIFEST: u64 = 1 << 20;
const LIMITS: Limits = Limits { entries: 2048, file: 256 << 20, total: 512 << 20 };

fn staging_name(label: &str) -> String {
    format!(".staging-{label}")
}

/// What an install must find in the package (from the index entry).
pub struct Expect {
    pub id: String,
    pub version: String,
    pub kind: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Installed {
    pub id: String,
    pub version: String,
    /// The version that was replaced, if the package was installed before.
    pub replaced: Option<String>,
    /// A game runs that may have the installed version loaded: this one is used from the next start.
    pub waits: bool,
}

/// An update that wants rights the installed version did not have; nothing was changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewRights {
    pub id: String,
    pub name: String,
    pub version: String,
    /// As [`Manifest::rights`], only the new ones.
    pub rights: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed(Installed),
    Ask(NewRights),
}

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

fn io_err(p: &Path, e: io::Error) -> String {
    format!("{}: {e}", p.display())
}

/// Unpacks `zip` into `.staging-<label>`, checks the package, and swaps it in. `expect`: the index entry the package
/// must match; `None` for a ZIP picked by hand. `profile`: where a new package is recorded as off. `accepted`: the new
/// rights the player agreed to for this update. `game_runs`: a new version of an installed package only waits.
#[allow(clippy::too_many_arguments)]
pub fn install_zip(
    plugins: &Path,
    zip: &Path,
    expect: Option<&Expect>,
    host: &Version,
    profile: &Path,
    written_by: &str,
    accepted: &[String],
    game_runs: bool,
) -> Result<Outcome, String> {
    fs::create_dir_all(plugins).map_err(|e| io_err(plugins, e))?;
    let staging = plugins.join(staging_name(expect.map_or("manual", |e| e.id.as_str())));
    remove_path(&staging).map_err(|e| io_err(&staging, e))?;
    let res = stage_and_swap(plugins, zip, &staging, expect, host, profile, written_by, accepted, game_runs);
    let _ = remove_path(&staging);
    res
}

#[allow(clippy::too_many_arguments)]
fn stage_and_swap(
    plugins: &Path,
    zip: &Path,
    staging: &Path,
    expect: Option<&Expect>,
    host: &Version,
    profile_path: &Path,
    written_by: &str,
    accepted: &[String],
    game_runs: bool,
) -> Result<Outcome, String> {
    // Package ZIPs have no wrapper folder (spec 11.1): plugin.json sits at the root.
    let files = extract_with(zip, staging, LIMITS, &|_| Ok(String::new()))?;
    if !files.iter().any(|f| f.as_os_str() == "plugin.json") {
        return Err("the ZIP has no plugin.json at its root".into());
    }
    let text = package::read_capped(&staging.join("plugin.json"), MAX_MANIFEST).map_err(|e| format!("plugin.json: {e}"))?;
    let text = String::from_utf8(text).map_err(|_| "plugin.json is not UTF-8".to_string())?;
    let m: Manifest = package::parse_manifest(None, &text)?;
    if let Some(e) = expect {
        if m.id != e.id {
            return Err(format!("the package is \"{}\", the index promised \"{}\"", m.id, e.id));
        }
        if m.version != e.version {
            return Err(format!("the package is version {}, the index promised {}", m.version, e.version));
        }
        if !e.kind.is_empty() && m.kind != e.kind {
            return Err(format!("the package is of kind {}, the index promised {}", m.kind, e.kind));
        }
    } else if Version::parse(&m.version).is_none_or(|v| v.to_string() != m.version) {
        return Err(format!("plugin.json: \"{}\" is not a version", m.version.chars().take(30).collect::<String>()));
    }
    if let Some(why) = m.failure(staging, host) {
        return Err(format!("the package cannot be used here: {why}"));
    }

    let dest = plugins.join(&m.id);
    let old = package::read_capped(&dest.join("plugin.json"), MAX_MANIFEST)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|t| package::parse_manifest(Some(&m.id), &t).ok());
    if let Some(old) = &old {
        let had = old.rights();
        let rights: Vec<String> = m.rights().into_iter().filter(|r| !had.contains(r)).collect();
        if rights.iter().any(|r| !accepted.contains(r)) {
            return Ok(Outcome::Ask(NewRights { id: m.id, name: m.name, version: m.version, rights }));
        }
    }
    // A package without a switch of its own follows `enabled_by_default`; an update must not turn it on or off.
    if let Some(old) = old.as_ref().filter(|o| o.enabled_by_default != m.enabled_by_default) {
        let mut p = Profile::load(profile_path)?;
        if p.enabled(&m.id).is_none() {
            p.set_enabled(&m.id, &m.version, old.enabled_by_default);
            p.save(profile_path, written_by).map_err(|e| io_err(profile_path, e))?;
        }
    }
    let replaced = old.map(|o| o.version);

    // A new package starts off; the player turns it on after seeing its permissions.
    if !exists(&dest) {
        let mut p = Profile::load(profile_path)?;
        p.reset_new(&m.id, &m.version);
        p.save(profile_path, written_by).map_err(|e| io_err(profile_path, e))?;
    }

    // What waited is older than this or was taken back.
    let waiting = plugins.join(waiting_name(&m.id));
    remove_path(&waiting).map_err(|e| io_err(&waiting, e))?;
    let waits = game_runs && exists(&dest);
    if waits {
        fs::rename(staging, &waiting).map_err(|e| io_err(&waiting, e))?;
    } else {
        swap_in(plugins, &m.id, staging).map_err(|e| format!("{}: {e}; is the game running?", dest.display()))?;
    }
    Ok(Outcome::Installed(Installed { id: m.id, version: m.version, replaced, waits }))
}

fn client() -> Client {
    Client { user_agent: crate::update::USER_AGENT, source: Source::github() }
}

fn read_local(url: &str, max: u64) -> Result<Vec<u8>, String> {
    let path = index::file_url_path(url).ok_or("not a valid file URL")?;
    package::read_capped(&path, max).map_err(|e| format!("{}: {e}", path.display()))
}

/// A slot of the shared request budget per host (tmf-net, docs/PLUGIN-API.md 6.9) for an `https://` request.
fn budget_slot(url: &str, lane: Lane) -> Result<Permit<'static>, String> {
    let host = index::host_of(url).ok_or("not a valid https URL")?;
    Budget::global()
        .acquire(&host, lane, Some(Instant::now() + Duration::from_secs(30)), &|| false)
        .map(|(p, _)| p)
        .ok_or_else(|| format!("{host}: too many requests at once, try again later"))
}

/// The bytes of an index at an `https://` or `file://` URL, at most `max`.
pub fn fetch_index(url: &str, max: u64) -> Result<Vec<u8>, String> {
    index::valid_source(url)?;
    if index::is_file_url(url) {
        return read_local(url, max);
    }
    let _slot = budget_slot(url, Lane::Api)?;
    client().fetch_small(url, max)
}

/// Loads the hub index (`hub`: source and the file of its rollback state) and the extra indexes; the newest entry per
/// id, plus one message per index that failed. Ids the hub lists (or listed last, when it cannot be read) come only
/// from the hub: an unsigned extra index cannot offer a hub package.
pub fn load_indexes(hub: Option<(&HubSource, Option<&Path>)>, urls: &[String], platform: &str) -> (Vec<Offer>, Vec<String>) {
    let mut offers = Vec::new();
    let mut errors = Vec::new();
    let mut reserved = Vec::new();
    if let Some((src, state)) = hub {
        match fetch_index(&src.url, hub::MAX_INDEX).and_then(|b| hub::accept(&b, src, state, platform, hub::now_secs())) {
            Ok((o, ids)) => {
                offers.extend(o);
                reserved = ids;
            }
            Err(e) => {
                errors.push(format!("{}: {e}", hub::HUB_NAME));
                reserved = state.map(|p| hub::HubState::load(p).ids).unwrap_or_default();
            }
        }
    }
    for url in urls {
        match fetch_index(url, MAX_INDEX).and_then(|b| index::read_index(&b, url, platform)) {
            Ok(o) => offers.extend(o.into_iter().filter(|o| !reserved.contains(&o.id))),
            Err(e) => errors.push(format!("{url}: {e}")),
        }
    }
    (index::merge(offers, platform), errors)
}

/// The bytes of a picture of the hub (the caller checked the link with `hub::icon_allowed` or `hub::banner_allowed`).
pub fn fetch_picture(url: &str, max: u64) -> Result<Vec<u8>, String> {
    if index::is_file_url(url) {
        return read_local(url, max);
    }
    let _slot = budget_slot(url, Lane::Media)?;
    client().fetch_small(url, max)
}

/// Downloads the ZIP of `offer` into the new file `dest` and checks its SHA-256 before anything is unpacked.
pub fn download_offer(offer: &Offer, dest: &Path, progress: &dyn Fn(u64, u64)) -> Result<(), String> {
    index::link_allowed(&offer.source, &offer.url)?;
    if index::is_file_url(&offer.url) {
        let from = index::file_url_path(&offer.url).ok_or("not a valid file URL")?;
        let len = fs::metadata(&from).map_err(|e| io_err(&from, e))?.len();
        if len > MAX_ZIP {
            return Err("the download is larger than allowed".into());
        }
        fs::copy(&from, dest).map_err(|e| io_err(&from, e))?;
        progress(len, len);
    } else {
        let _slot = budget_slot(&offer.url, Lane::Api)?;
        client().download(&offer.url, MAX_ZIP, 0, dest, progress)?;
    }
    let got = sums::hex(&sums::sha256_file(dest).map_err(|e| io_err(dest, e))?);
    if got != offer.sha256 {
        return Err(format!("checksum mismatch: the download has {got}, the index lists {}; nothing was installed", offer.sha256));
    }
    Ok(())
}

/// Download, verify and install one index entry. The download lives in a temporary folder next to `plugins`' parent
/// folder content and is removed afterwards.
#[allow(clippy::too_many_arguments)]
pub fn install_offer(
    plugins: &Path,
    offer: &Offer,
    host: &Version,
    profile: &Path,
    written_by: &str,
    accepted: &[String],
    game_runs: bool,
    progress: &dyn Fn(u64, u64),
) -> Result<Outcome, String> {
    if let Some(need) = offer.needs_host(host) {
        return Err(format!("needs OpenTMF {need} or newer"));
    }
    fs::create_dir_all(plugins).map_err(|e| io_err(plugins, e))?;
    let dl_dir = plugins.join(staging_name(&format!("dl-{}", offer.id)));
    remove_path(&dl_dir).map_err(|e| io_err(&dl_dir, e))?;
    fs::create_dir(&dl_dir).map_err(|e| io_err(&dl_dir, e))?;
    let res = (|| {
        let zip = dl_dir.join("package.zip");
        download_offer(offer, &zip, progress)?;
        let expect = Expect { id: offer.id.clone(), version: offer.version_text.clone(), kind: offer.kind.clone() };
        install_zip(plugins, &zip, Some(&expect), host, profile, written_by, accepted, game_runs)
    })();
    let _ = remove_path(&dl_dir);
    res
}

/// Removes `<plugins>/<id>` (only that folder; a link is removed as a link). With `with_data` also
/// `settings/<id>.json` and `data/<id>`. Profile entry and `.previous-<id>` stay.
pub fn uninstall(plugins: &Path, id: &str, with_data: bool) -> Result<(), String> {
    if !package::valid_id(id) {
        return Err(format!("\"{id}\" is not a package id"));
    }
    let dir = plugins.join(id);
    if !exists(&dir) {
        return Err(format!("{id} is not installed"));
    }
    let waiting = plugins.join(waiting_name(id));
    remove_path(&waiting).map_err(|e| io_err(&waiting, e))?;
    remove_path(&dir).map_err(|e| format!("{id} cannot be removed ({e}); is the game running?"))?;
    if with_data {
        let paths: [PathBuf; 2] = [plugins.join("settings").join(format!("{id}.json")), plugins.join("data").join(id)];
        for p in paths {
            remove_path(&p).map_err(|e| io_err(&p, e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    pub struct Temp(pub PathBuf);

    impl Temp {
        pub fn new(tag: &str) -> Temp {
            let base = std::env::var_os("CARGO_TARGET_TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
            let p = base.join(format!("tmf-launcher-mods-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Temp(p)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            w.start_file(*name, opt).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    pub fn manifest_json(id: &str, version: &str) -> String {
        format!(
            r#"{{"id":"{id}","name":"Test {id}","version":"{version}","kind":"script","abi":1,"games":["opentmf"],
            "permissions":["ui"]}}"#
        )
    }

    // The tests below install packages without new rights; `updates_with_new_rights_ask_first` covers those.
    fn installed(o: Result<Outcome, String>) -> Result<Installed, String> {
        o.map(|o| match o {
            Outcome::Installed(i) => i,
            Outcome::Ask(a) => panic!("asked for {a:?}"),
        })
    }

    fn install_zip(plugins: &Path, zip: &Path, expect: Option<&Expect>, host: &Version, profile: &Path, by: &str) -> Result<Installed, String> {
        installed(super::install_zip(plugins, zip, expect, host, profile, by, &[], false))
    }

    fn install_offer(plugins: &Path, o: &Offer, host: &Version, profile: &Path, by: &str, progress: &dyn Fn(u64, u64)) -> Result<Installed, String> {
        installed(super::install_offer(plugins, o, host, profile, by, &[], false, progress))
    }

    #[test]
    fn while_the_game_runs_only_new_packages_go_in() {
        let t = Temp::new("live");
        let plugins = t.0.join("plugins");
        let profile = plugins.join("profile.json");
        let go = |version: &str, more: &str, accepted: &[String], game_runs| {
            let z = t.0.join(format!("{version}.zip"));
            make_zip(&z, &[("plugin.json", manifest_json("clock", version).replace("[\"ui\"]", more).as_bytes()), ("v.txt", version.as_bytes())]);
            super::install_zip(&plugins, &z, None, &host(), &profile, "t", accepted, game_runs).unwrap()
        };
        let here = || fs::read_to_string(plugins.join("clock/v.txt")).unwrap();
        let waits = || tmf_update::packages::waiting(&plugins).remove("clock");
        assert_eq!(go("0.4.0", "[\"ui\"]", &[], true), Outcome::Installed(Installed { id: "clock".into(), version: "0.4.0".into(), replaced: None, waits: false }));
        assert_eq!((here(), Profile::load(&profile).unwrap().enabled("clock")), ("0.4.0".into(), Some(false)));
        assert!(matches!(go("0.5.0", "[\"ui\"]", &[], true), Outcome::Installed(Installed { waits: true, .. })));
        assert_eq!((here(), waits()), ("0.4.0".into(), Some("0.5.0".into())));
        // New rights are asked for all the same, and nothing waits without the yes.
        assert!(matches!(go("0.6.0", "[\"ui\",\"game-control\"]", &[], true), Outcome::Ask(_)));
        assert_eq!(waits(), Some("0.5.0".into()));
        assert!(matches!(go("0.6.0", "[\"ui\",\"game-control\"]", &["game-control".to_string()], true), Outcome::Installed(_)));
        assert_eq!((here(), waits()), ("0.4.0".into(), Some("0.6.0".into())));
        assert!(tmf_update::packages::install_waiting(&plugins)[0].1.is_ok());
        assert_eq!((here(), waits()), ("0.6.0".into(), None));
        go("0.7.0", "[\"ui\"]", &[], true);
        uninstall(&plugins, "clock", false).unwrap();
        assert_eq!(waits(), None, "nothing comes back");
    }

    #[test]
    fn updates_with_new_rights_ask_first() {
        let t = Temp::new("rights");
        let plugins = t.0.join("plugins");
        let profile = plugins.join("profile.json");
        let z1 = t.0.join("1.zip");
        make_zip(&z1, &[("plugin.json", manifest_json("clock", "0.4.0").as_bytes()), ("v.txt", b"one")]);
        install_zip(&plugins, &z1, None, &host(), &profile, "t").unwrap();
        let more = |v: &str| manifest_json("clock", v).replace("[\"ui\"]", "[\"ui\",\"game-control\",\"network\"],\"network\":{\"hosts\":[\"tmnf.exchange\"]}");
        let z2 = t.0.join("2.zip");
        make_zip(&z2, &[("plugin.json", more("0.5.0").as_bytes()), ("v.txt", b"two")]);
        let go = |z: &Path, accepted: &[String]| super::install_zip(&plugins, z, None, &host(), &profile, "t", accepted, false).unwrap();
        let Outcome::Ask(a) = go(&z2, &[]) else { panic!("installed without asking") };
        assert_eq!(a.rights, ["game-control", "network", "host:tmnf.exchange"]);
        assert_eq!((a.id.as_str(), a.version.as_str()), ("clock", "0.5.0"));
        assert_eq!(fs::read(plugins.join("clock/v.txt")).unwrap(), b"one", "nothing changed");
        assert!(!plugins.join(".staging-manual").exists());
        assert!(matches!(go(&z2, &a.rights[..1]), Outcome::Ask(_)), "every new right needs the yes");
        assert!(matches!(go(&z2, &a.rights), Outcome::Installed(_)));
        assert_eq!(fs::read(plugins.join("clock/v.txt")).unwrap(), b"two");
        // Same or fewer rights later: no question.
        let z3 = t.0.join("3.zip");
        make_zip(&z3, &[("plugin.json", more("0.6.0").as_bytes()), ("v.txt", b"three")]);
        assert!(matches!(go(&z3, &[]), Outcome::Installed(_)));
        let z4 = t.0.join("4.zip");
        make_zip(&z4, &[("plugin.json", manifest_json("clock", "0.7.0").as_bytes()), ("v.txt", b"four")]);
        assert!(matches!(go(&z4, &[]), Outcome::Installed(_)));
    }

    fn host() -> Version {
        Version::parse("0.3.1").unwrap()
    }

    fn offer_for(t: &Path, zip: &Path, id: &str, version: &str, hash: Option<String>) -> Offer {
        let index_url = index::path_to_file_url(&t.join("index.json"));
        Offer {
            id: id.into(),
            name: id.into(),
            author: String::new(),
            kind: "script".into(),
            description: String::new(),
            version_text: version.into(),
            version: Version::parse(version).unwrap(),
            platform: "any".into(),
            url: index::path_to_file_url(zip),
            sha256: hash.unwrap_or_else(|| sums::hex(&sums::sha256_file(zip).unwrap())),
            changelog: String::new(),
            min_host: None,
            icon_link: String::new(),
            banner_link: String::new(),
            published: None,
            source: index_url,
        }
    }

    #[test]
    fn install_from_a_file_index_with_good_and_bad_hash() {
        let t = Temp::new("hash");
        let plugins = t.0.join("plugins");
        let profile = plugins.join("profile.json");
        let zip = t.0.join("clock.zip");
        make_zip(&zip, &[("plugin.json", manifest_json("clock", "0.4.0").as_bytes()), ("main.as", b"// script")]);

        let bad = offer_for(&t.0, &zip, "clock", "0.4.0", Some("00".repeat(32)));
        let e = install_offer(&plugins, &bad, &host(), &profile, "test", &|_, _| {}).unwrap_err();
        assert!(e.contains("checksum mismatch"), "{e}");
        assert!(!plugins.join("clock").exists(), "nothing unpacked on a bad hash");
        assert!(!plugins.join(".staging-clock").exists() && !plugins.join(".staging-dl-clock").exists());

        let good = offer_for(&t.0, &zip, "clock", "0.4.0", None);
        let done = install_offer(&plugins, &good, &host(), &profile, "OpenTMF Launcher test", &|_, _| {}).unwrap();
        assert_eq!(done, Installed { id: "clock".into(), version: "0.4.0".into(), replaced: None, waits: false });
        assert_eq!(fs::read(plugins.join("clock/main.as")).unwrap(), b"// script");
        let p = Profile::load(&profile).unwrap();
        assert_eq!(p.enabled("clock"), Some(false), "a new package starts off");
        assert!(!plugins.join(".staging-clock").exists() && !plugins.join(".staging-dl-clock").exists());
    }

    #[test]
    fn package_must_match_the_index_entry() {
        let t = Temp::new("match");
        let plugins = t.0.join("plugins");
        let profile = plugins.join("profile.json");
        let zip = t.0.join("a.zip");
        make_zip(&zip, &[("plugin.json", manifest_json("other", "0.4.0").as_bytes())]);
        let o = offer_for(&t.0, &zip, "clock", "0.4.0", None);
        assert!(install_offer(&plugins, &o, &host(), &profile, "t", &|_, _| {}).unwrap_err().contains("promised \"clock\""));
        make_zip(&zip, &[("plugin.json", manifest_json("clock", "0.5.0").as_bytes())]);
        let o = offer_for(&t.0, &zip, "clock", "0.4.0", None);
        assert!(install_offer(&plugins, &o, &host(), &profile, "t", &|_, _| {}).unwrap_err().contains("version 0.5.0"));
        let mut o = offer_for(&t.0, &zip, "clock", "0.5.0", None);
        o.min_host = Version::parse("9.0.0");
        assert!(install_offer(&plugins, &o, &host(), &profile, "t", &|_, _| {}).unwrap_err().contains("needs OpenTMF 9.0.0"));
        assert!(!plugins.join("clock").exists());
    }

    #[test]
    fn update_keeps_the_previous_version_in_a_dot_folder() {
        let t = Temp::new("upd");
        let plugins = t.0.join("plugins");
        let profile = plugins.join("profile.json");
        let z1 = t.0.join("1.zip");
        make_zip(&z1, &[("plugin.json", manifest_json("clock", "0.4.0").as_bytes()), ("v.txt", b"one")]);
        install_offer(&plugins, &offer_for(&t.0, &z1, "clock", "0.4.0", None), &host(), &profile, "t", &|_, _| {}).unwrap();
        let mut p = Profile::load(&profile).unwrap();
        p.set_enabled("clock", "0.4.0", true);
        p.save(&profile, "t").unwrap();

        let z2 = t.0.join("2.zip");
        make_zip(&z2, &[("plugin.json", manifest_json("clock", "0.5.0").as_bytes()), ("v.txt", b"two")]);
        let done = install_offer(&plugins, &offer_for(&t.0, &z2, "clock", "0.5.0", None), &host(), &profile, "t", &|_, _| {}).unwrap();
        assert_eq!(done.replaced.as_deref(), Some("0.4.0"));
        assert_eq!(fs::read(plugins.join("clock/v.txt")).unwrap(), b"two");
        assert_eq!(fs::read(plugins.join(previous_name("clock")).join("v.txt")).unwrap(), b"one");
        assert_eq!(Profile::load(&profile).unwrap().enabled("clock"), Some(true), "an update keeps the player's choice");
        // The host's scan skips the dot folder, so the previous version is not listed as a broken package.
        let listed: Vec<String> = package::scan(&plugins).into_iter().map(|p| p.folder).collect();
        assert_eq!(listed, ["clock"]);

        // A second update replaces the older .previous folder.
        let z3 = t.0.join("3.zip");
        make_zip(&z3, &[("plugin.json", manifest_json("clock", "0.6.0").as_bytes()), ("v.txt", b"three")]);
        install_offer(&plugins, &offer_for(&t.0, &z3, "clock", "0.6.0", None), &host(), &profile, "t", &|_, _| {}).unwrap();
        assert_eq!(fs::read(plugins.join(previous_name("clock")).join("v.txt")).unwrap(), b"two");
    }

    #[test]
    fn zip_with_parent_paths_or_links_is_rejected() {
        let t = Temp::new("slip");
        let plugins = t.0.join("plugins");
        let profile = plugins.join("profile.json");
        let m = manifest_json("clock", "0.4.0");
        for (i, entries) in [
            vec![("plugin.json", m.as_bytes()), ("../escaped.txt", &b"evil"[..])],
            vec![("plugin.json", m.as_bytes()), ("a/../../escaped.txt", b"evil")],
            vec![("plugin.json", m.as_bytes()), ("/abs.txt", b"evil")],
            vec![("plugin.json", m.as_bytes()), ("sub\\..\\escaped.txt", b"evil")],
            vec![("plugin.json", m.as_bytes()), ("NUL.txt", b"evil")],
            vec![("clock/plugin.json", m.as_bytes())],
            vec![("readme.txt", &b"no manifest"[..])],
        ]
        .into_iter()
        .enumerate()
        {
            let z = t.0.join(format!("{i}.zip"));
            make_zip(&z, &entries);
            let r = install_zip(&plugins, &z, None, &host(), &profile, "t");
            assert!(r.is_err(), "case {i}");
            assert!(!t.0.join("escaped.txt").exists() && !plugins.join("escaped.txt").exists(), "case {i}");
            assert!(!plugins.join("clock").exists(), "case {i}");
            assert!(!plugins.join(".staging-manual").exists(), "case {i}");
        }
        let z = t.0.join("link.zip");
        let mut w = zip::ZipWriter::new(fs::File::create(&z).unwrap());
        let opt = zip::write::SimpleFileOptions::default();
        w.start_file("plugin.json", opt).unwrap();
        w.write_all(m.as_bytes()).unwrap();
        w.add_symlink("evil", "../../Windows", opt).unwrap();
        w.finish().unwrap();
        assert!(install_zip(&plugins, &z, None, &host(), &profile, "t").unwrap_err().contains("link"));
    }

    #[test]
    fn manual_zip_is_checked_like_an_index_package() {
        let t = Temp::new("manual");
        let plugins = t.0.join("plugins");
        let profile = plugins.join("profile.json");
        let z = t.0.join("m.zip");
        for (json, why) in [
            (manifest_json("clock", "0.4.0").replace("opentmf", "forever"), "not for OpenTMF"),
            (manifest_json("clock", "0.4.0").replace("\"abi\":1", "\"abi\":2"), "plugin API 2"),
            (manifest_json("clock", "0.4.0").replace("0.4.0", "nonsense"), "not a version"),
            (manifest_json("settings", "0.4.0"), "invalid id"),
            (manifest_json("clock", "0.4.0").replace("script", "native"), "no library"),
            ("not json".to_string(), "plugin.json"),
        ] {
            make_zip(&z, &[("plugin.json", json.as_bytes())]);
            let e = install_zip(&plugins, &z, None, &host(), &profile, "t").unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
        }
        make_zip(&z, &[("plugin.json", manifest_json("clock", "0.4.0").as_bytes())]);
        let done = install_zip(&plugins, &z, None, &host(), &profile, "t").unwrap();
        assert_eq!(done.id, "clock");
        assert!(plugins.join("clock/plugin.json").is_file());
    }

    #[test]
    fn uninstall_removes_only_the_package_unless_data_is_asked_for() {
        let t = Temp::new("rm");
        let plugins = t.0.join("plugins");
        for (d, f) in [("clock", "plugin.json"), ("keep", "plugin.json"), ("settings", "clock.json"), ("data/clock", "x.bin"), ("data/keep", "y.bin")] {
            fs::create_dir_all(plugins.join(d)).unwrap();
            fs::write(plugins.join(d).join(f), "x").unwrap();
        }
        fs::write(plugins.join("profile.json"), "{}").unwrap();
        uninstall(&plugins, "clock", false).unwrap();
        assert!(!plugins.join("clock").exists());
        assert!(plugins.join("settings/clock.json").exists() && plugins.join("data/clock/x.bin").exists(), "player data stays");
        assert!(plugins.join("keep/plugin.json").exists() && plugins.join("data/keep/y.bin").exists());
        assert!(uninstall(&plugins, "clock", false).is_err());

        fs::create_dir_all(plugins.join("clock")).unwrap();
        fs::write(plugins.join("clock/plugin.json"), "x").unwrap();
        uninstall(&plugins, "clock", true).unwrap();
        assert!(!plugins.join("settings/clock.json").exists() && !plugins.join("data/clock").exists());
        assert!(plugins.join("data/keep/y.bin").exists() && plugins.join("keep").exists() && plugins.join("profile.json").exists());

        for bad in ["..", "../x", "settings", "data", "", "A", "a/b"] {
            assert!(uninstall(&plugins, bad, true).is_err(), "{bad:?}");
        }
        assert!(plugins.join("settings").exists() && plugins.join("data").exists());
    }

    #[cfg(windows)]
    #[test]
    fn uninstall_does_not_follow_a_junction() {
        let t = Temp::new("junction");
        let plugins = t.0.join("plugins");
        let target = t.0.join("outside");
        fs::create_dir_all(&plugins).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("precious.txt"), "x").unwrap();
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(plugins.join("linked"))
            .arg(&target)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            return;
        }
        uninstall(&plugins, "linked", true).unwrap();
        assert!(!plugins.join("linked").exists());
        assert!(target.join("precious.txt").exists(), "the link target is untouched");
    }
}
