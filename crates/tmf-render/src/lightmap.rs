//! Original lightmaps: thin adapter from [`tmf_lightmap::prepare`] to [`SceneExtras`] +
//! [`LightmapData`].

use std::path::Path;

use tmf_lightmap::prepare::{Prepared as Mapped, Report};
use tmf_lightmap::{CorpusTable, Lightmap};
use tmf_scene::{RenderScene, RenderSceneExtras};

pub use tmf_lightmap::prepare::{Fallback, MIN_COVERAGE};

use crate::renderer::{LightmapData, LightmapEncoding, SceneExtras};
use crate::texture::{TexFormat, TextureImage};

/// Day mood until the mood agent provides `MoodParams` (`(f3 - f2, f4, 0, f2)`, MoodSettings).
pub const DAY_AMBIENT_SUN: LightmapEncoding = LightmapEncoding::AmbientSun {
    amb_min: 0.5,
    amb_max: 1.1,
    dir_scale: 1.2,
};

pub struct Prepared {
    pub extras: SceneExtras,
    pub data: Result<LightmapData, Fallback>,
    pub report: Report,
}

/// Loads the cached atlas for a replay or challenge file. `game_dir` = TM install (parent of Packs).
pub fn load(map_file: &Path, game_dir: &Path) -> Result<Lightmap, Fallback> {
    tmf_lightmap::prepare::load_for_file(map_file, &tmf_lightmap::default_search_dirs(game_dir))
}

/// See [`tmf_lightmap::prepare::prepare`]; `table` (diagnostics: TSV) replaces the scene's corpus
/// data, `allow_mismatch` forces all rects into the cache grid.
pub fn prepare(
    lm: Result<Lightmap, Fallback>,
    scene: &RenderScene,
    extras: Option<&RenderSceneExtras>,
    table: Option<&CorpusTable>,
    allow_mismatch: bool,
) -> Prepared {
    let own = lm.as_ref().is_ok_and(|l| tmf_lightmap::bake::is_baked(&l.cache));
    let mut p = convert(tmf_lightmap::prepare::prepare(lm, scene, extras, table, allow_mismatch));
    if let (Ok(d), false) = (&mut p.data, own) {
        d.even_out(scene, &p.extras.mesh_uv1);
    }
    p
}

pub fn convert(p: Mapped) -> Prepared {
    let data = p.baked.map(|b| LightmapData {
        atlas: TextureImage {
            format: match b.atlas.format {
                tmf_lightmap::Format::Bc1 => TexFormat::Bc1,
                tmf_lightmap::Format::Rgba8 => TexFormat::Rgba8,
            },
            width: b.atlas.width,
            height: b.atlas.height,
            mips: b.atlas.mips,
            cube: false,
        },
        instance_rects: b.instance_rects,
        encoding: if b.amb_dir_occ {
            DAY_AMBIENT_SUN
        } else {
            // TLight: (ambient + lightmap.rgb) x occlusion + lighting map; clouds x 2 is neutral.
            LightmapEncoding::Rgb { scale: 1.0 }
        },
    });
    Prepared {
        extras: SceneExtras {
            mesh_uv1: p.mesh_uv,
        },
        data,
        report: p.report,
    }
}
