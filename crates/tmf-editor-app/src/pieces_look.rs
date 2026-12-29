//! The textures of own blocks for the renderer, over those of the game.

use std::sync::Arc;

use tmf_render::{MaterialDesc, TextureError, TextureImage, TextureSource};
use tmf_track3d::model::Alpha;
use tmf_track3d::pieces::build;

/// Shader flags the renderer reads the class from: alpha used, alpha blended.
const FLAG_ALPHA: u32 = 0x80;
const FLAG_BLENDED: u32 = 0x100;

/// `inner` with the materials and images of own blocks; asks `inner` for every other path.
pub struct PieceTextures(pub Arc<dyn TextureSource>);

impl TextureSource for PieceTextures {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        match build::texture(path) {
            None => crate::models::texture(path).map_or_else(|| self.0.load(path), Ok),
            Some(Ok((width, height, pixels))) => Ok(TextureImage { format: tmf_render::TexFormat::Rgba8, width, height, mips: vec![pixels], cube: false }),
            Some(Err(e)) => Err(TextureError::Failed(e)),
        }
    }

    fn describe_material(&self, source_path: &str) -> Option<MaterialDesc> {
        let Some(m) = build::material(source_path) else { return self.0.describe_material(source_path) };
        let shader_flags = match m.alpha {
            Alpha::Opaque => 0,
            Alpha::Mask => FLAG_ALPHA,
            Alpha::Blend => FLAG_ALPHA | FLAG_BLENDED,
        };
        Some(MaterialDesc { shader: "own-block".into(), shader_flags, blend: 0x01, ..Default::default() })
    }

    fn for_mood(&self, mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
        self.0.for_mood(mood).map(|t| Arc::new(PieceTextures(t)) as Arc<dyn TextureSource>)
    }

    fn headlight(&self, environment: &str) -> Option<tmf_render::Headlight> {
        self.0.headlight(environment)
    }

    fn car_lamps(&self, environment: &str) -> Vec<tmf_render::CarLamp> {
        self.0.car_lamps(environment)
    }

    fn clouds(&self, environment: &str) -> Option<tmf_render::clouds::CloudData> {
        self.0.clouds(environment)
    }

    fn prelight(&self, environment: &str) -> Option<[f32; 2]> {
        self.0.prelight(environment)
    }

    fn tween_tracks(&self, material_path: &str) -> Vec<tmf_render::TweenTrack> {
        self.0.tween_tracks(material_path)
    }

    fn linked_model(&self, solid_path: &str, block_name: &str) -> Option<Arc<tmf_render::linked::LinkedModel>> {
        self.0.linked_model(solid_path, block_name)
    }

    fn solid_lights(&self, solid_path: &str) -> Option<Arc<tmf_render::blocklight::SolidLights>> {
        self.0.solid_lights(solid_path)
    }

    fn video(&self, path: &str) -> Option<Vec<u8>> {
        self.0.video(path)
    }
}
