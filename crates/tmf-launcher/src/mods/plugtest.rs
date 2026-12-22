//! Field test of release packages through the Mods page code (`ModsState`): file:// index with real hashes, install,
//! on/off state, update offer and the automatic update. Needs local ZIPs outside the repo, so it is ignored:
//! `TMF_PKG_DIR=<dir with *.zip> TMF_PLUGTEST_DIR=<empty scratch dir> [TMF_PLUGTEST_KEEP=<data dir to receive the
//! phase-1 install>] cargo test -p tmf-launcher plugtest -- --ignored --nocapture`

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tmf_update::sums;

use super::index::{self, Offer};
use super::package::platform_key;
use super::{AutoState, IndexState, ModsState, Status, host_version};

fn read_zip_manifest(zip: &Path) -> Value {
    let mut z = zip::ZipArchive::new(fs::File::open(zip).unwrap()).unwrap();
    let mut s = String::new();
    z.by_name("plugin.json").unwrap().read_to_string(&mut s).unwrap();
    serde_json::from_str(s.trim_start_matches('\u{feff}')).unwrap()
}

/// Copy of `zip` with `plugin.json` `version` replaced.
fn rezip_with_version(zip: &Path, out: &Path, old: &str, new: &str) {
    let mut r = zip::ZipArchive::new(fs::File::open(zip).unwrap()).unwrap();
    let mut w = zip::ZipWriter::new(fs::File::create(out).unwrap());
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for i in 0..r.len() {
        let mut f = r.by_index(i).unwrap();
        let mut data = Vec::new();
        f.read_to_end(&mut data).unwrap();
        if f.name() == "plugin.json" {
            let t = String::from_utf8(data).unwrap();
            assert!(t.contains(&format!("\"version\": \"{old}\"")) || t.contains(&format!("\"version\":\"{old}\"")));
            data = t.replacen(&format!("\"{old}\""), &format!("\"{new}\""), 1).into_bytes();
        }
        w.start_file(f.name(), opt).unwrap();
        w.write_all(&data).unwrap();
    }
    w.finish().unwrap();
}

fn url(p: &Path) -> String {
    index::path_to_file_url(p)
}

fn bump(v: &str) -> String {
    let mut p: Vec<u64> = v.split('.').map(|x| x.parse().unwrap()).collect();
    p[2] += 1;
    p.iter().map(u64::to_string).collect::<Vec<_>>().join(".")
}

fn write_index(path: &Path, entries: &[(Value, PathBuf, String)]) {
    let mut products = serde_json::Map::new();
    for (m, zip, version) in entries {
        let id = m["id"].as_str().unwrap();
        let key = format!("{version}+{}", platform_key());
        let hash = sums::hex(&sums::sha256_file(zip).unwrap());
        let prod = products.entry(id.to_string()).or_insert_with(|| {
            json!({ "name": m["name"], "author": m["author"], "type": "modification", "kind": m["kind"],
                    "description": m["description"], "versions": {} })
        });
        prod["versions"][key] = json!({
            "platform": platform_key(), "abi": 1, "executable": "plugin.json", "dependencies": [],
            "download_link": url(zip), "hash_sha256": hash, "changelog": "field test",
        });
    }
    let doc = json!({ "api": 1, "game": "OpenTMF", "products": products });
    fs::write(path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dst);
        } else {
            fs::copy(e.path(), dst).unwrap();
        }
    }
}

fn wait(s: &mut ModsState, what: &str, done: impl Fn(&ModsState) -> bool) {
    let t = Instant::now();
    while !done(s) {
        s.poll();
        assert!(t.elapsed() < Duration::from_secs(60), "timeout: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
    s.poll();
}

#[test]
#[ignore = "needs release ZIPs outside the repo (TMF_PKG_DIR, TMF_PLUGTEST_DIR)"]
fn release_packages_install_update_and_keep_state() {
    let pkgs = PathBuf::from(std::env::var_os("TMF_PKG_DIR").expect("TMF_PKG_DIR"));
    let work = PathBuf::from(std::env::var_os("TMF_PLUGTEST_DIR").expect("TMF_PLUGTEST_DIR"));
    let _ = fs::remove_dir_all(&work);
    let data = work.join("data");
    fs::create_dir_all(&data).unwrap();
    println!("host {} platform {}", host_version(), platform_key());

    let mut zips: Vec<PathBuf> = fs::read_dir(&pkgs)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "zip"))
        .collect();
    zips.sort();
    assert!(!zips.is_empty());
    let metas: Vec<(Value, PathBuf, String)> = zips
        .iter()
        .map(|z| {
            let m = read_zip_manifest(z);
            let v = m["version"].as_str().unwrap().to_string();
            (m, z.clone(), v)
        })
        .collect();

    let idx1 = work.join("index1.json");
    write_index(&idx1, &metas);
    let mut s = ModsState::with_data(Some(data.clone()), false);
    s.new_source = url(&idx1);
    s.add_source();
    assert!(s.source_err.is_none(), "{:?}", s.source_err);
    s.refresh_index();
    wait(&mut s, "index", |s| s.index_state == IndexState::Loaded);
    assert!(s.index_errors.is_empty(), "{:?}", s.index_errors);
    assert_eq!(s.offers.len(), metas.len());

    for o in s.offers.clone() {
        s.install_offer(&o);
        wait(&mut s, &o.id, |s| s.job.is_none());
        let msg = s.message.clone().unwrap();
        println!("install {}: {:?}", o.id, msg);
        assert!(msg.0, "{}: {}", o.id, msg.1);
        let pkg = s.installed(&o.id).unwrap_or_else(|| panic!("{} not installed", o.id));
        assert_eq!(s.status(pkg), Status::Off, "new package starts off");
        s.set_enabled(&o.id, true);
        let pkg = s.installed(&o.id).unwrap();
        assert_eq!(s.status(pkg), Status::On, "{} after switching on", o.id);
    }
    println!("profile.json:\n{}", fs::read_to_string(data.join("plugins/profile.json")).unwrap());
    assert!(s.available().is_empty());
    if let Some(keep) = std::env::var_os("TMF_PLUGTEST_KEEP") {
        copy_tree(&data.join("plugins"), &PathBuf::from(keep).join("plugins"));
    }
    for p in &s.packages {
        assert!(p.failure(&host_version()).is_none(), "{}: {:?}", p.folder, p.failure(&host_version()));
        assert!(s.update_for(p).is_none());
    }

    // Index with a newer copy of every package (version +0.0.1, real ZIP, real hash).
    let mut newer = Vec::new();
    for (m, zip, v) in &metas {
        let nv = bump(v);
        let out = work.join(format!("{}-{nv}.zip", m["id"].as_str().unwrap()));
        rezip_with_version(zip, &out, v, &nv);
        newer.push((m.clone(), out, nv));
    }
    let idx2 = work.join("index2.json");
    let mut both = metas.clone();
    both.extend(newer.clone());
    write_index(&idx2, &both);
    s.remove_source(0);
    s.new_source = url(&idx2);
    s.add_source();
    s.refresh_index();
    wait(&mut s, "index2", |s| s.index_state == IndexState::Loaded);
    for (m, _, nv) in &newer {
        let id = m["id"].as_str().unwrap();
        let o = s.update_for(s.installed(id).unwrap()).unwrap_or_else(|| panic!("no update offer for {id}"));
        assert_eq!(&o.version_text, nv);
    }
    println!("update offers: ok for {} packages", newer.len());

    // Switch one package off: the automatic update must skip it and keep it off.
    s.set_enabled("wr-hunter", false);

    // Automatic update path (as the launcher start does it).
    let mut s = ModsState::with_data(Some(data.clone()), false);
    s.auto_update(true, Some("self"));
    assert_eq!(s.auto, AutoState::Index);
    wait(&mut s, "auto", |s| s.auto == AutoState::Done);
    println!("auto message: {:?}", s.message);
    for (m, _, nv) in &newer {
        let id = m["id"].as_str().unwrap();
        let pkg = s.installed(id).unwrap();
        let have = &pkg.manifest.as_ref().unwrap().version;
        if id == "wr-hunter" {
            assert_eq!(have, m["version"].as_str().unwrap(), "off package must not be auto-updated");
            assert_eq!(s.status(pkg), Status::Off);
        } else {
            assert_eq!(have, nv, "{id} auto-updated");
            assert_eq!(s.status(pkg), Status::On, "{id} stays on after the update");
            assert!(data.join("plugins").join(format!(".previous-{id}")).is_dir());
        }
    }

    // Manual update of the off package keeps it off.
    let o = s.update_for(s.installed("wr-hunter").unwrap()).unwrap().clone();
    let _: &Offer = &o;
    s.install_offer(&o);
    wait(&mut s, "manual update", |s| s.job.is_none());
    assert!(s.message.clone().unwrap().0, "{:?}", s.message);
    assert_eq!(s.status(s.installed("wr-hunter").unwrap()), Status::Off, "state kept over a manual update");
}

/// `opentmf` block in the hub's shape (`HubOpentmfIndex`, tm-horizon-dev packages/shared/src/hub.ts) around ZIPs:
/// `(manifest, zip, version, platform)`; links are `file://` (test only).
fn hub_block(entries: &[(Value, PathBuf, String, String)]) -> Value {
    let mut products = serde_json::Map::new();
    for (m, zip, version, platform) in entries {
        let id = m["id"].as_str().unwrap();
        let prod = products.entry(id.to_string()).or_insert_with(|| {
            json!({ "name": m["name"], "author": m["author"], "type": "modification", "kind": m["kind"],
                    "description": m["description"], "icon_link": format!("https://hub.tm-horizon.com/files/images/{id}.png"),
                    "homepage": "https://github.com/example/plugin", "source": "example/plugin",
                    "versions": {} })
        });
        let mut entry = json!({
            "platform": platform, "abi": 1, "executable": "plugin.json", "dependencies": [],
            "download_link": url(zip), "hash_sha256": sums::hex(&sums::sha256_file(zip).unwrap()),
            "size": fs::metadata(zip).unwrap().len(), "changelog": "hub field test", "tag": format!("v{version}"),
            "published": "2026-12-21T12:00:00.000Z",
        });
        if let Some(min) = m.get("min_host").and_then(Value::as_str) {
            entry["min_host"] = min.into();
        }
        prod["versions"][format!("{version}+{platform}")] = entry;
    }
    json!({ "api": 1, "game": "OpenTMF", "products": products })
}

fn write_hub(path: &Path, seq: u64, block: Value) {
    let key = super::hub::tests::test_key(42);
    let doc = super::hub::tests::envelope(&key, &super::hub::tests::payload(seq, super::hub::now_secs() + 7 * 86400, Some(block)));
    fs::write(path, doc).unwrap();
}

/// The release packages through the hub path: a signed envelope (test key) around an `opentmf` block that lists the
/// ZIPs of `<root>/<platform>/` and `<root>/any/`, install of all, then a newer envelope and the automatic update.
/// `TMF_HUB_PKG_ROOT=G:\Coding\_build\opentmf-release-0.4.0 TMF_PLUGTEST_DIR=<empty scratch dir> cargo test -p
/// tmf-launcher hub_release_packages -- --ignored --nocapture`
#[test]
#[ignore = "needs release ZIPs outside the repo (TMF_HUB_PKG_ROOT, TMF_PLUGTEST_DIR)"]
fn hub_release_packages_install_and_auto_update() {
    let root = PathBuf::from(std::env::var_os("TMF_HUB_PKG_ROOT").expect("TMF_HUB_PKG_ROOT"));
    let work = PathBuf::from(std::env::var_os("TMF_PLUGTEST_DIR").expect("TMF_PLUGTEST_DIR"));
    let _ = fs::remove_dir_all(&work);
    let data = work.join("data");
    fs::create_dir_all(&data).unwrap();
    println!("host {} platform {}", host_version(), platform_key());

    let mut metas: Vec<(Value, PathBuf, String, String)> = Vec::new();
    for platform in [platform_key(), "any"] {
        let Ok(dir) = fs::read_dir(root.join(platform)) else { continue };
        let mut zips: Vec<PathBuf> = dir.map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "zip")).collect();
        zips.sort();
        for z in zips {
            let m = read_zip_manifest(&z);
            let v = m["version"].as_str().unwrap().to_string();
            metas.push((m, z, v, platform.to_string()));
        }
    }
    assert!(!metas.is_empty());
    for (m, z, v, p) in &metas {
        println!("package {} {v} ({p}): {}", m["id"], z.display());
    }

    let hub_path = work.join("hub-index.json");
    let src = super::hub::HubSource { url: url(&hub_path), keys: vec![super::hub::tests::public_b64(&super::hub::tests::test_key(42))] };
    write_hub(&hub_path, 100, hub_block(&metas));
    let mut s = ModsState::with_hub(Some(data.clone()), src.clone());
    assert!(s.hub_on && s.sources.is_empty(), "only the hub");
    s.page_shown();
    wait(&mut s, "hub index", |s| s.index_state == IndexState::Loaded);
    assert!(s.index_errors.is_empty(), "{:?}", s.index_errors);
    assert_eq!(s.offers.len(), metas.len());
    let mut skipped = Vec::new();
    for o in s.offers.clone() {
        assert_eq!(o.source, src.url, "{} from the hub", o.id);
        assert!(super::hub::icon_allowed(&o, &src.url));
        if let Some(need) = o.needs_host(&host_version()) {
            println!("skip {} {}: needs OpenTMF {need}", o.id, o.version_text);
            s.install_offer(&o);
            wait(&mut s, &o.id, |s| s.job.is_none());
            assert!(s.message.as_ref().is_some_and(|(ok, m)| !ok && m.contains("needs OpenTMF")), "{:?}", s.message);
            assert!(s.installed(&o.id).is_none());
            skipped.push(o.id.clone());
            continue;
        }
        s.install_offer(&o);
        wait(&mut s, &o.id, |s| s.job.is_none());
        let msg = s.message.clone().unwrap();
        println!("install {} {} ({}): {:?}", o.id, o.version_text, o.platform, msg);
        assert!(msg.0, "{}: {}", o.id, msg.1);
        assert_eq!(s.status(s.installed(&o.id).unwrap()), Status::Off, "new package starts off");
        s.set_enabled(&o.id, true);
        assert_eq!(s.status(s.installed(&o.id).unwrap()), Status::On);
    }
    for p in &s.packages {
        assert!(p.failure(&host_version()).is_none(), "{}: {:?}", p.folder, p.failure(&host_version()));
    }

    // Newer hub index: every package +0.0.1 (real ZIP, real hash), one package switched off.
    let metas: Vec<_> = metas.into_iter().filter(|(m, ..)| !skipped.iter().any(|id| m["id"] == id.as_str())).collect();
    let mut newer = Vec::new();
    for (m, zip, v, p) in &metas {
        let nv = bump(v);
        let out = work.join(format!("{}-{nv}-{p}.zip", m["id"].as_str().unwrap()));
        rezip_with_version(zip, &out, v, &nv);
        newer.push((m.clone(), out, nv, p.clone()));
    }
    let mut both = metas.clone();
    both.extend(newer.clone());
    write_hub(&hub_path, 101, hub_block(&both));
    let off = newer[0].0["id"].as_str().unwrap().to_string();
    s.set_enabled(&off, false);

    let mut s = ModsState::with_hub(Some(data.clone()), src.clone());
    s.auto_update(true, Some("self"));
    assert_eq!(s.auto, AutoState::Index);
    wait(&mut s, "auto", |s| s.auto == AutoState::Done);
    println!("auto message: {:?}", s.message);
    for (m, _, nv, _) in &newer {
        let id = m["id"].as_str().unwrap();
        let pkg = s.installed(id).unwrap();
        let have = &pkg.manifest.as_ref().unwrap().version;
        if id == off {
            assert_eq!(have, m["version"].as_str().unwrap(), "off package must not be auto-updated");
            assert_eq!(s.status(pkg), Status::Off);
        } else {
            assert_eq!(have, nv, "{id} auto-updated from the hub");
            assert_eq!(s.status(pkg), Status::On);
        }
    }
    let state = super::hub::HubState::load(&data.join("plugins").join(super::hub::STATE_FILE));
    assert_eq!(state.seq, 101);
    println!("hub state: seq {} ids {:?}", state.seq, state.ids);

    // Rollback: the seq-100 index again is refused.
    write_hub(&hub_path, 100, hub_block(&metas));
    let mut s = ModsState::with_hub(Some(data.clone()), src);
    s.refresh_index();
    wait(&mut s, "old hub index", |s| s.index_state == IndexState::Loaded);
    assert!(s.index_errors.iter().any(|e| e.contains("seq 100 < 101")), "{:?}", s.index_errors);
    assert!(s.offers.is_empty());
}
