//! Verified install of a release ZIP into the launcher's folder: SHA256SUMS check, extraction into a staging folder on
//! the same volume with zip-slip checks, then per-file replacement by rename with `*.old` backups and rollback.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use tmf_update::release::ZIP_ASSET;
use tmf_update::sums;

pub const LAUNCHER_EXE: &str = "OpenTMF.exe";
pub const STAGING_PREFIX: &str = ".opentmf-update-";
/// A running copy of these blocks the update (the clients and render-bench load fv_shim.dll).
pub const BLOCKING: [&str; 4] = ["tmf-client.exe", "tmf-client-mods.exe", "render-bench.exe", "fv_shim.dll"];

const MAX_ENTRIES: usize = 4096;
const MAX_FILE: u64 = 1 << 30;
const MAX_TOTAL: u64 = 2 << 30;
const MAX_DEPTH: usize = 8;

/// Size limits of one extraction.
#[derive(Clone, Copy)]
pub struct Limits {
    pub entries: usize,
    pub file: u64,
    pub total: u64,
}

const RELEASE_LIMITS: Limits = Limits { entries: MAX_ENTRIES, file: MAX_FILE, total: MAX_TOTAL };

fn safe_component(p: &str) -> bool {
    if p.is_empty() || p == "." || p == ".." || p.starts_with(' ') || p.ends_with(['.', ' ']) {
        return false;
    }
    if p.chars().any(|c| c.is_control() || "\\:*?\"<>|".contains(c)) {
        return false;
    }
    // DOS device names stay devices on Windows, with any extension.
    let stem = p.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit();
    !(numbered || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"))
}

/// Path components of a ZIP entry name; anything absolute, with `..`, a drive, a backslash, or a name Windows would
/// silently alias (trailing dot or space, device names) is refused.
pub fn entry_components(name: &str) -> Result<Vec<String>, String> {
    let bad = || format!("unsafe path in the ZIP: {:?}", name.chars().take(80).collect::<String>());
    if name.is_empty() || name.len() > 240 || name.starts_with('/') {
        return Err(bad());
    }
    let parts: Vec<&str> = name.strip_suffix('/').unwrap_or(name).split('/').collect();
    if parts.len() > MAX_DEPTH || !parts.iter().all(|p| safe_component(p)) {
        return Err(bad());
    }
    Ok(parts.into_iter().map(String::from).collect())
}

/// The prefix every entry carries: empty if the launcher sits at the ZIP root, else its single top-level folder.
fn root_prefix(names: &[String]) -> Result<String, String> {
    if names.iter().any(|n| n == LAUNCHER_EXE) {
        return Ok(String::new());
    }
    let top = names
        .iter()
        .find_map(|n| n.strip_suffix(LAUNCHER_EXE).filter(|t| t.ends_with('/') && t.matches('/').count() == 1))
        .map(str::to_string)
        .ok_or_else(|| format!("the ZIP does not contain {LAUNCHER_EXE}"))?;
    if names.iter().all(|n| n.starts_with(&top)) {
        Ok(top)
    } else {
        Err(format!("the ZIP does not contain {LAUNCHER_EXE}"))
    }
}

/// Extracts the regular files of the release ZIP below the new folder `dest`; returns their relative paths.
pub fn extract(zip_path: &Path, dest: &Path) -> Result<Vec<PathBuf>, String> {
    extract_with(zip_path, dest, RELEASE_LIMITS, &root_prefix)
}

/// As [`extract`], with the limits and the rule that picks the common prefix of the entries (a plugin ZIP has none).
pub fn extract_with(
    zip_path: &Path,
    dest: &Path,
    limits: Limits,
    prefix_of: &dyn Fn(&[String]) -> Result<String, String>,
) -> Result<Vec<PathBuf>, String> {
    let file = File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("the ZIP cannot be read ({e})"))?;
    if zip.len() > limits.entries {
        return Err("the ZIP has too many entries".into());
    }
    let names: Vec<String> = zip.file_names().map(str::to_string).collect();
    let prefix = prefix_of(&names)?;
    fs::create_dir(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| format!("the ZIP cannot be read ({e})"))?;
        let name = f.name().to_string();
        if f.encrypted() {
            return Err(format!("encrypted entry in the ZIP: {name}"));
        }
        // Only regular files and folders; symlinks and other special entries are refused.
        if let Some(mode) = f.unix_mode()
            && !matches!(mode & 0o170000, 0 | 0o100000 | 0o040000)
        {
            return Err(format!("link or special file in the ZIP: {name}"));
        }
        let rel = name.strip_prefix(prefix.as_str()).ok_or_else(|| format!("unsafe path in the ZIP: {name}"))?;
        if rel.is_empty() {
            continue;
        }
        let comps = entry_components(rel)?;
        let rel_path: PathBuf = comps.iter().collect();
        if f.is_dir() {
            fs::create_dir_all(dest.join(&rel_path)).map_err(|e| format!("{rel}: {e}"))?;
            continue;
        }
        if !seen.insert(comps.join("/").to_lowercase()) {
            return Err(format!("duplicate entry in the ZIP: {name}"));
        }
        if f.size() > limits.file {
            return Err(format!("{rel} is larger than allowed"));
        }
        let target = dest.join(&rel_path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{rel}: {e}"))?;
        }
        let mut out = OpenOptions::new().write(true).create_new(true).open(&target).map_err(|e| format!("{rel}: {e}"))?;
        // Declared sizes are not trusted; the CRC is checked by the reader at the end of the entry.
        let written = io::copy(&mut (&mut f).take(limits.file + 1), &mut out).map_err(|e| format!("{rel}: {e}"))?;
        total += written;
        if written > limits.file || total > limits.total {
            return Err("the ZIP unpacks to more data than allowed".into());
        }
        files.push(rel_path);
    }
    Ok(files)
}

/// Files of `names` in `dir` held by a running process: a running program or loaded library cannot be opened for
/// writing on Windows (sharing violation), while an idle one can without being changed.
pub fn in_use(dir: &Path, names: &[&str]) -> Vec<String> {
    names
        .iter()
        .filter(|n| {
            let p = dir.join(n);
            p.is_file() && OpenOptions::new().write(true).open(&p).is_err()
        })
        .map(|n| n.to_string())
        .collect()
}

/// Creates the missing parent folders of `rel` below `root`; an existing link or junction on the way is refused.
fn ensure_real_dirs(root: &Path, rel: &Path) -> Result<(), String> {
    let mut path = root.to_path_buf();
    let Some(parent) = rel.parent() else { return Ok(()) };
    for c in parent.components() {
        path.push(c);
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
            Ok(_) => return Err(format!("{} is not a plain folder", path.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Ok(())
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// `<file>.old`, or `<file>.<n>.old` if an older backup is still locked by a process that has not exited yet.
fn free_backup(target: &Path) -> Result<PathBuf, String> {
    for n in 0..10 {
        let b = with_suffix(target, &if n == 0 { ".old".to_string() } else { format!(".{n}.old") });
        match fs::symlink_metadata(&b) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(b),
            Ok(m) if m.is_file() && fs::remove_file(&b).is_ok() => return Ok(b),
            _ => {}
        }
    }
    Err(format!("no free backup name for {}", target.display()))
}

struct Replaced {
    target: PathBuf,
    backup: Option<PathBuf>,
}

fn replace_one(src: &Path, install: &Path, rel: &Path) -> Result<Replaced, String> {
    let target = install.join(rel);
    let shown = rel.display();
    ensure_real_dirs(install, rel)?;
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::rename(src, &target).map_err(|e| format!("{shown}: {e}"))?;
            return Ok(Replaced { target, backup: None });
        }
        Err(e) => return Err(format!("{shown}: {e}")),
        Ok(m) if !m.is_file() => return Err(format!("{shown} is not a plain file")),
        Ok(_) => {}
    }
    let backup = free_backup(&target)?;
    // Usual case: keep a copy, then swap the new file in with one rename (MoveFileEx replace on Windows).
    if fs::copy(&target, &backup).is_ok() {
        if fs::rename(src, &target).is_ok() {
            return Ok(Replaced { target, backup: Some(backup) });
        }
        fs::remove_file(&backup).map_err(|e| format!("{}: {e}", backup.display()))?;
    }
    // A running program or loaded library cannot be overwritten, but it can be renamed.
    fs::rename(&target, &backup).map_err(|e| format!("{shown}: {e}"))?;
    if let Err(e) = fs::rename(src, &target) {
        let _ = fs::rename(&backup, &target);
        return Err(format!("{shown}: {e}"));
    }
    Ok(Replaced { target, backup: Some(backup) })
}

fn rollback(done: &[Replaced]) {
    for r in done.iter().rev() {
        let _ = match &r.backup {
            Some(b) => fs::rename(b, &r.target),
            None => fs::remove_file(&r.target),
        };
    }
}

/// Moves the staged files into `install`; on any failure every file replaced so far is restored.
pub fn replace_files(staged: &Path, install: &Path, files: &[PathBuf]) -> Result<(), String> {
    let mut done = Vec::with_capacity(files.len());
    for rel in files {
        match replace_one(&staged.join(rel), install, rel) {
            Ok(r) => done.push(r),
            Err(e) => {
                rollback(&done);
                return Err(e);
            }
        }
    }
    // Backups of files no process holds go now; the running launcher's own go at its next start.
    for r in &done {
        if let Some(b) = &r.backup {
            let _ = fs::remove_file(b);
        }
    }
    Ok(())
}

/// Checks the ZIP against the checksum list, unpacks it into `staging` and replaces the files in `install`.
/// Returns the path of the new launcher.
pub fn install_zip(zip: &Path, sums_text: &str, install: &Path, staging: &Path, on_verified: &dyn Fn()) -> Result<PathBuf, String> {
    sums::verify(zip, sums_text, ZIP_ASSET).map_err(|e| format!("{e}; nothing was changed"))?;
    on_verified();
    let files_dir = staging.join("files");
    let files = extract(zip, &files_dir)?;
    let busy = in_use(install, &BLOCKING);
    if !busy.is_empty() {
        return Err(format!("{} is in use; close the game and try again", busy.join(", ")));
    }
    replace_files(&files_dir, install, &files)?;
    Ok(install.join(LAUNCHER_EXE))
}

fn backup_base(name: &str) -> Option<&str> {
    let base = name.strip_suffix(".old")?;
    Some(match base.rsplit_once('.') {
        Some((b, n)) if n.len() == 1 && n.as_bytes()[0].is_ascii_digit() => b,
        _ => base,
    })
}

/// Removes backups (`<file>.old` / `<file>.<n>.old` next to an existing `<file>`) and staging folders of an earlier
/// update. Returns how many could not be removed yet (the previous launcher may still be exiting).
pub fn cleanup(install: &Path) -> usize {
    fn walk(dir: &Path, depth: usize, top: bool, left: &mut usize) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name();
            let Some(name) = name.to_str() else { continue };
            let path = e.path();
            if ft.is_dir() {
                if top && name.starts_with(STAGING_PREFIX) {
                    if fs::remove_dir_all(&path).is_err() {
                        *left += 1;
                    }
                } else if depth < MAX_DEPTH {
                    walk(&path, depth + 1, false, left);
                }
            } else if ft.is_file()
                && let Some(base) = backup_base(name)
                && dir.join(base).is_file()
                && fs::remove_file(&path).is_err()
            {
                *left += 1;
            }
        }
    }
    let mut left = 0;
    walk(install, 0, true, &mut left);
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("tmf-launcher-upd-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(File::create(path).unwrap());
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            if name.ends_with('/') {
                w.add_directory(*name, opt).unwrap();
            } else {
                w.start_file(*name, opt).unwrap();
                w.write_all(data).unwrap();
            }
        }
        w.finish().unwrap();
    }

    fn sums_for(zip: &Path) -> String {
        format!("{}  {ZIP_ASSET}\n", sums::hex(&sums::sha256_file(zip).unwrap()))
    }

    #[test]
    fn entry_names_are_validated() {
        assert_eq!(entry_components("docs/images/a.png").unwrap(), ["docs", "images", "a.png"]);
        assert_eq!(entry_components("LICENSES/").unwrap(), ["LICENSES"]);
        for bad in [
            "",
            "/etc/passwd",
            "../evil.exe",
            "a/../../evil.exe",
            "a/./b",
            "a//b",
            "C:/Windows/evil.dll",
            "C:evil.dll",
            "a\\..\\evil.exe",
            "evil.exe.",
            "evil.exe ",
            "CON",
            "nul.txt",
            "lpt1.dll",
            "a/COM3.log",
            "x:stream",
            "a/b/c/d/e/f/g/h/i",
        ] {
            assert!(entry_components(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn zip_slip_and_links_are_rejected() {
        let t = TempDir::new("slip");
        for (i, entries) in [
            vec![(LAUNCHER_EXE, &b"x"[..]), ("../outside.txt", b"evil")],
            vec![(LAUNCHER_EXE, &b"x"[..]), ("/abs.txt", b"evil")],
            vec![(LAUNCHER_EXE, &b"x"[..]), ("sub\\..\\..\\win.txt", b"evil")],
            vec![(LAUNCHER_EXE, &b"x"[..]), ("a.txt", b"1"), ("A.TXT", b"2")],
            vec![("readme.txt", &b"no launcher"[..])],
        ]
        .into_iter()
        .enumerate()
        {
            let z = t.0.join(format!("{i}.zip"));
            make_zip(&z, &entries);
            let dest = t.0.join(format!("out{i}"));
            assert!(extract(&z, &dest).is_err(), "case {i}");
            assert!(!t.0.join("outside.txt").exists() && !t.0.join("win.txt").exists());
        }

        let z = t.0.join("link.zip");
        let mut w = zip::ZipWriter::new(File::create(&z).unwrap());
        let opt = SimpleFileOptions::default();
        w.start_file(LAUNCHER_EXE, opt).unwrap();
        w.write_all(b"x").unwrap();
        w.add_symlink("evil", "../../Windows", opt).unwrap();
        w.finish().unwrap();
        assert!(extract(&z, &t.0.join("outlink")).unwrap_err().contains("link"));
    }

    #[test]
    fn extracts_root_or_single_top_folder() {
        let t = TempDir::new("root");
        let z = t.0.join("a.zip");
        make_zip(&z, &[("opentmf/", b""), ("opentmf/OpenTMF.exe", b"L"), ("opentmf/docs/images/i.png", b"P")]);
        let mut files = extract(&z, &t.0.join("x")).unwrap();
        files.sort();
        assert_eq!(files, [PathBuf::from("OpenTMF.exe"), ["docs", "images", "i.png"].iter().collect()]);
        assert_eq!(fs::read(t.0.join("x/docs/images/i.png")).unwrap(), b"P");
    }

    fn fake_install(dir: &Path) {
        fs::create_dir_all(dir.join("LICENSES")).unwrap();
        for (n, d) in [(LAUNCHER_EXE, "old launcher"), ("tmf-client.exe", "old client"), ("fv_shim.dll", "old shim"), ("LICENSES/a.txt", "old lic"), ("user-notes.txt", "mine")] {
            fs::write(dir.join(n), d).unwrap();
        }
    }

    #[test]
    fn install_replaces_files_and_keeps_others() {
        let t = TempDir::new("inst");
        let install = t.0.join("OpenTMF");
        fake_install(&install);
        let z = t.0.join(ZIP_ASSET);
        make_zip(
            &z,
            &[
                (LAUNCHER_EXE, b"new launcher"),
                ("tmf-client.exe", b"new client"),
                ("fv_shim.dll", b"new shim"),
                ("LICENSES/a.txt", b"new lic"),
                ("docs/images/new.png", b"png"),
            ],
        );
        let staging = install.join(format!("{STAGING_PREFIX}test"));
        fs::create_dir(&staging).unwrap();
        let exe = install_zip(&z, &sums_for(&z), &install, &staging, &|| {}).unwrap();
        assert_eq!(exe, install.join(LAUNCHER_EXE));
        for (n, d) in [
            (LAUNCHER_EXE, "new launcher"),
            ("tmf-client.exe", "new client"),
            ("fv_shim.dll", "new shim"),
            ("LICENSES/a.txt", "new lic"),
            ("docs/images/new.png", "png"),
            ("user-notes.txt", "mine"),
        ] {
            assert_eq!(fs::read_to_string(install.join(n)).unwrap(), d, "{n}");
        }
        assert!(!install.join("tmf-client.exe.old").exists());

        // Leftovers of a previous update; an unrelated *.old without its base file stays.
        fs::write(install.join("OpenTMF.exe.old"), "x").unwrap();
        fs::write(install.join("fv_shim.dll.1.old"), "x").unwrap();
        fs::write(install.join("save.old"), "keep").unwrap();
        assert_eq!(cleanup(&install), 0);
        assert!(!install.join("OpenTMF.exe.old").exists());
        assert!(!install.join("fv_shim.dll.1.old").exists());
        assert!(install.join("save.old").exists());
        assert!(!staging.exists());
    }

    #[test]
    fn checksum_mismatch_or_missing_entry_changes_nothing() {
        let t = TempDir::new("sum");
        let install = t.0.join("OpenTMF");
        fake_install(&install);
        let z = t.0.join(ZIP_ASSET);
        make_zip(&z, &[(LAUNCHER_EXE, b"new launcher")]);
        let staging = t.0.join("stage");
        fs::create_dir(&staging).unwrap();
        let wrong = format!("{}  {ZIP_ASSET}\n", "0".repeat(64));
        assert!(install_zip(&z, &wrong, &install, &staging, &|| {}).unwrap_err().contains("does not match"));
        let other = format!("{}  opentmf.apk\n", sums::hex(&sums::sha256_file(&z).unwrap()));
        assert!(install_zip(&z, &other, &install, &staging, &|| {}).unwrap_err().contains("no entry"));
        assert_eq!(fs::read_to_string(install.join(LAUNCHER_EXE)).unwrap(), "old launcher");
        assert!(!staging.join("files").exists());
    }

    #[test]
    fn failure_mid_way_rolls_back() {
        let t = TempDir::new("roll");
        let install = t.0.join("OpenTMF");
        fake_install(&install);
        // A folder where the ZIP has a file makes the second replacement fail.
        fs::create_dir(install.join("blocker.dll")).unwrap();
        let staged = t.0.join("staged");
        fs::create_dir_all(&staged).unwrap();
        fs::write(staged.join(LAUNCHER_EXE), "new launcher").unwrap();
        fs::write(staged.join("blocker.dll"), "new").unwrap();
        fs::write(staged.join("brand-new.txt"), "new").unwrap();
        let files: Vec<PathBuf> = ["brand-new.txt", LAUNCHER_EXE, "blocker.dll"].iter().map(PathBuf::from).collect();
        assert!(replace_files(&staged, &install, &files).is_err());
        assert_eq!(fs::read_to_string(install.join(LAUNCHER_EXE)).unwrap(), "old launcher");
        assert!(!install.join("brand-new.txt").exists());
        assert!(!install.join("OpenTMF.exe.old").exists());
    }

    #[cfg(windows)]
    #[test]
    fn running_program_is_detected_and_still_replaced_by_rename() {
        let t = TempDir::new("run");
        let install = t.0.join("OpenTMF");
        fake_install(&install);
        // A real program held open by the loader: a copy of PING running for a few seconds.
        let sys = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        fs::copy(sys.join(r"System32\PING.EXE"), install.join(LAUNCHER_EXE)).unwrap();
        let mut child = std::process::Command::new(install.join(LAUNCHER_EXE))
            .args(["-n", "4", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(in_use(&install, &[LAUNCHER_EXE, "fv_shim.dll"]), [LAUNCHER_EXE]);
        let staged = t.0.join("staged");
        fs::create_dir_all(&staged).unwrap();
        fs::write(staged.join(LAUNCHER_EXE), "new launcher").unwrap();
        replace_files(&staged, &install, &[PathBuf::from(LAUNCHER_EXE)]).unwrap();
        assert_eq!(fs::read_to_string(install.join(LAUNCHER_EXE)).unwrap(), "new launcher");
        assert!(install.join("OpenTMF.exe.old").exists(), "the running copy stays as .old until it exits");
        assert_eq!(cleanup(&install), 1);
        let _ = child.kill();
        let _ = child.wait();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(cleanup(&install), 0);
        assert!(!install.join("OpenTMF.exe.old").exists());
    }
}
