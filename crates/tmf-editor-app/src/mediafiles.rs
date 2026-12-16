//! Texture source of the editor: the game's packs, and for paths the packs do not hold the files a clip names
//! (image blocks, `MediaTracker\Images\...`) from the user and game folders ([`tmf_media::files`]).

use std::path::PathBuf;
use std::sync::Arc;

use tmf_render::{TextureError, TextureImage, TextureSource};

pub struct WithMediaFiles {
    inner: Arc<dyn TextureSource>,
    roots: Arc<Vec<PathBuf>>,
}

impl WithMediaFiles {
    pub fn new(inner: Arc<dyn TextureSource>, roots: Vec<PathBuf>) -> Self {
        WithMediaFiles { inner, roots: Arc::new(roots) }
    }

    fn file(&self, path: &str) -> Option<Result<TextureImage, TextureError>> {
        let at = tmf_media::files::locate(path, &self.roots)?;
        let bytes = match std::fs::read(&at) {
            Ok(b) => b,
            Err(e) => return Some(Err(TextureError::Failed(format!("{}: {e}", at.display())))),
        };
        Some(
            tmf_gbx::image::decode_image(&bytes)
                .map(tmf_render::pak::convert)
                .map_err(|e| TextureError::Failed(format!("{}: {e}", at.display()))),
        )
    }
}

impl TextureSource for WithMediaFiles {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        match self.inner.load(path) {
            Ok(i) => Ok(i),
            Err(e) => self.file(path).unwrap_or(Err(e)),
        }
    }

    fn describe_material(&self, source_path: &str) -> Option<tmf_render::MaterialDesc> {
        self.inner.describe_material(source_path)
    }

    fn for_mood(&self, mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
        let inner = self.inner.for_mood(mood)?;
        Some(Arc::new(WithMediaFiles { inner, roots: self.roots.clone() }))
    }

    fn headlight(&self, environment: &str) -> Option<tmf_render::Headlight> {
        self.inner.headlight(environment)
    }

    fn car_lamps(&self, environment: &str) -> Vec<tmf_render::CarLamp> {
        self.inner.car_lamps(environment)
    }

    fn clouds(&self, environment: &str) -> Option<tmf_render::clouds::CloudData> {
        self.inner.clouds(environment)
    }

    fn prelight(&self, environment: &str) -> Option<[f32; 2]> {
        self.inner.prelight(environment)
    }

    fn tween_tracks(&self, material_path: &str) -> Vec<tmf_render::TweenTrack> {
        self.inner.tween_tracks(material_path)
    }

    fn linked_model(&self, solid_path: &str, block_name: &str) -> Option<Arc<tmf_render::linked::LinkedModel>> {
        self.inner.linked_model(solid_path, block_name)
    }

    fn solid_lights(&self, solid_path: &str) -> Option<Arc<tmf_render::blocklight::SolidLights>> {
        self.inner.solid_lights(solid_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_images_come_from_the_folders_when_the_packs_lack_them() {
        let dir = std::env::temp_dir().join(format!("tmf-editor-mediafiles-{}", std::process::id()));
        let images = dir.join("MediaTracker").join("Images");
        std::fs::create_dir_all(&images).unwrap();
        let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 128]));
        img.save(images.join("pic.png")).unwrap();
        let src = WithMediaFiles::new(Arc::new(tmf_render::NoTextures), vec![dir.clone()]);
        let t = src.load("MediaTracker\\Images\\pic.png").expect("loaded from the folder");
        assert_eq!((t.width, t.height, t.format), (3, 2, tmf_render::TexFormat::Rgba8));
        assert_eq!(&t.mips[0][..4], &[10, 20, 30, 128]);
        assert!(matches!(src.load("MediaTracker\\Images\\missing.png"), Err(TextureError::NoImage(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
