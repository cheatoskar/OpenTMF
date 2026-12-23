//! Preview pictures of tracks and cups. One thread reads and scales them, only for what the page shows in this frame;
//! the scaled ones stay on disk (`<cache>/thumbs`) and the last few in memory. The files come from strangers: size and
//! dimensions are checked before anything is unpacked.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{ColorImage, TextureHandle, TextureId, Ui};
use image::DynamicImage;
use sha2::{Digest, Sha256};

use crate::mods::decode_limited;

/// Shown part and largest size of a picture, 3:2.
const SIZE: [u32; 2] = [384, 256];
/// Of the picture inside a track; the game writes about 15 KB with 256 px a side.
const MAX_IN_TRACK: u32 = 1 << 20;
const MAX_TRACK_SIDE: u32 = 1024;
const MAX_FILE: u64 = 8 << 20;
const MAX_FILE_SIDE: u32 = 2048;
/// In memory; more than fit on any page.
const MAX_TEXTURES: usize = 160;
const MAX_ON_DISK: usize = 4000;
const MAX_DISK_BYTES: u64 = 48 << 20;
const MAX_CACHED: u64 = 256 << 10;
/// New files between two looks at the folder's size.
const TIDY_EVERY: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// The JPEG in a track file, stored upside down.
    Track { path: PathBuf, offset: u64, len: u32 },
    File(PathBuf),
}

impl Source {
    /// Next to the model of a 3D track.
    pub fn of_model(dir: &Path) -> Option<Source> {
        ["track.jpg", "track.png"].iter().map(|n| dir.join(n)).find(|p| p.is_file()).map(Source::File)
    }

    fn path(&self) -> &Path {
        match self {
            Source::Track { path, .. } | Source::File(path) => path,
        }
    }

    /// Changes with the file.
    fn key(&self) -> Option<String> {
        let m = std::fs::metadata(self.path()).ok()?;
        let changed = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        let at = if let Source::Track { offset, .. } = self { *offset } else { 0 };
        let sum = Sha256::digest(format!("{SIZE:?} {} {changed} {at} {}", m.len(), self.path().display()));
        Some(sum[..16].iter().map(|b| format!("{b:02x}")).collect())
    }

    fn read(&self) -> Option<DynamicImage> {
        let mut bytes = Vec::new();
        let img = match self {
            Source::Track { path, offset, len } => {
                if *len > MAX_IN_TRACK {
                    return None;
                }
                let mut f = std::fs::File::open(path).ok()?;
                f.seek(SeekFrom::Start(*offset)).ok()?;
                f.take(u64::from(*len)).read_to_end(&mut bytes).ok()?;
                decode_limited(&bytes, MAX_TRACK_SIDE)?.flipv()
            }
            Source::File(path) => {
                std::fs::File::open(path).ok()?.take(MAX_FILE + 1).read_to_end(&mut bytes).ok()?;
                if bytes.len() as u64 > MAX_FILE {
                    return None;
                }
                decode_limited(&bytes, MAX_FILE_SIDE)?
            }
        };
        Some(cut(&img))
    }
}

/// The middle of the picture in the shape of a tile, no larger than needed.
fn cut(img: &DynamicImage) -> DynamicImage {
    let (w, h) = (img.width().max(1), img.height().max(1));
    let (cw, ch) = if w * SIZE[1] > h * SIZE[0] { ((h * SIZE[0] / SIZE[1]).max(1), h) } else { (w, (w * SIZE[1] / SIZE[0]).max(1)) };
    let part = img.crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch);
    if cw > SIZE[0] { part.resize_exact(SIZE[0], SIZE[1], image::imageops::FilterType::Triangle) } else { part }
}

/// Scaled pictures on disk.
struct Cache {
    dir: PathBuf,
    written: usize,
}

impl Cache {
    fn get(&mut self, s: &Source) -> Option<DynamicImage> {
        let file = self.dir.join(format!("{}.jpg", s.key()?));
        if let Ok(f) = std::fs::File::open(&file) {
            let mut bytes = Vec::new();
            if f.take(MAX_CACHED).read_to_end(&mut bytes).is_ok()
                && let Some(img) = decode_limited(&bytes, SIZE[0])
            {
                return Some(img);
            }
        }
        let img = s.read()?;
        if self.written % TIDY_EVERY == 0 {
            tidy(&self.dir, MAX_ON_DISK, MAX_DISK_BYTES);
        }
        self.written += 1;
        // Without the cache the picture is only read again.
        let _ = store(&file, &img);
        Some(img)
    }
}

fn store(file: &Path, img: &DynamicImage) -> Result<(), Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85).encode_image(&img.to_rgb8())?;
    std::fs::create_dir_all(file.parent().ok_or("no folder")?)?;
    let new = file.with_extension("new");
    std::fs::write(&new, bytes)?;
    Ok(std::fs::rename(new, file)?)
}

/// Removes the oldest of our files until three quarters of the limits are left.
fn tidy(dir: &Path, most: usize, most_bytes: u64) {
    let ours = |p: &Path| p.extension().is_some_and(|e| e == "jpg" || e == "new") && p.file_stem().is_some_and(|s| s.len() == 32 && s.to_string_lossy().bytes().all(|b| b.is_ascii_hexdigit()));
    let mut all: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| ours(&e.path()))
        .filter_map(|e| e.metadata().ok().map(|m| (m.modified().unwrap_or(UNIX_EPOCH), m.len(), e.path())))
        .collect();
    let mut bytes: u64 = all.iter().map(|a| a.1).sum();
    if all.len() <= most && bytes <= most_bytes {
        return;
    }
    all.sort();
    let mut left = all.len();
    for (_, size, path) in all {
        if left <= most * 3 / 4 && bytes <= most_bytes / 4 * 3 {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            left -= 1;
            bytes -= size;
        }
    }
}

#[derive(Default)]
struct Wanted {
    list: Vec<Source>,
    closed: bool,
}

type Shared = Arc<(Mutex<Wanted>, Condvar)>;

fn lock(s: &Shared) -> MutexGuard<'_, Wanted> {
    s.0.lock().unwrap_or_else(|e| e.into_inner())
}

fn work(shared: &Shared, dir: Option<PathBuf>, done: &Sender<(Source, Option<ColorImage>)>) {
    let mut cache = dir.map(|dir| Cache { dir, written: 0 });
    loop {
        let next = {
            let mut w = lock(shared);
            while w.list.is_empty() && !w.closed {
                w = shared.1.wait(w).unwrap_or_else(|e| e.into_inner());
            }
            if w.closed {
                return;
            }
            w.list.remove(0)
        };
        let img = cache.as_mut().map_or_else(|| next.read(), |c| c.get(&next)).map(|i| {
            let rgba = i.to_rgba8();
            ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
        });
        if done.send((next.clone(), img)).is_err() {
            return;
        }
        // The page may have asked again meanwhile.
        lock(shared).list.retain(|s| *s != next);
    }
}

struct Known {
    /// `None`: there is no usable picture.
    texture: Option<TextureHandle>,
    used: u64,
}

pub struct Thumbs {
    shared: Shared,
    done: Receiver<(Source, Option<ColorImage>)>,
    known: HashMap<Source, Known>,
    /// Asked for in this frame and not there yet.
    missing: Vec<Source>,
    frame: u64,
}

impl Thumbs {
    /// `dir`: where scaled pictures are kept.
    pub fn new(dir: Option<PathBuf>) -> Thumbs {
        let shared = Shared::default();
        let (tx, done) = channel();
        let theirs = shared.clone();
        // Without the thread there are only plain tiles.
        let _ = std::thread::Builder::new().name("thumbs".into()).spawn(move || work(&theirs, dir, &tx));
        Thumbs { shared, done, known: HashMap::new(), missing: Vec::new(), frame: 0 }
    }

    /// The picture if it is there; if not it is loaded.
    pub fn get(&mut self, ui: &Ui, s: &Source) -> Option<TextureId> {
        if let Some(k) = self.known.get_mut(s) {
            k.used = self.frame;
            return k.texture.as_ref().map(TextureHandle::id);
        }
        if !self.missing.contains(s) {
            self.missing.push(s.clone());
        }
        ui.ctx().request_repaint_after(Duration::from_millis(30));
        None
    }

    /// Once per frame, before the page is drawn.
    pub fn begin(&mut self, ctx: &egui::Context) {
        for (s, img) in self.done.try_iter() {
            let texture = img.map(|i| ctx.load_texture("thumb", i, egui::TextureOptions::LINEAR));
            self.known.insert(s, Known { texture, used: self.frame });
        }
        let wanted: Vec<Source> = std::mem::take(&mut self.missing).into_iter().filter(|s| !self.known.contains_key(s)).collect();
        if self.known.len() > MAX_TEXTURES {
            let mut used: Vec<u64> = self.known.values().map(|k| k.used).collect();
            used.sort_unstable();
            let oldest = used[used.len() - MAX_TEXTURES].min(self.frame);
            self.known.retain(|_, k| k.used >= oldest);
        }
        self.frame += 1;
        let mut w = lock(&self.shared);
        if w.list != wanted {
            w.list = wanted;
            self.shared.1.notify_one();
        }
    }

    /// Whether the last frame lacked a picture.
    pub fn is_loading(&self) -> bool {
        !self.missing.is_empty()
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        lock(&self.shared).closed = true;
        self.shared.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("tmf-thumbs-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Red above, blue below.
    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |_, y| image::Rgb(if y < h / 2 { [220, 0, 0] } else { [0, 0, 220] }));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        out.into_inner()
    }

    fn in_track(dir: &Path, name: &str, jpeg: &[u8]) -> Source {
        let path = dir.join(name);
        std::fs::write(&path, [&b"GBX head"[..], jpeg, b"rest"].concat()).unwrap();
        Source::Track { path, offset: 8, len: jpeg.len() as u32 }
    }

    #[test]
    fn a_picture_in_a_track_is_turned_and_cut() {
        let d = Dir::new("cut");
        let img = in_track(&d.0, "a.gbx", &jpeg(256, 256)).read().unwrap().to_rgb8();
        assert_eq!((img.width(), img.height()), (256, 170));
        let (top, bottom) = (img.get_pixel(128, 5).0, img.get_pixel(128, 160).0);
        assert!(top[2] > 150 && bottom[0] > 150, "{top:?} {bottom:?}");
        std::fs::write(d.0.join("wide.jpg"), jpeg(1600, 400)).unwrap();
        let img = Source::File(d.0.join("wide.jpg")).read().unwrap();
        assert_eq!([img.width(), img.height()], SIZE);
    }

    #[test]
    fn strange_pictures_are_not_unpacked() {
        let d = Dir::new("bad");
        let good = jpeg(64, 64);
        let Source::Track { path, offset, .. } = in_track(&d.0, "a.gbx", &good) else { unreachable!() };
        for (offset, len) in [(offset, MAX_IN_TRACK + 1), (offset, u32::MAX), (offset, 0), (offset, 30), (0, 60), (1 << 40, 60)] {
            assert!(Source::Track { path: path.clone(), offset, len }.read().is_none(), "{offset} {len}");
        }
        assert!(in_track(&d.0, "large.gbx", &jpeg(MAX_TRACK_SIDE + 1, 8)).read().is_none());
        // The header claims 60000 x 60000: refused before any memory is taken for it.
        let mut huge = good.clone();
        let sof = huge.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        huge[sof + 5..sof + 9].copy_from_slice(&[0xEA, 0x60, 0xEA, 0x60]);
        assert!(in_track(&d.0, "huge.gbx", &huge).read().is_none());
        std::fs::write(d.0.join("long.jpg"), [good, vec![0; MAX_FILE as usize]].concat()).unwrap();
        assert!(Source::File(d.0.join("long.jpg")).read().is_none() && Source::File(d.0.join("none.jpg")).read().is_none());
    }

    #[test]
    fn a_scaled_picture_is_kept_until_the_file_changes() {
        let d = Dir::new("cache");
        let s = in_track(&d.0, "a.gbx", &jpeg(256, 256));
        let mut c = Cache { dir: d.0.join("thumbs"), written: 0 };
        let first = s.key().unwrap();
        assert!(c.get(&s).is_some() && c.dir.join(format!("{first}.jpg")).is_file());
        assert_eq!((c.get(&s).unwrap().height(), c.written), (170, 1));
        std::fs::write(c.dir.join(format!("{first}.jpg")), b"broken").unwrap();
        assert!(c.get(&s).is_some() && c.written == 2, "read again");
        in_track(&d.0, "a.gbx", &jpeg(300, 256));
        assert_ne!(s.key().unwrap(), first);
    }

    #[test]
    fn the_folder_stays_small_and_only_our_files_go() {
        let d = Dir::new("tidy");
        for i in 0..20 {
            std::fs::write(d.0.join(format!("{i:032x}.jpg")), [0; 100]).unwrap();
        }
        std::fs::write(d.0.join("holiday.jpg"), [0; 100]).unwrap();
        let count = || std::fs::read_dir(&d.0).unwrap().count();
        tidy(&d.0, 20, 2000);
        assert_eq!(count(), 21, "within the limits");
        tidy(&d.0, 16, 2000);
        assert_eq!(count(), 13);
        tidy(&d.0, 100, 800);
        assert_eq!(count(), 7);
        assert!(d.0.join("holiday.jpg").is_file());
    }

    #[test]
    fn only_what_is_shown_is_loaded_and_memory_is_bounded() {
        let d = Dir::new("page");
        let (good, bad) = (in_track(&d.0, "a.gbx", &jpeg(64, 64)), Source::File(d.0.join("none.png")));
        let ctx = egui::Context::default();
        let mut t = Thumbs::new(None);
        let frame = |t: &mut Thumbs, all: &[Source]| {
            t.begin(&ctx);
            let mut out = Vec::new();
            let mut full = ctx.run_ui(egui::RawInput::default(), |ui| out = all.iter().map(|s| t.get(ui, s).is_some()).collect());
            full.textures_delta.clear();
            out
        };
        let start = std::time::Instant::now();
        while { frame(&mut t, &[good.clone(), bad.clone()]); t.is_loading() } && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(frame(&mut t, &[good.clone(), bad.clone()]), [true, false]);
        assert!(!t.is_loading(), "a missing picture is not asked for again");
        t.frame = 1000;
        frame(&mut t, std::slice::from_ref(&good));
        for i in 0..MAX_TEXTURES as u64 + 40 {
            t.known.insert(Source::File(format!("{i}").into()), Known { texture: None, used: i });
        }
        frame(&mut t, std::slice::from_ref(&good));
        assert!(t.known.contains_key(&good) && t.known.len() <= MAX_TEXTURES, "the ones shown last stay");
    }
}
