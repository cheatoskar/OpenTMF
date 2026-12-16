//! CPlugBitmap -> image file -> [`Image`].
//!
//! Procedure as in ForeverValidator (`material_render_archive_decoder.cpp`, external bitmap decoding
//! and `installed_vehicle_asset_graph.cpp`, MIT): the bitmap GBX is decrypted with feedback
//! and parsed, its image chunk points to an external node whose plain path is resolved relative to
//! the bitmap and looked up in the pak (plain or hashed). Most image files are not
//! in the pak but loose under `GameData`; that is searched second.

use std::sync::OnceLock;

use tmf_pak::classes::ids;
use tmf_pak::{FileRef, Located, PackSet};

use crate::catalog::{PathCatalog, is_hashed_name};
use crate::feedback::{BitmapInfo, decode_bitmap};
use crate::gbx::read_header_and_refs;
use crate::image::{Image, decode_image};
use crate::{Error, Result};

/// Result of resolving a bitmap (without pixels).
#[derive(Debug, Clone)]
pub struct ResolvedBitmap {
    pub bitmap: FileRef,
    /// Plain path of the bitmap, if known.
    pub bitmap_plain_path: Option<String>,
    /// Image file: in the pak or loose under `GameData`.
    pub image: Located,
    /// Plain path of the image file.
    pub image_plain_path: String,
    pub render_class: Option<u32>,
    pub info: BitmapInfo,
}

/// Loads bitmaps from a [`PackSet`]. Builds the path catalog only when it is needed.
pub struct BitmapLoader<'p> {
    packs: &'p PackSet,
    catalog: OnceLock<PathCatalog>,
}

impl<'p> BitmapLoader<'p> {
    pub fn new(packs: &'p PackSet) -> Self {
        Self {
            packs,
            catalog: OnceLock::new(),
        }
    }

    /// With an already built catalog.
    pub fn with_catalog(packs: &'p PackSet, catalog: PathCatalog) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(catalog);
        Self {
            packs,
            catalog: cell,
        }
    }

    pub fn catalog(&self) -> &PathCatalog {
        self.catalog.get_or_init(|| PathCatalog::build(self.packs))
    }

    /// Resolves a bitmap: `source_path` is the path of the CPlugBitmap in the pak (hashed or
    /// plain, optionally with a `Pak:` prefix), as the physics side delivers it as `bitmap_paths`.
    pub fn resolve(&self, source_path: &str) -> Result<ResolvedBitmap> {
        let packs = self.packs;
        let bitmap = packs
            .resolve(source_path)
            .ok_or_else(|| Error::NotFound(source_path.to_string()))?;
        self.resolve_ref(bitmap, Some(source_path))
    }

    pub fn resolve_ref(
        &self,
        bitmap: FileRef,
        source_path: Option<&str>,
    ) -> Result<ResolvedBitmap> {
        let packs = self.packs;
        let desc = packs.desc(bitmap);
        if desc.class_id != ids::CPLUG_BITMAP {
            return Err(Error::NotBitmap(format!(
                "{} has class {:08x}",
                desc.path, desc.class_id
            )));
        }
        let info = decode_bitmap(packs.open_stream_ref(bitmap)?)?;
        let image_node = info
            .image_node
            .ok_or_else(|| Error::NoImage("bitmap without image reference".into()))?;
        if let Some(c) = info.inline_image_class {
            let what = if c == ids::CPLUG_FILE_GEN {
                "procedural image (CPlugFileGen)".to_string()
            } else {
                format!("inline image of class {c:08x}")
            };
            return Err(Error::NoImage(match info.render_class {
                Some(r) => format!("{what}, render target {r:08x}"),
                None => what,
            }));
        }
        let (_, refs, _) = read_header_and_refs(&info.bytes)?;
        let ext = refs.by_node(image_node).ok_or_else(|| {
            Error::NoImage(format!("node {image_node} is not an external reference"))
        })?;

        // Determine the plain path of the bitmap.
        let mut candidates: Vec<String> = Vec::new();
        if let Some(src) = source_path {
            let src = src.split_once(':').map_or(src, |(_, p)| p);
            if !src.rsplit('\\').next().is_some_and(is_hashed_name) {
                candidates.push(src.to_string());
            }
        }
        if !is_hashed_name(&desc.name) {
            candidates.push(desc.path.clone());
        }
        // Order: known plain paths, then catalog, last the hashed path itself
        // (correct if the bitmap lies directly in the hash base folder).
        let mut stage = 0;
        loop {
            for cand in &candidates {
                let Some(target) = refs.resolve(cand, ext) else {
                    continue;
                };
                let found = packs.packs()[bitmap.pack]
                    .find(&target)
                    .map(|index| {
                        Located::Pak(FileRef {
                            pack: bitmap.pack,
                            index,
                        })
                    })
                    .or_else(|| packs.locate(&target));
                if let Some(image) = found {
                    let plain = (stage < 2).then(|| cand.clone());
                    return Ok(ResolvedBitmap {
                        bitmap,
                        bitmap_plain_path: plain,
                        image,
                        image_plain_path: target,
                        render_class: info.render_class,
                        info,
                    });
                }
            }
            stage += 1;
            candidates.clear();
            match stage {
                1 => {
                    if is_hashed_name(&desc.name)
                        && let Some(p) = self.catalog().plain_path(bitmap)
                    {
                        candidates.push(p.to_string());
                    }
                }
                2 => candidates.push(desc.path.clone()),
                _ => break,
            }
        }
        Err(Error::ImageNotFound(format!(
            "{} (Bitmap {})",
            refs.declared_path(ext).unwrap_or_default(),
            desc.path
        )))
    }

    /// Loads bitmap and image.
    pub fn load(&self, source_path: &str) -> Result<Image> {
        let r = self.resolve(source_path)?;
        let bytes = self.packs.read_located(&r.image)?;
        decode_image(&bytes)
    }
}

/// Loads a bitmap without an existing loader. For many bitmaps use [`BitmapLoader`],
/// so that the path catalog is built only once.
pub fn load_bitmap(packs: &PackSet, source_path: &str) -> Result<Image> {
    BitmapLoader::new(packs).load(source_path)
}
