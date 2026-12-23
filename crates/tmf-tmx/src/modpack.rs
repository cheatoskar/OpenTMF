//! Mod pack and custom music a track points to.
//!
//! The track stores both as `CSystemPackDesc` file references (chunk `0x03043019` mod pack, `0x03043024` music):
//! `u8 version`, from version 3 a 32-byte checksum, `string path`, and with a path (version >= 1) or from
//! version 3 a `string url`. The original reads them from the challenge's mod-pack and custom-music fields.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::cache::{Dirs, url_hash, write_atomic};
use crate::http::{Http, is_public_http_url};
use crate::{Error, Result};

const MOD_PACK_CHUNK: u32 = 0x0304_3019;
const MAX_ZIP: usize = 256 << 20;
const MAX_UNPACKED: u64 = 1 << 30;
const MAX_ENTRIES: usize = 20_000;
const MAX_MUSIC: usize = 96 << 20;
const MAX_SKIN: usize = 64 << 20;
const SKIN_THREADS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModPackRef {
    /// Path as the author stored it (e.g. `ModPacks\Name.zip`).
    pub path: String,
    /// Where to download the zip; empty when the author attached none.
    pub url: String,
    pub checksum: Option<[u8; 32]>,
}

/// Mod pack reference of a `.Challenge.Gbx`; `Ok(None)` when it has none.
pub fn mod_pack_ref(bytes: &[u8]) -> Result<Option<ModPackRef>> {
    let g = tmf_gbx::Gbx::parse(bytes).map_err(|e| Error::Protocol(format!("GBX unreadable: {e}")))?;
    Ok(find_mod_pack(&g.body))
}

fn find_mod_pack(body: &[u8]) -> Option<ModPackRef> {
    let id = MOD_PACK_CHUNK.to_le_bytes();
    for at in (0..body.len().saturating_sub(12)).filter(|&i| body[i..i + 4] == id) {
        if body.get(at + 4..at + 8) != Some(b"PIKS") {
            continue;
        }
        let size = u32::from_le_bytes(body[at + 8..at + 12].try_into().ok()?) as usize;
        let Some(data) = body.get(at + 12..at + 12 + size) else { continue };
        if let Some(r) = parse_ref(data) {
            return Some(r).filter(|r| !r.path.is_empty() || !r.url.is_empty());
        }
    }
    None
}

fn parse_ref(d: &[u8]) -> Option<ModPackRef> {
    let version = *d.first()?;
    if version > 3 {
        return None;
    }
    let mut pos = 1;
    let checksum = if version >= 3 {
        let c: [u8; 32] = d.get(pos..pos + 32)?.try_into().ok()?;
        pos += 32;
        Some(c)
    } else {
        None
    };
    let (path, p) = string(d, pos)?;
    pos = p;
    let mut url = String::new();
    if (version >= 1 && !path.is_empty()) || version >= 3 {
        let (u, p) = string(d, pos)?;
        url = u;
        pos = p;
    }
    (pos == d.len()).then_some(ModPackRef { path, url, checksum })
}

fn string(d: &[u8], at: usize) -> Option<(String, usize)> {
    let n = u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize;
    if n > 4096 {
        return None;
    }
    let raw = d.get(at + 4..at + 4 + n)?;
    Some((String::from_utf8_lossy(raw).trim_start_matches('\u{feff}').to_string(), at + 4 + n))
}

/// An unpacked mod pack in the cache.
#[derive(Clone, Debug)]
pub struct ModPack {
    pub dir: PathBuf,
    /// Files relative to `dir`, forward slashes, sorted.
    pub files: Vec<String>,
}

impl ModPack {
    /// A file of the pack by relative path, ignoring case and the slash direction.
    pub fn file(&self, rel: &str) -> Option<PathBuf> {
        let want = rel.replace('\\', "/").to_ascii_lowercase();
        let want = want.trim_start_matches('/');
        self.files.iter().find(|f| f.to_ascii_lowercase() == want).map(|f| self.dir.join(f))
    }

    /// Unpacks a zip that already lies on disk (a mod in the game's user folder under Skins/Stadium/Mod, read
    /// only) into the cache; an unchanged file (same size and time) is not unpacked twice.
    pub fn from_zip_file(dirs: &Dirs, zip: &Path) -> Result<ModPack> {
        let meta = std::fs::metadata(zip)?;
        let stamp = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let key = format!("{}|{}|{stamp}", zip.display(), meta.len());
        let dir = dirs.modpacks_dir().join(url_hash(&key));
        if dir.join(".done").is_file() {
            return Self::scan(&dir);
        }
        if meta.len() > MAX_ZIP as u64 {
            return Err(Error::Protocol(format!("{}: too large", zip.display())));
        }
        Self::install(&dir, &std::fs::read(zip)?, &key)
    }

    fn install(dir: &Path, zip_bytes: &[u8], key: &str) -> Result<ModPack> {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir)?;
        if let Err(e) = unpack(zip_bytes, dir) {
            let _ = std::fs::remove_dir_all(dir);
            return Err(e);
        }
        write_atomic(&dir.join(".done"), key.as_bytes())?;
        Self::scan(dir)
    }

    fn scan(dir: &Path) -> Result<ModPack> {
        let mut files = Vec::new();
        walk(dir, dir, &mut files)?;
        files.retain(|f| f != ".done");
        files.sort();
        Ok(ModPack { dir: dir.to_path_buf(), files })
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            walk(root, &p, out)?;
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

/// Safe relative path of a zip entry: no root, no drive, no `..`.
fn safe_rel(name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    let mut out = PathBuf::new();
    for part in name.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." || part.contains(':') {
            return None;
        }
        out.push(part);
    }
    (out.components().all(|c| matches!(c, Component::Normal(_))) && out.components().count() > 0).then_some(out)
}

fn unpack(zip_bytes: &[u8], dir: &Path) -> Result<()> {
    unpack_up_to(zip_bytes, dir, MAX_UNPACKED)
}

fn unpack_up_to(zip_bytes: &[u8], dir: &Path, max: u64) -> Result<()> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|e| Error::Protocol(format!("not a ZIP: {e}")))?;
    if z.len() > MAX_ENTRIES {
        return Err(Error::Protocol(format!("ZIP has too many entries ({})", z.len())));
    }
    let mut total = 0u64;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| Error::Protocol(format!("ZIP entry {i}: {e}")))?;
        if f.is_dir() {
            continue;
        }
        let Some(rel) = safe_rel(f.name()) else { return Err(Error::Protocol(format!("unsafe ZIP path: {}", f.name()))) };
        // The size in the directory may lie: what comes out counts.
        let left = max - total;
        let mut buf = Vec::with_capacity(f.size().min(64 << 20) as usize);
        f.by_ref().take(left + 1).read_to_end(&mut buf)?;
        if f.size() > left || buf.len() as u64 > left {
            return Err(Error::Protocol("ZIP unpacks too large".into()));
        }
        total += buf.len() as u64;
        write_atomic(&dir.join(rel), &buf)?;
    }
    Ok(())
}

/// Keeps a stored game path (`Skins\Stadium\Mod\x.zip`, `ChallengeMusics\x.ogg`) usable below our downloads
/// folder: safe components only, and it has to start with `must_start` (case-insensitive, `\`-separated).
fn rel_below(rel: &str, must_start: &[&str]) -> Option<PathBuf> {
    let p = safe_rel(rel)?;
    let comps: Vec<String> = p.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    (comps.len() > must_start.len() && must_start.iter().zip(&comps).all(|(a, b)| a.eq_ignore_ascii_case(b))).then_some(p)
}

/// Fetches a file a track names (`rel` = stored path) from `url` to the same relative place below our downloads
/// folder, plus a `.loc` file with the address next to it, as the original does in `Documents\TrackMania`.
fn download_file(http: &dyn Http, dirs: &Dirs, dest: PathBuf, url: &str, max: usize, valid: impl Fn(&[u8]) -> Option<&'static str>) -> Result<PathBuf> {
    let r = http.get(url, max)?;
    if r.status != 200 {
        return Err(Error::Protocol(format!("{url}: HTTP {}", r.status)));
    }
    if let Some(why) = valid(&r.body) {
        return Err(Error::Protocol(format!("{url}: {why}")));
    }
    let dest = dirs.downloads_root().join(dest);
    write_atomic(&dest, &r.body)?;
    let mut loc = dest.clone().into_os_string();
    loc.push(".loc");
    write_atomic(Path::new(&loc), url.as_bytes())?;
    Ok(dest)
}

fn has_ext(p: &Path, exts: &[&str]) -> bool {
    p.extension().is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Downloads the mod zip a track names, e.g. `Skins\Stadium\Mod\x.zip`.
pub fn download_mod_zip(http: &dyn Http, dirs: &Dirs, rel: &str, url: &str) -> Result<PathBuf> {
    if !is_public_http_url(url) {
        return Err(Error::BadInput(format!("Mod pack address not allowed: {url}")));
    }
    let path = rel_below(rel, &["Skins"])
        .filter(|p| has_ext(p, &["zip"]))
        .ok_or_else(|| Error::BadInput(format!("Mod pack path not allowed: {rel}")))?;
    download_file(http, dirs, path, url, MAX_ZIP, |b| (!b.starts_with(b"PK")).then_some("not a ZIP"))
}

/// Downloads custom music (`rel` = stored path, `ChallengeMusics\x.ogg`).
pub fn download_music(http: &dyn Http, dirs: &Dirs, rel: &str, url: &str) -> Result<PathBuf> {
    if !is_public_http_url(url) {
        return Err(Error::BadInput(format!("Music address not allowed: {url}")));
    }
    let path = rel_below(rel, &["ChallengeMusics"]).ok_or_else(|| Error::BadInput(format!("Music path not allowed: {rel}")))?;
    let audio = |b: &[u8]| b.starts_with(b"OggS") || b.starts_with(b"RIFF") || b.starts_with(b"ID3") || b.first() == Some(&0xff);
    download_file(http, dirs, path, url, MAX_MUSIC, |b| (!audio(b)).then_some("not an audio file"))
}

/// Downloads the picture or video of a sign (`rel` = stored path, `Skins\Any\Advertisement\x.zip`).
pub fn download_skin(http: &dyn Http, dirs: &Dirs, rel: &str, url: &str) -> Result<PathBuf> {
    if !is_public_http_url(url) {
        return Err(Error::BadInput(format!("Sign address not allowed: {url}")));
    }
    let path = rel_below(rel, &["Skins"])
        .filter(|p| has_ext(p, &["zip", "bik", "dds", "tga", "png", "jpg", "jpeg"]))
        .ok_or_else(|| Error::BadInput(format!("Sign path not allowed: {rel}")))?;
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let valid = move |b: &[u8]| match ext.as_str() {
        "zip" => b.starts_with(b"PK"),
        "bik" => b.starts_with(b"BIK") || b.starts_with(b"KB2"),
        "dds" => b.starts_with(b"DDS "),
        "png" => b.starts_with(b"\x89PNG"),
        "jpg" | "jpeg" => b.starts_with(b"\xff\xd8"),
        // TGA has no signature: at least a header, and no error page.
        _ => b.len() > 18 && b.first() != Some(&b'<'),
    };
    download_file(http, dirs, path, url, MAX_SKIN, |b| (!valid(b)).then_some("not a file of this type"))
}

/// Addresses asked in this run: a dead one costs its waiting time once, a running download is not started twice.
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

type Download = fn(&dyn Http, &Dirs, &str, &str) -> Result<PathBuf>;

/// Downloads the signs `wanted` (`(stored path, address)`) side by side and waits at most `wait` for all of them. Slower
/// ones finish in the background and are there the next time the track is loaded.
pub fn fetch_skins<H: Http + Send + Sync + 'static>(http: H, dirs: &Dirs, wanted: Vec<(String, String)>, wait: Duration) -> Vec<String> {
    fetch(http, dirs, wanted.into_iter().map(|(rel, url)| ("Sign", download_skin as Download, rel, url)).collect(), wait)
}

/// Downloads the mod pack (with `mod_pack`) and the custom music a track names and that are missing here, under the
/// same rules as [`fetch_skins`].
pub fn fetch_track_files<H: Http + Send + Sync + 'static>(
    http: H,
    dirs: &Dirs,
    user_roots: &[PathBuf],
    track: &[u8],
    mod_pack: bool,
    wait: Duration,
) -> Vec<String> {
    let roots = with_downloads(dirs, user_roots);
    let mut wanted: Vec<(&'static str, Download, String, String)> = Vec::new();
    if mod_pack && let Ok(Some(m)) = mod_pack_ref(track) {
        wanted.push(("Mod pack", download_mod_zip, m.path, m.url));
    }
    if let Ok(Some(m)) = tmf_gbx::custom_music(track)
        && m.path.to_ascii_lowercase().ends_with(".ogg")
    {
        wanted.push(("Music", download_music, m.path, m.url));
    }
    wanted.retain(|(_, _, rel, url)| !url.is_empty() && find_in(&roots, rel).is_none());
    fetch(http, dirs, wanted, wait)
}

fn fetch<H: Http + Send + Sync + 'static>(
    http: H,
    dirs: &Dirs,
    wanted: Vec<(&'static str, Download, String, String)>,
    wait: Duration,
) -> Vec<String> {
    let mut notes = Vec::new();
    let todo: Vec<_> = {
        let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        wanted.into_iter().filter(|(_, _, _, u)| !asked.contains(u) && { asked.push(u.clone()); true }).collect()
    };
    let count = todo.len();
    let (http, queue) = (Arc::new(http), Arc::new(Mutex::new(todo.into_iter())));
    let (tx, rx) = std::sync::mpsc::channel();
    for _ in 0..count.min(SKIN_THREADS) {
        let (http, queue, dirs, tx) = (http.clone(), queue.clone(), dirs.clone(), tx.clone());
        std::thread::spawn(move || {
            loop {
                let Some((what, get, rel, url)) = queue.lock().unwrap_or_else(|e| e.into_inner()).next() else { return };
                let note = get(&*http, &dirs, &rel, &url).err().map(|e| format!("{what} {rel}: {e}"));
                let _ = tx.send(note);
            }
        });
    }
    drop(tx);
    let end = Instant::now() + wait;
    for done in 0..count {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(note) => notes.extend(note),
            Err(_) => {
                notes.push(format!("{} files of the track still downloading; they are there the next time it is loaded", count - done));
                break;
            }
        }
    }
    notes
}

/// What a track needs besides its own file.
#[derive(Debug, Default)]
pub struct Prepared {
    pub mod_pack: Option<ModPack>,
    /// The stored mod pack path, e.g. `Skins\Stadium\Mod\x.zip`.
    pub mod_pack_rel: Option<String>,
    pub music: Option<PathBuf>,
    /// One German line per thing that could not be done.
    pub notes: Vec<String>,
}

fn find_in(roots: &[PathBuf], rel: &str) -> Option<PathBuf> {
    roots.iter().find_map(|r| tmf_paths::resolve_ci(r, rel)).filter(|p| p.is_file())
}

fn with_downloads(dirs: &Dirs, user_roots: &[PathBuf]) -> Vec<PathBuf> {
    user_roots.iter().cloned().chain([dirs.downloads_root()]).collect()
}

/// The mod pack stored as `rel`, looked up like [`prepare`] does; `None` if the file is not here.
pub fn local_mod_pack(dirs: &Dirs, user_roots: &[PathBuf], rel: &str) -> Result<Option<ModPack>> {
    find_in(&with_downloads(dirs, user_roots), rel).map(|zip| ModPack::from_zip_file(dirs, &zip)).transpose()
}

/// Finds the mod pack and the custom music of a track. `user_roots` are the places a stored path is looked up first
/// (read only: `Documents\TrackMania`), then our downloads, which [`fetch_track_files`] fills.
pub fn prepare(dirs: &Dirs, user_roots: &[PathBuf], track: &[u8]) -> Prepared {
    let mut out = prepare_music(dirs, user_roots, track);
    match mod_pack_ref(track) {
        Ok(Some(m)) => match local_mod_pack(dirs, user_roots, &m.path) {
            Ok(Some(p)) => {
                out.mod_pack = Some(p);
                out.mod_pack_rel = Some(m.path);
            }
            Err(e) => out.notes.push(format!("Mod pack {}: {e}", m.path)),
            Ok(None) if m.url.is_empty() => out.notes.push(format!("Mod pack {} missing and the track names no address", m.path)),
            Ok(None) => out.notes.push(format!("Mod pack {} not present", m.path)),
        },
        Ok(None) => {}
        Err(e) => out.notes.push(format!("Mod pack reference: {e}")),
    }
    out
}

/// The custom music alone, for a track whose mod pack is not used.
pub fn prepare_music(dirs: &Dirs, user_roots: &[PathBuf], track: &[u8]) -> Prepared {
    let mut out = Prepared::default();
    if let Ok(Some(m)) = tmf_gbx::custom_music(track) {
        if m.path.to_ascii_lowercase().ends_with(".ogg") {
            out.music = find_in(&with_downloads(dirs, user_roots), &m.path);
        } else {
            out.notes.push(format!("Music {}: only .ogg is playable", m.path));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::temp_root;
    use crate::http::fake::Fake;
    use std::io::Write;

    fn w(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    fn s(v: &mut Vec<u8>, t: &str) {
        w(v, t.len() as u32);
        v.extend_from_slice(t.as_bytes());
    }

    fn chunk(version: u8, path: &str, url: &str) -> Vec<u8> {
        let mut d = vec![version];
        if version >= 3 {
            d.extend_from_slice(&[7; 32]);
        }
        s(&mut d, path);
        if (version >= 1 && !path.is_empty()) || version >= 3 {
            s(&mut d, url);
        }
        let mut c = Vec::new();
        w(&mut c, MOD_PACK_CHUNK);
        c.extend_from_slice(b"PIKS");
        w(&mut c, d.len() as u32);
        c.extend(d);
        c
    }

    #[test]
    fn finds_reference_with_url() {
        let mut body = vec![1u8; 9];
        body.extend(chunk(2, "ModPacks\\Fancy.zip", "http://example.org/Fancy.zip"));
        w(&mut body, 0x0304_301C);
        let r = find_mod_pack(&body).unwrap();
        assert_eq!((r.path.as_str(), r.url.as_str()), ("ModPacks\\Fancy.zip", "http://example.org/Fancy.zip"));
        assert!(r.checksum.is_none());
        let r = find_mod_pack(&chunk(3, "a.zip", "http://x.org/a.zip")).unwrap();
        assert_eq!(r.checksum, Some([7; 32]));
    }

    #[test]
    fn empty_or_broken_reference_is_none() {
        assert_eq!(find_mod_pack(&chunk(2, "", "")), None);
        assert_eq!(find_mod_pack(&chunk(0, "", "")), None);
        let mut broken = chunk(2, "a", "b");
        broken.truncate(broken.len() - 2);
        assert_eq!(find_mod_pack(&broken), None);
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
            let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for (n, d) in entries {
                z.start_file(*n, opt).unwrap();
                z.write_all(d).unwrap();
            }
            z.finish().unwrap();
        }
        out
    }

    #[test]
    fn local_zip_is_unpacked_into_the_cache_once() {
        let root = temp_root("localzip");
        let dirs = Dirs::at(&root);
        let zip = root.join("m.zip");
        std::fs::write(&zip, zip_of(&[("Image/StadiumRoadD.dds", b"X"), ("Moods/Day/SkyColor.tga", b"Y")])).unwrap();
        let m = ModPack::from_zip_file(&dirs, &zip).unwrap();
        assert_eq!(m.files, ["Image/StadiumRoadD.dds", "Moods/Day/SkyColor.tga"]);
        assert!(m.file("moods/day/skycolor.tga").is_some());
        let again = ModPack::from_zip_file(&dirs, &zip).unwrap();
        assert_eq!(again.dir, m.dir);
        assert!(zip.is_file(), "the source is never touched");
    }

    #[test]
    fn zip_slip_is_refused_and_paths_stay_below_downloads() {
        let root = temp_root("slip");
        let dirs = Dirs::at(&root);
        let z = zip_of(&[("..\\evil.txt", b"x")]);
        assert!(unpack(&z, &root.join("x")).is_err());
        assert!(!root.join("evil.txt").exists());
        let f = Fake::default();
        assert!(download_mod_zip(&f, &dirs, "Skins\\Stadium\\Mod\\..\\..\\x.zip", "http://example.org/x.zip").is_err());
        assert!(download_mod_zip(&f, &dirs, "Other\\x.zip", "http://example.org/x.zip").is_err());
        assert!(download_mod_zip(&f, &dirs, "Skins\\Stadium\\Mod\\x.zip", "http://127.0.0.1/x.zip").is_err());
        assert!(safe_rel("a/b/../c").is_none() && safe_rel("C:/x").is_none());
        assert_eq!(safe_rel("/etc/x"), Some(PathBuf::from("etc/x")));
        assert!(f.requests.borrow().is_empty());
    }

    #[test]
    fn unpacking_stops_at_the_size_limit_even_when_the_zip_lies_about_it() {
        let root = temp_root("bomb");
        let honest = zip_of(&[("Image/a.dds", &[0; 600]), ("Image/b.dds", &[0; 600])]);
        assert!(unpack_up_to(&honest, &root.join("a"), 1200).is_ok());
        assert!(unpack_up_to(&honest, &root.join("b"), 1199).is_err());
        // The uncompressed size in the local (+22) and the central header (+24) says 1 byte.
        let mut lying = zip_of(&[("Image/a.dds", &[0; 4000])]);
        let central = lying.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        for at in [22, central + 24] {
            lying[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
        }
        assert!(unpack_up_to(&lying, &root.join("c"), 1000).is_err());
    }

    #[test]
    fn music_alone_leaves_the_mod_pack_out() {
        let root = temp_root("musiconly");
        let p = prepare_music(&Dirs::at(&root), &[], b"no track");
        assert!(p.mod_pack.is_none() && p.music.is_none() && p.notes.is_empty());
    }

    #[test]
    fn downloaded_zip_lands_where_the_original_keeps_mods_with_a_loc_file() {
        let root = temp_root("dlzip");
        let dirs = Dirs::at(&root);
        let f = Fake::default();
        f.push(200, &[], zip_of(&[("Image/StadiumRoadD.dds", b"X")]));
        let p = download_mod_zip(&f, &dirs, "Skins\\Stadium\\Mod\\x.zip", "http://example.org/x.zip").unwrap();
        assert!(p.ends_with("downloads/Skins/Stadium/Mod/x.zip") || p.ends_with("downloads\\Skins\\Stadium\\Mod\\x.zip"));
        assert_eq!(std::fs::read(p.with_extension("zip.loc")).unwrap(), b"http://example.org/x.zip");
        f.push(200, &[], b"<html>".to_vec());
        assert!(download_mod_zip(&f, &dirs, "Skins\\Stadium\\Mod\\y.zip", "http://example.org/y.zip").is_err());
    }

    #[test]
    fn music_goes_to_challenge_musics_and_must_be_audio() {
        let root = temp_root("music");
        let dirs = Dirs::at(&root);
        let f = Fake::default();
        f.push(200, &[], b"<html>".to_vec());
        assert!(download_music(&f, &dirs, "ChallengeMusics\\a.ogg", "http://example.org/a.ogg").is_err());
        f.push(200, &[], b"OggS....".to_vec());
        let p = download_music(&f, &dirs, "ChallengeMusics\\a.ogg", "http://example.org/a.ogg").unwrap();
        assert!(p.is_file() && p.parent().unwrap().ends_with("ChallengeMusics"));
        assert_eq!(std::fs::read(p.with_extension("ogg.loc")).unwrap(), b"http://example.org/a.ogg");
        assert!(download_music(&f, &dirs, "Elsewhere\\a.ogg", "http://example.org/a.ogg").is_err());
    }

    #[test]
    fn sign_goes_to_its_stored_place_and_must_be_what_its_name_says() {
        let root = temp_root("sign");
        let dirs = Dirs::at(&root);
        let f = Fake::default();
        f.push(200, &[], b"DDS ....".to_vec());
        let p = download_skin(&f, &dirs, "Skins\\Any\\Advertisement\\a.dds", "http://example.org/a.dds").unwrap();
        assert!(p.starts_with(dirs.downloads_root()) && p.is_file() && p.with_extension("dds.loc").is_file());
        for (rel, body) in [("a.zip", &b"<html>"[..]), ("a.bik", &b"PK.."[..]), ("a.tga", &b"<!doctype html><html>"[..])] {
            f.push(200, &[], body.to_vec());
            assert!(download_skin(&f, &dirs, &format!("Skins\\Any\\{rel}"), "http://example.org/x").is_err(), "{rel}");
        }
        let asked = f.requests.borrow().len();
        for rel in ["Skins\\Any\\a.exe", "Tracks\\a.dds", "Skins\\..\\..\\a.dds"] {
            assert!(download_skin(&f, &dirs, rel, "http://example.org/x").is_err(), "{rel}");
        }
        assert!(download_skin(&f, &dirs, "Skins\\Any\\a.dds", "http://192.168.0.1/a.dds").is_err());
        assert_eq!(f.requests.borrow().len(), asked);
    }

    struct Slow;
    impl Http for Slow {
        fn get(&self, url: &str, _: usize) -> std::result::Result<crate::Response, crate::HttpError> {
            if url.contains("slow") {
                std::thread::sleep(Duration::from_millis(1500));
            }
            Ok(crate::Response { status: if url.contains("gone") { 404 } else { 200 }, headers: Vec::new(), body: b"DDS ".to_vec() })
        }
    }

    #[test]
    fn a_slow_mod_pack_does_not_hold_the_track_either() {
        let root = temp_root("slowmod");
        let dirs = Dirs::at(&root);
        let job = |url: &str| vec![("Mod pack", download_mod_zip as Download, "Skins\\Stadium\\Mod\\s.zip".to_string(), url.to_string())];
        let t0 = Instant::now();
        let notes = fetch(Slow, &dirs, job("http://slow.example.org/mod.zip"), Duration::from_millis(200));
        assert!(t0.elapsed() < Duration::from_millis(1200), "{:?}", t0.elapsed());
        assert!(notes.len() == 1 && notes[0].contains("still downloading"), "{notes:?}");
        // Asked before: no second wait while it runs.
        assert!(fetch(Slow, &dirs, job("http://slow.example.org/mod.zip"), Duration::from_secs(5)).is_empty());
        let notes = fetch(Slow, &dirs, job("http://example.org/gone-mod.zip"), Duration::from_secs(5));
        assert!(notes.len() == 1 && notes[0].contains("404"), "{notes:?}");
    }

    #[test]
    fn a_slow_sign_does_not_hold_the_track_and_a_dead_address_is_asked_once() {
        let root = temp_root("signs");
        let dirs = Dirs::at(&root);
        let one = |n: &str| (format!("Skins\\Any\\{n}.dds"), format!("http://example.org/fetch-skins/{n}.dds"));
        let t = Instant::now();
        let notes = fetch_skins(Slow, &dirs, vec![one("quick"), one("gone"), one("slow")], Duration::from_millis(500));
        assert!(t.elapsed() < Duration::from_millis(1400));
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(dirs.downloads_root().join("Skins/Any/quick.dds").is_file());
        assert!(fetch_skins(Slow, &dirs, vec![one("gone")], Duration::from_secs(1)).is_empty());
        std::thread::sleep(Duration::from_millis(1600));
        assert!(dirs.downloads_root().join("Skins/Any/slow.dds").is_file());
    }
}
