//! Read access to the `.pak` archives of TrackMania United/Nations Forever.
//!
//! Port of the pak logic from ForeverValidator (MIT, `src/format/pack/installed/`):
//! `packlist.dat` provides a key string per pak, from which a Blowfish key is derived.
//! The header and file directory of a pak are encrypted with Blowfish-CBC, as are most
//! files. Files may additionally be zlib-compressed.
//!
//! Encrypted GBX files need "feedback" from the parser while decrypting (see
//! [`stream`]). [`PackSet::read`] decrypts without feedback; that is exact for non-GBX files
//! (DDS, TGA, ...) and for short GBX files. For GBX files where that is not enough,
//! [`PackSet::open_stream`] returns a stream that a parser (e.g. `tmf-gbx`) feeds with feedback
//! with feedback.

pub mod classes;
pub mod crypto;
pub mod keys;
pub mod paths;
pub mod stream;
mod trace;

use std::collections::HashMap;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use blowfish::Blowfish;
use blowfish::cipher::KeyInit;
use memmap2::Mmap;

use crate::crypto::{CbcReader, PakKey, md5_bytes};
use crate::keys::KeyCatalog;
use crate::stream::PayloadInfo;
pub use crate::stream::PayloadStream;

/// Error while accessing a pak.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("packlist.dat: {0}")]
    Packlist(String),
    #[error("Pak {pack}: {msg}")]
    Pak { pack: String, msg: String },
    #[error("file not found: {0}")]
    NotFound(String),
    #[error("decoding failed: {0}")]
    Decode(String),
}

pub type Result<T> = std::result::Result<T, Error>;

const FLAG_COMPRESSION_MASK: u64 = 0x3c;
const FLAG_PUBLIC: u64 = 0x2_0000_0000_0000;
const FLAG_FORCE_NO_CRYPT: u64 = 0x4_0000_0000_0000;

/// Entry in the file directory of a pak (file descriptor).
#[derive(Debug, Clone)]
pub struct FileDesc {
    /// Full path inside the pak, e.g. `Stadium\Media\Texture\…`.
    pub path: String,
    pub folder_index: u32,
    pub name: String,
    pub uncompressed_size: u32,
    pub compressed_size: u32,
    pub offset_rel: u32,
    pub class_id: u32,
    pub flags: u64,
}

impl FileDesc {
    pub fn is_compressed(&self) -> bool {
        self.flags & FLAG_COMPRESSION_MASK != 0
    }
    pub fn is_encrypted(&self) -> bool {
        self.flags & (FLAG_PUBLIC | FLAG_FORCE_NO_CRYPT) == 0
    }
    /// Bytes stored in the pak (packed or not).
    pub fn packed_size(&self) -> u32 {
        if self.is_compressed() {
            self.compressed_size
        } else {
            self.uncompressed_size
        }
    }
}

/// Folder in the pak directory.
#[derive(Debug, Clone)]
pub struct FolderDesc {
    pub parent: u32,
    pub name: String,
}

/// An opened pak.
pub struct Pack {
    name: String,
    bytes: Mmap,
    cipher: Blowfish,
    data_start: u32,
    pub folders: Vec<FolderDesc>,
    pub files: Vec<FileDesc>,
    by_lower: HashMap<String, usize>,
    /// Populated only if two files in the same pack share a lowercase path.
    by_exact: HashMap<String, usize>,
}

impl std::fmt::Debug for Pack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pack")
            .field("name", &self.name)
            .field("files", &self.files.len())
            .finish()
    }
}

struct HeaderReader<'a> {
    r: CbcReader<'a>,
    plain: Vec<u8>,
}

impl HeaderReader<'_> {
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        let start = self.plain.len();
        self.plain.resize(start + n, 0);
        if !self.r.read(&mut self.plain[start..]) {
            return None;
        }
        Some(&self.plain[start..])
    }
    fn u32(&mut self) -> Option<u32> {
        self.bytes(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }
    fn u64(&mut self) -> Option<u64> {
        self.bytes(8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    }
    fn string(&mut self) -> Option<String> {
        let n = self.u32()?;
        if n > 0xffff {
            return None;
        }
        self.bytes(n as usize)
            .map(|b| String::from_utf8_lossy(b).into_owned())
    }
}

impl Pack {
    /// Opens a pak (header load from memory).
    pub fn open(path: &Path, catalog: &KeyCatalog) -> Result<Self> {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let err = |msg: &str| Error::Pak {
            pack: stem.clone(),
            msg: msg.to_string(),
        };
        let file = File::open(path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
        // SAFETY: the paks are only read; the game is not running (see repo rules),
        // so the file is not modified during the lifetime of the mapping.
        let bytes = unsafe { Mmap::map(&file) }.map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if bytes.len() < 20 || &bytes[..8] != b"NadeoPak" || bytes[8..12] != 3u32.to_le_bytes() {
            return Err(err("not a NadeoPak v3"));
        }
        let entry = catalog
            .find(&stem)
            .ok_or_else(|| err("no key in packlist.dat"))?;
        let key = PakKey::from_key_string(&entry.key_string);
        let cipher = Blowfish::new_from_slice(&key.0).map_err(|_| err("invalid key"))?;
        let mut name = entry.name.clone();
        if let Some(first) = name.get_mut(..1) {
            first.make_ascii_uppercase();
        }

        let mut h = HeaderReader {
            r: CbcReader::with_cipher(&bytes, 20, cipher.clone()).ok_or_else(|| err("header too short"))?,
            plain: Vec::new(),
        };
        let trunc = || err("header truncated");
        h.bytes(16).ok_or_else(trunc)?;
        h.u32().ok_or_else(trunc)?;
        let data_start = h.u32().ok_or_else(trunc)?;
        if (data_start as usize) > bytes.len() || data_start < 20 {
            return Err(err("invalid data start"));
        }
        h.plain.reserve((data_start as usize - 20).saturating_sub(h.plain.len()));
        h.u32().ok_or_else(trunc)?;
        h.u32().ok_or_else(trunc)?;
        h.bytes(16).ok_or_else(trunc)?;
        h.u32().ok_or_else(trunc)?;
        let folder_count = h.u32().ok_or_else(trunc)?;
        if folder_count > 4096 {
            return Err(err("too many folders"));
        }
        let mut folders = Vec::with_capacity(folder_count as usize);
        for i in 0..folder_count {
            let parent = h.u32().ok_or_else(trunc)?;
            let fname = h.string().ok_or_else(trunc)?;
            if parent != u32::MAX && (parent >= folder_count || parent == i) {
                return Err(err("invalid parent folder"));
            }
            folders.push(FolderDesc {
                parent,
                name: fname,
            });
        }
        // Format quirk: four characters of the third folder name enter the page
        // feedback as UTF-16.
        if folders.len() > 2 && folders[2].name.len() > 4 {
            let n = folders[2].name.as_bytes();
            let mut utf16 = [0u8; 8];
            for i in 0..4 {
                utf16[i * 2] = n[i + 2];
            }
            h.r.mix_feedback(&utf16[..4]);
        }
        let file_count = h.u32().ok_or_else(trunc)?;
        if file_count > 200_000 {
            return Err(err("too many files"));
        }
        let mut files = Vec::with_capacity(file_count as usize);
        for _ in 0..file_count {
            let folder_index = h.u32().ok_or_else(trunc)?;
            let fname = h.string().ok_or_else(trunc)?;
            h.u32().ok_or_else(trunc)?;
            let uncompressed_size = h.u32().ok_or_else(trunc)?;
            let compressed_size = h.u32().ok_or_else(trunc)?;
            let offset_rel = h.u32().ok_or_else(trunc)?;
            let class_id = h.u32().ok_or_else(trunc)?;
            let flags = h.u64().ok_or_else(trunc)?;
            if folder_index != u32::MAX && folder_index >= folder_count {
                return Err(err("invalid folder index"));
            }
            files.push(FileDesc {
                path: String::new(),
                folder_index,
                name: fname,
                uncompressed_size,
                compressed_size,
                offset_rel,
                class_id,
                flags,
            });
        }
        let plain_len = h.plain.len();
        if (data_start as usize) > bytes.len()
            || data_start < 20
            || plain_len > data_start as usize - 20
            || plain_len < 16
        {
            return Err(err("invalid data start"));
        }
        let mut plain = h.plain;
        let expected: [u8; 16] = plain[..16].try_into().unwrap();
        plain[..16].fill(0);
        if md5_bytes(&plain) != expected {
            return Err(err("header MD5 mismatch (wrong key?)"));
        }

        let folder_paths = build_folder_paths(&folders);
        let mut by_lower: HashMap<String, usize> = HashMap::with_capacity(files.len());
        let mut by_exact: HashMap<String, usize> = HashMap::new();
        for i in 0..files.len() {
            let folder_index = files[i].folder_index;
            let mut p = if folder_index == u32::MAX {
                String::new()
            } else {
                folder_paths[folder_index as usize].clone()
            };
            p.push_str(&files[i].name);
            let lower = p.to_ascii_lowercase();
            files[i].path = p;
            if let Some(&prev) = by_lower.get(&lower) {
                by_exact.entry(files[prev].path.clone()).or_insert(prev);
                by_exact.entry(files[i].path.clone()).or_insert(i);
            } else {
                by_lower.insert(lower, i);
            }
        }
        Ok(Pack {
            name,
            bytes,
            cipher,
            data_start,
            folders,
            files,
            by_lower,
            by_exact,
        })
    }

    /// Name of the pak, e.g. `Stadium`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Index of a file by exact path, otherwise case-insensitive.
    pub fn find_exact(&self, path: &str) -> Option<usize> {
        if !self.by_exact.is_empty()
            && let Some(&i) = self.by_exact.get(path)
        {
            return Some(i);
        }
        with_ascii_lower(path, |lower| self.by_lower.get(lower).copied())
    }

    fn find_exact_lower(&self, path: &str, lower: &str) -> Option<usize> {
        if !self.by_exact.is_empty()
            && let Some(&i) = self.by_exact.get(path)
        {
            return Some(i);
        }
        self.by_lower.get(lower).copied()
    }

    /// Plain path first, then hashed path.
    pub fn find(&self, path: &str) -> Option<usize> {
        self.find_exact(path)
            .or_else(|| paths::hash_candidates(path).find_map(|h| self.find_exact(&h)))
    }

    fn payload_range(&self, f: &FileDesc) -> Result<(usize, usize)> {
        let off = self.data_start as usize + f.offset_rel as usize;
        let n = f.packed_size() as usize;
        let total = if f.is_encrypted() {
            8 + n.div_ceil(8) * 8
        } else {
            n
        };
        if off + total > self.bytes.len() {
            return Err(Error::Pak {
                pack: self.name.clone(),
                msg: format!("{}: payload outside the file", f.path),
            });
        }
        Ok((off, total))
    }

    /// Reads a file without feedback.
    pub fn read_index(&self, index: usize) -> Result<Vec<u8>> {
        trace::pak(&self.name, &self.files[index].path);
        self.read_index_raw(index)
    }

    fn read_index_raw(&self, index: usize) -> Result<Vec<u8>> {
        let f = &self.files[index];
        let (off, total) = self.payload_range(f)?;
        let n = f.packed_size() as usize;
        let packed: Vec<u8> = if f.is_encrypted() {
            let mut r = CbcReader::with_cipher(&self.bytes[off..off + total], 8, self.cipher.clone())
                .ok_or_else(|| Error::Decode(format!("{}: too short", f.path)))?;
            let mut v = vec![0u8; n];
            if !r.read(&mut v) {
                return Err(Error::Decode(format!("{}: ciphertext too short", f.path)));
            }
            v
        } else {
            self.bytes[off..off + n].to_vec()
        };
        if !f.is_compressed() {
            return Ok(packed);
        }
        let mut out = Vec::with_capacity(f.uncompressed_size as usize);
        flate2::read::ZlibDecoder::new(&packed[..])
            .read_to_end(&mut out)
            .map_err(|e| Error::Decode(format!("{}: zlib: {e}", f.path)))?;
        if out.len() != f.uncompressed_size as usize {
            return Err(Error::Decode(format!(
                "{}: unpacked size {} instead of {}",
                f.path,
                out.len(),
                f.uncompressed_size
            )));
        }
        Ok(out)
    }

    /// Opens a file as a stream that accepts feedback from a parser.
    pub fn open_stream_index(&self, index: usize) -> Result<PayloadStream<'_>> {
        let f = &self.files[index];
        let tag = trace::enabled().then(|| Box::new((self.name.clone(), f.path.clone())));
        if !f.is_encrypted() {
            let mut st = PayloadStream::decoded(self.read_index_raw(index)?);
            st.trace = tag;
            return Ok(st);
        }
        let (off, total) = self.payload_range(f)?;
        let r = CbcReader::with_cipher(&self.bytes[off..off + total], 8, self.cipher.clone())
            .ok_or_else(|| Error::Decode(format!("{}: too short", f.path)))?;
        let mut st = PayloadStream::encrypted(
            PayloadInfo {
                compressed: f.is_compressed(),
                compressed_size: f.compressed_size,
                uncompressed_size: f.uncompressed_size,
                defer_feedback: f.class_id == classes::ids::CSCENE_VEHICLE_TUNINGS,
            },
            r,
        );
        st.trace = tag;
        Ok(st)
    }
}

fn with_ascii_lower<R>(s: &str, f: impl FnOnce(&str) -> R) -> R {
    if s.is_ascii() && s.len() <= 256 {
        let mut buf = [0u8; 256];
        for (dst, &b) in buf.iter_mut().zip(s.as_bytes()) {
            *dst = b.to_ascii_lowercase();
        }
        // SAFETY: ASCII bytes stay valid UTF-8 after ASCII lowercasing.
        let lower = unsafe { std::str::from_utf8_unchecked(&buf[..s.len()]) };
        f(lower)
    } else {
        f(&s.to_ascii_lowercase())
    }
}

fn build_folder_paths(folders: &[FolderDesc]) -> Vec<String> {
    let mut out: Vec<Option<String>> = vec![None; folders.len()];
    fn resolve(
        i: usize,
        folders: &[FolderDesc],
        out: &mut Vec<Option<String>>,
        depth: u32,
    ) -> String {
        if let Some(p) = &out[i] {
            return p.clone();
        }
        let f = &folders[i];
        let mut p = if f.parent == u32::MAX || depth > 64 {
            String::new()
        } else {
            resolve(f.parent as usize, folders, out, depth + 1)
        };
        p.push_str(&f.name);
        out[i] = Some(p.clone());
        p
    }
    (0..folders.len())
        .map(|i| resolve(i, folders, &mut out, 0))
        .collect()
}

/// Reference to a file in a particular pak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileRef {
    pub pack: usize,
    pub index: usize,
}

/// List entry for [`PackSet::list`].
#[derive(Debug, Clone)]
pub struct FileEntry<'a> {
    pub pack: &'a str,
    pub path: &'a str,
    pub class_id: u32,
    pub size: u32,
    pub desc: &'a FileDesc,
    pub file_ref: FileRef,
}

/// Location of a file: in a pak or loose in the `GameData` folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Located {
    Pak(FileRef),
    Loose(PathBuf),
}

/// All paks of a game folder, plus optionally the `GameData` folder with loose files.
///
/// The game keeps most image files (DDS/TGA) outside the paks, loose
/// under `GameData\<environment>\Media\Texture\Image\...`. References from pak files point
/// there with their plain path.
#[derive(Debug)]
pub struct PackSet {
    packs: Vec<Pack>,
    dir: PathBuf,
    game_data: Option<PathBuf>,
}

fn load_timing_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TMF_LOAD_TIMING").is_some_and(|v| !v.is_empty() && v != "0"))
}

impl PackSet {
    /// Opens all `*.pak` in `packs_dir` with the keys from `packlist.dat`.
    /// Paks without a key or with a read error cause an error.
    pub fn open(packs_dir: impl AsRef<Path>) -> Result<Self> {
        let t0 = std::time::Instant::now();
        let dir = packs_dir.as_ref().to_path_buf();
        let list_path = tmf_paths::child_ci(&dir, "packlist.dat");
        let list = std::fs::read(&list_path).map_err(|source| Error::Io {
            path: list_path.clone(),
            source,
        })?;
        let catalog = KeyCatalog::parse(&list)?;
        let t_list = t0.elapsed();
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|source| Error::Io {
                path: dir.clone(),
                source,
            })?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("pak"))
            })
            .collect();
        paths.sort();
        let t_packs0 = std::time::Instant::now();
        let packs = std::thread::scope(|s| {
            let handles: Vec<_> = paths
                .iter()
                .map(|p| s.spawn(|| Pack::open(p, &catalog)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err(Error::Packlist("pack thread crashed".into()))))
                .collect::<Result<Vec<_>>>()
        })?;
        let t_packs = t_packs0.elapsed();
        let game_data = dir
            .parent()
            .map(|p| tmf_paths::child_ci(p, "GameData"))
            .filter(|p| p.is_dir());
        if load_timing_enabled() {
            let files: usize = packs.iter().map(|p| p.files.len()).sum();
            println!(
                "[load-timing] PackSet::open: {:.1} ms ({} packs, {} files; packlist {:.1} ms, packs {:.1} ms)",
                t0.elapsed().as_secs_f64() * 1e3,
                packs.len(),
                files,
                t_list.as_secs_f64() * 1e3,
                t_packs.as_secs_f64() * 1e3,
            );
        }
        Ok(Self {
            packs,
            dir,
            game_data,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Folder with loose game files (default: `<Packs>\..\GameData`, if present).
    pub fn game_data(&self) -> Option<&Path> {
        self.game_data.as_deref()
    }

    pub fn set_game_data(&mut self, dir: Option<PathBuf>) {
        self.game_data = dir;
    }

    /// Loose file under `GameData` for a plain path (relative paths without `..` only).
    /// Case-insensitive (on Linux/macOS the game paths are written in mixed case).
    pub fn loose_file(&self, path: &str) -> Option<PathBuf> {
        let p = self.loose_path(path).filter(|p| p.is_file())?;
        trace::loose(&p);
        Some(p)
    }

    /// Like [`PackSet::loose_file`], but for a folder under `GameData`.
    pub fn loose_dir(&self, path: &str) -> Option<PathBuf> {
        self.loose_path(path).filter(|p| p.is_dir())
    }

    fn loose_path(&self, path: &str) -> Option<PathBuf> {
        tmf_paths::resolve_ci(self.game_data.as_ref()?, path)
    }

    /// Looks in the paks first ([`PackSet::resolve`]), then loose under `GameData`.
    pub fn locate(&self, path: &str) -> Option<Located> {
        self.resolve(path)
            .map(Located::Pak)
            .or_else(|| self.loose_file(path).map(Located::Loose))
    }

    /// Reads a located file (pak: without feedback).
    pub fn read_located(&self, loc: &Located) -> Result<Vec<u8>> {
        match loc {
            Located::Pak(r) => self.read_ref(*r),
            Located::Loose(p) => std::fs::read(p).map_err(|source| Error::Io {
                path: p.clone(),
                source,
            }),
        }
    }

    pub fn packs(&self) -> &[Pack] {
        &self.packs
    }

    pub fn pack(&self, name: &str) -> Option<&Pack> {
        self.packs
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// All files of all paks.
    pub fn list(&self) -> Vec<FileEntry<'_>> {
        self.packs
            .iter()
            .enumerate()
            .flat_map(|(pi, p)| {
                p.files.iter().enumerate().map(move |(fi, f)| FileEntry {
                    pack: &p.name,
                    path: &f.path,
                    class_id: f.class_id,
                    size: f.uncompressed_size,
                    desc: f,
                    file_ref: FileRef {
                        pack: pi,
                        index: fi,
                    },
                })
            })
            .collect()
    }

    /// All files of a class.
    pub fn find_by_class(&self, class_id: u32) -> Vec<FileEntry<'_>> {
        self.list()
            .into_iter()
            .filter(|e| e.class_id == class_id)
            .collect()
    }

    /// Looks up a file. `path` is a path in the pak (plain or hashed); optionally with the
    /// pak prefix `Stadium:`. Without a prefix all paks are searched, exact first, then hashed
    /// ([`paths::hash_candidates`]).
    pub fn resolve(&self, path: &str) -> Option<FileRef> {
        if let Some((pack, rest)) = path.split_once(':')
            && let Some(pi) = self
                .packs
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(pack))
        {
            return self.packs[pi]
                .find(rest)
                .map(|index| FileRef { pack: pi, index });
        }
        with_ascii_lower(path, |lower| {
            for (pi, p) in self.packs.iter().enumerate() {
                if let Some(index) = p.find_exact_lower(path, lower) {
                    return Some(FileRef { pack: pi, index });
                }
            }
            None
        })
        .or_else(|| {
            for hashed in paths::hash_candidates(path) {
                if let Some(found) = with_ascii_lower(&hashed, |lower| {
                    for (pi, p) in self.packs.iter().enumerate() {
                        if let Some(index) = p.find_exact_lower(&hashed, lower) {
                            return Some(FileRef { pack: pi, index });
                        }
                    }
                    None
                }) {
                    return Some(found);
                }
            }
            None
        })
    }

    pub fn desc(&self, r: FileRef) -> &FileDesc {
        &self.packs[r.pack].files[r.index]
    }

    pub fn pack_of(&self, r: FileRef) -> &Pack {
        &self.packs[r.pack]
    }

    /// Reads a file (decrypted, unpacked) without parser feedback. Looks in the paks first,
    /// then loose under `GameData`.
    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        let loc = self
            .locate(path)
            .ok_or_else(|| Error::NotFound(path.to_string()))?;
        self.read_located(&loc)
    }

    pub fn read_ref(&self, r: FileRef) -> Result<Vec<u8>> {
        self.packs[r.pack].read_index(r.index)
    }

    /// Opens a file as a stream with feedback (for encrypted GBX files).
    pub fn open_stream(&self, path: &str) -> Result<PayloadStream<'_>> {
        let r = self
            .resolve(path)
            .ok_or_else(|| Error::NotFound(path.to_string()))?;
        self.open_stream_ref(r)
    }

    pub fn open_stream_ref(&self, r: FileRef) -> Result<PayloadStream<'_>> {
        self.packs[r.pack].open_stream_index(r.index)
    }
}

/// Windows install folder of TMUF; only a fallback for old callers.
#[deprecated(note = "use tmf_paths::find_packs, which also honours TMF_PACKS, paths.toml and Wine/Steam installs")]
pub const DEFAULT_PACKS_DIR: &str = r"C:\Program Files (x86)\TmUnitedForever\Packs";

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the real game data; folder from `TMF_PACKS_DIR`, else `tmf_paths::find_packs`.
    #[test]
    #[ignore = "needs game data"]
    fn open_installed_packs() {
        let dir = std::env::var_os("TMF_PACKS_DIR")
            .map(std::path::PathBuf::from)
            .or_else(|| tmf_paths::find_packs(None))
            .expect("packs folder not found (set TMF_PACKS_DIR or TMF_PACKS)");
        let set = PackSet::open(dir).unwrap();
        assert!(set.packs().len() >= 2);
        assert!(set.list().len() > 1000);
        for p in set.packs() {
            for (fi, f) in p.files.iter().enumerate() {
                assert_eq!(p.find_exact(&f.path), Some(fi), "exact {}", f.path);
                let upper = f.path.to_ascii_uppercase();
                // Unless another entry in the same pack shares the lowercase path with exact uppercase,
                // case-insensitive lookup must match.
                if p.by_exact.is_empty() || !p.by_exact.contains_key(&upper) {
                    assert_eq!(p.find_exact(&upper), Some(fi), "upper {upper}");
                }
            }
        }
    }
}
