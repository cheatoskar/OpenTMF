//! Graphics quality presets ("Optik-Stufen") mapped onto `tmf_ui::settings::Graphics`.

use tmf_ui::settings::{Graphics, LightmapQuality, Quality, TextureDetail};

use crate::strings::graphics as S;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpticPreset {
    Low,
    Medium,
    High,
    Maximum,
    Custom,
}

impl OpticPreset {
    pub const SELECTABLE: [OpticPreset; 4] = [
        OpticPreset::Low,
        OpticPreset::Medium,
        OpticPreset::High,
        OpticPreset::Maximum,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OpticPreset::Low => S::PRESET_LOW(),
            OpticPreset::Medium => S::PRESET_MEDIUM(),
            OpticPreset::High => S::PRESET_HIGH(),
            OpticPreset::Maximum => S::PRESET_MAX(),
            OpticPreset::Custom => S::PRESET_CUSTOM(),
        }
    }
}

pub fn apply(g: &mut Graphics, preset: OpticPreset) {
    match preset {
        OpticPreset::Low => {
            g.msaa = 1;
            g.anisotropy = 2;
            g.shadows = Quality::Off;
            g.detail = Quality::Low;
            g.shader_quality = Quality::Low;
            g.texture_detail = TextureDetail::Quarter;
            g.car_particles = Quality::Off;
            g.post_fx = false;
            g.improved_look = false;
            g.force_bloom = false;
            g.dynamic_colors = false;
            g.motion_blur = false;
            g.water_geometry = false;
            g.stadium_water_geometry = false;
            g.high_quality_trees = false;
            g.lightmap_quality = LightmapQuality::K2;
        }
        OpticPreset::Medium => {
            g.msaa = 2;
            g.anisotropy = 4;
            g.shadows = Quality::Medium;
            g.detail = Quality::Medium;
            g.shader_quality = Quality::Medium;
            g.texture_detail = TextureDetail::Half;
            g.car_particles = Quality::Medium;
            g.post_fx = false;
            g.improved_look = true;
            g.force_bloom = false;
            g.dynamic_colors = true;
            g.motion_blur = false;
            g.water_geometry = true;
            g.stadium_water_geometry = true;
            g.high_quality_trees = false;
            g.lightmap_quality = LightmapQuality::K2;
        }
        OpticPreset::High => {
            g.msaa = 4;
            g.anisotropy = 16;
            g.shadows = Quality::High;
            g.detail = Quality::High;
            g.shader_quality = Quality::High;
            g.texture_detail = TextureDetail::Full;
            g.car_particles = Quality::High;
            g.post_fx = false;
            g.improved_look = true;
            g.force_bloom = false;
            g.dynamic_colors = true;
            g.motion_blur = false;
            g.water_geometry = true;
            g.stadium_water_geometry = true;
            g.high_quality_trees = true;
            g.lightmap_quality = LightmapQuality::K2;
        }
        OpticPreset::Maximum => {
            let m = Graphics::maximum();
            g.msaa = m.msaa;
            g.anisotropy = m.anisotropy;
            g.shadows = m.shadows;
            g.detail = m.detail;
            g.shader_quality = m.shader_quality;
            g.texture_detail = m.texture_detail;
            g.car_particles = m.car_particles;
            g.post_fx = m.post_fx;
            g.improved_look = true;
            g.force_bloom = m.force_bloom;
            g.dynamic_colors = m.dynamic_colors;
            g.motion_blur = m.motion_blur;
            g.water_geometry = m.water_geometry;
            g.stadium_water_geometry = m.stadium_water_geometry;
            g.high_quality_trees = m.high_quality_trees;
            g.lightmap_quality = m.lightmap_quality;
        }
        OpticPreset::Custom => {}
    }
}

pub fn detect(g: &Graphics) -> OpticPreset {
    for p in OpticPreset::SELECTABLE {
        let mut probe = g.clone();
        apply(&mut probe, p);
        if quality_eq(g, &probe) {
            return p;
        }
    }
    OpticPreset::Custom
}

fn quality_eq(a: &Graphics, b: &Graphics) -> bool {
    a.msaa == b.msaa
        && a.anisotropy == b.anisotropy
        && a.shadows == b.shadows
        && a.detail == b.detail
        && a.shader_quality == b.shader_quality
        && a.texture_detail == b.texture_detail
        && a.car_particles == b.car_particles
        && a.post_fx == b.post_fx
        && a.improved_look == b.improved_look
        && a.force_bloom == b.force_bloom
        && a.dynamic_colors == b.dynamic_colors
        && a.motion_blur == b.motion_blur
        && a.water_geometry == b.water_geometry
        && a.stadium_water_geometry == b.stadium_water_geometry
        && a.high_quality_trees == b.high_quality_trees
        && a.lightmap_quality == b.lightmap_quality
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_roundtrip_and_custom_detection() {
        let mut g = Graphics::maximum();
        assert_eq!(detect(&g), OpticPreset::Maximum);
        for p in OpticPreset::SELECTABLE {
            apply(&mut g, p);
            assert_eq!(detect(&g), p);
        }
        g.msaa = 2;
        assert_eq!(detect(&g), OpticPreset::Custom);
    }

    #[test]
    fn improved_look_is_part_of_the_presets() {
        let mut g = Graphics::maximum();
        g.improved_look = false;
        assert_eq!(detect(&g), OpticPreset::Custom);
        apply(&mut g, OpticPreset::Maximum);
        assert!(g.improved_look);
        apply(&mut g, OpticPreset::Low);
        assert!(!g.improved_look);
        assert_eq!(detect(&g), OpticPreset::Low);
    }
}
