//! The other grounds of a track on open ground, over the textures of the game: whatever the game draws as lawn gets the
//! two pictures of `tmf_track3d::grounds`, and no blades grow on it.

use std::sync::Arc;

use tmf_render::{MaterialDesc, TextureError, TextureImage, TextureSource};
use tmf_scene::Ground;
use tmf_track3d::grounds::{self, Layer};

/// `inner` as it is on grass.
pub fn lay(inner: Arc<dyn TextureSource>, ground: Ground) -> Arc<dyn TextureSource> {
    if grounds::widths(ground).is_none() { inner } else { Arc::new(GroundTextures { inner, ground }) }
}

struct GroundTextures {
    inner: Arc<dyn TextureSource>,
    ground: Ground,
}

/// The renderer's lawn: `Grass PC3` and its relatives, laid by position.
fn lawn(d: &MaterialDesc) -> bool {
    d.shader.rsplit(['\\', '/']).next().unwrap_or("").contains("Grass") && d.bitmap("Blend1").is_some() && !d.pos_scale.is_empty()
}

impl TextureSource for GroundTextures {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        match grounds::picture(path) {
            None => self.inner.load(path),
            Some(Ok((width, height, pixels))) => Ok(TextureImage { format: tmf_render::TexFormat::Rgba8, width, height, mips: vec![pixels], cube: false }),
            Some(Err(e)) => Err(TextureError::Failed(e)),
        }
    }

    fn describe_material(&self, source_path: &str) -> Option<MaterialDesc> {
        let d = self.inner.describe_material(source_path)?;
        if d.fence() {
            return Some(MaterialDesc { shader: "Invisible.Shader.Gbx".into(), ..Default::default() });
        }
        let Some(widths) = grounds::widths(self.ground).filter(|_| lawn(&d)) else { return Some(d) };
        let layers = [("Blend1", Layer::Near), ("Blend2", Layer::Far), ("BlendI", Layer::Mix)];
        Some(MaterialDesc {
            bitmaps: layers.map(|(role, l)| (role.to_string(), grounds::path(self.ground, l))).to_vec(),
            own_bitmaps: layers.len(),
            model: String::new(),
            shader: "PDiff PDiff PA".into(),
            pos_scale: layers.into_iter().zip(widths).map(|((role, _), w)| (role.to_string(), [1.0 / w, -1.0 / w])).collect(),
            uv_transforms: Vec::new(),
            uv_anims: Vec::new(),
            shader_fresnel: None,
            lod_bias: 0.0,
            tex_address: 0,
            ..d
        })
    }

    fn for_mood(&self, mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
        self.inner.for_mood(mood).map(|t| lay(t, self.ground))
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

    fn video(&self, path: &str) -> Option<Vec<u8>> {
        self.inner.video(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Game;
    impl TextureSource for Game {
        fn load(&self, p: &str) -> Result<TextureImage, TextureError> {
            Err(TextureError::NoImage(p.into()))
        }

        fn describe_material(&self, path: &str) -> Option<MaterialDesc> {
            let shader = path.strip_suffix(".Material.Gbx")?;
            let bitmaps = vec![("Blend1".to_string(), "game.dds".to_string())];
            Some(MaterialDesc { shader: shader.into(), bitmaps, own_bitmaps: 1, pos_scale: vec![("Blend1".into(), [0.1, -0.1])], lightmap_set: Some(0), ..Default::default() })
        }
    }

    #[test]
    fn only_the_lawn_and_its_blades_change() {
        let game: Arc<dyn TextureSource> = Arc::new(Game);
        let same = lay(game.clone(), Ground::Grass);
        assert!(Arc::ptr_eq(&same, &game), "on grass nothing stands between the game and the picture");
        for g in Ground::ALL.into_iter().skip(1) {
            let t = lay(game.clone(), g);
            let d = t.describe_material("Grass PC3.Material.Gbx").unwrap();
            assert_eq!((d.pos_scale.len(), d.lightmap_set), (3, Some(0)));
            for role in ["Blend1", "Blend2", "BlendI"] {
                let i = t.load(d.bitmap(role).unwrap()).unwrap();
                assert!(i.width.is_power_of_two() && i.width == i.height && i.mips[0].len() == (i.width * i.height * 4) as usize, "{g:?} {role}");
            }
            let m = tmf_scene::Material { source_path: "VDep Fence PC3.Material.Gbx".into(), ..Default::default() };
            assert_eq!(tmf_render::material_setup(&*t, &m).0, None, "no blades");
            for other in ["TDiff_Spec_Nrm TOcc CSpecSoft PC3", "PDiff PDiff PA PX2"] {
                let path = format!("{other}.Material.Gbx");
                assert_eq!(t.describe_material(&path), game.describe_material(&path));
            }
            assert!(t.load("game.dds").is_err());
        }
    }
}
