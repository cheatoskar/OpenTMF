//! Skin ZIP files.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::dds::{self, Compression};
use crate::{Error, Result, Rgba8};

/// Contents of a skin ZIP. Entry names keep the original spelling (`Icon.dds` vs `icon.dds`); lookups ignore case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkinZip {
    /// Level 0 of `Diffuse.dds`; the whole mip chain is rebuilt on writing.
    pub diffuse: Rgba8,
    diffuse_name: String,
    /// `Icon.dds` as stored (replaced by [`SkinZip::set_icon`]).
    icon: Option<(String, Vec<u8>)>,
    /// Every other entry in file order (`horn.wav`, ...), kept unchanged.
    pub extra: Vec<(String, Vec<u8>)>,
}

impl SkinZip {
    /// A new skin around an image (names as the game's skins).
    pub fn new(diffuse: Rgba8) -> SkinZip {
        SkinZip { diffuse, diffuse_name: "Diffuse.dds".into(), icon: None, extra: Vec::new() }
    }

    pub fn read(path: &Path) -> Result<SkinZip> {
        let f = std::fs::File::open(path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
        let mut zip = zip::ZipArchive::new(f).map_err(|e| Error::Format(format!("{}: {e}", path.display())))?;
        Self::from_entries(all_entries(&mut zip)?)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<SkinZip> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| Error::Format(e.to_string()))?;
        Self::from_entries(all_entries(&mut zip)?)
    }

    fn from_entries(entries: Vec<(String, Vec<u8>)>) -> Result<SkinZip> {
        let mut diffuse = None;
        let mut icon = None;
        let mut extra = Vec::new();
        for (name, data) in entries {
            match name.to_ascii_lowercase().as_str() {
                "diffuse.dds" if diffuse.is_none() => diffuse = Some((name, data)),
                "icon.dds" if icon.is_none() => icon = Some((name, data)),
                _ => extra.push((name, data)),
            }
        }
        let (diffuse_name, data) = diffuse.ok_or_else(|| Error::Format("no Diffuse.dds in the skin".into()))?;
        Ok(SkinZip { diffuse: dds::read(&data)?.mips.swap_remove(0), diffuse_name, icon, extra })
    }

    /// The icon as stored, decoded.
    pub fn icon(&self) -> Option<Rgba8> {
        dds::read(&self.icon.as_ref()?.1).ok().map(|d| d.mips.into_iter().next().expect("one level"))
    }

    /// Replaces the icon (128x128 DXT1 with mips as the game's icons).
    pub fn set_icon(&mut self, image: &Rgba8) {
        let small = if image.width == 128 && image.height == 128 { image.clone() } else { image.resized(128, 128) };
        let name = self.icon.as_ref().map_or("Icon.dds".to_string(), |i| i.0.clone());
        self.icon = Some((name, dds::write(&small, Compression::Dxt1)));
    }

    /// The ZIP as bytes: `Diffuse.dds` (DXT5, all mips), the icon, then the extras (Deflate).
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            let mut put = |name: &str, data: &[u8]| -> Result<()> {
                zip.start_file(name, opts).map_err(|e| Error::Io(e.to_string()))?;
                zip.write_all(data).map_err(|e| Error::Io(e.to_string()))
            };
            put(&self.diffuse_name, &dds::write(&self.diffuse, Compression::Dxt5))?;
            if let Some((name, data)) = &self.icon {
                put(name, data)?;
            }
            for (name, data) in &self.extra {
                put(name, data)?;
            }
            zip.finish().map_err(|e| Error::Io(e.to_string()))?;
        }
        Ok(out)
    }
}

/// Entry bytes; a CRC mismatch is accepted when the length is right (the zip of one skin in use has a wrong CRC on
/// `MainBodyHigh` and the original still shows the body).
pub fn read_entry<R: Read + std::io::Seek>(z: &mut zip::ZipArchive<R>, index: usize) -> std::result::Result<Vec<u8>, String> {
    let mut e = z.by_index(index).map_err(|e| e.to_string())?;
    let size = e.size() as usize;
    let mut v = Vec::with_capacity(size.min(1 << 24));
    match e.read_to_end(&mut v) {
        Ok(_) => Ok(v),
        Err(_) if v.len() == size => Ok(v),
        Err(err) => Err(format!("{}: {err}", e.name())),
    }
}

fn all_entries<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>) -> Result<Vec<(String, Vec<u8>)>> {
    let mut entries = Vec::new();
    for i in 0..zip.len() {
        let name = {
            let e = zip.by_index(i).map_err(|e| Error::Format(e.to_string()))?;
            if e.is_dir() {
                continue;
            }
            e.name().to_string()
        };
        entries.push((name, read_entry(zip, i).map_err(Error::Io)?));
    }
    Ok(entries)
}

/// `<data dir>/Skins/Vehicles`, where our own skins live.
pub fn own_skins_root() -> Option<PathBuf> {
    tmf_paths::shared_dir().map(|d| d.join("Skins").join("Vehicles"))
}

fn plain_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('.')
        && s.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.' | '(' | ')'))
}

/// Writes `<root>/<car>/<name>.zip` (temp file, then rename). Fails for names with separators or dots at the start
/// and for any resulting path that is not below `root`.
pub fn save_skin_in(root: &Path, car: &str, name: &str, skin: &SkinZip) -> Result<PathBuf> {
    if !plain_name(car) || !plain_name(name) {
        return Err(Error::Path(format!("unusable name \"{car}\" / \"{name}\"")));
    }
    let dir = root.join(car);
    let target = dir.join(format!("{name}.zip"));
    let below = target.components().all(|c| !matches!(c, Component::ParentDir)) && target.starts_with(root);
    if !below {
        return Err(Error::Path(format!("{} is not below {}", target.display(), root.display())));
    }
    std::fs::create_dir_all(&dir).map_err(|e| Error::Io(format!("{}: {e}", dir.display())))?;
    let tmp = dir.join(format!("{name}.zip.tmp"));
    std::fs::write(&tmp, skin.to_bytes()?).map_err(|e| Error::Io(format!("{}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, &target).map_err(|e| Error::Io(format!("{}: {e}", target.display())))?;
    Ok(target)
}

/// [`save_skin_in`] in our own folder ([`own_skins_root`]); never writes into the game or its user folder.
pub fn save_skin(car: &str, name: &str, skin: &SkinZip) -> Result<PathBuf> {
    let root = own_skins_root().ok_or_else(|| Error::Path("no data folder".into()))?;
    save_skin_in(&root, car, name, skin)
}
