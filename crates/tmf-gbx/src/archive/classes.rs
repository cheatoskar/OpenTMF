//! Class ids, names and parents (the engine's class registry, see [`all`]) and the
//! per-class decryption feedback value.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::class_table::CLASSES;

/// Class ids used by the chunk parsers.
pub mod ids {
    pub const CMW_NOD: u32 = 0x0100_1000;
    pub const CMW_CMD: u32 = 0x0100_5000;
    pub const GX_LIGHT: u32 = 0x0400_1000;
    pub const GX_LIGHT_AMBIENT: u32 = 0x0400_5000;
    pub const GX_LIGHT_DIRECTIONAL: u32 = 0x0400_7000;
    pub const GX_LIGHT_NOT_AMBIENT: u32 = 0x0400_6000;
    pub const GX_LIGHT_POINT: u32 = 0x0400_3000;
    pub const GX_LIGHT_BALL: u32 = 0x0400_2000;
    pub const GX_LIGHT_FRUSTUM: u32 = 0x0400_a000;
    pub const GX_LIGHT_SPOT: u32 = 0x0400_b000;
    pub const CPLUG_LIGHT: u32 = 0x0901_d000;
    pub const CFUNC_KEYS: u32 = 0x0500_2000;
    pub const CFUNC_TREE: u32 = 0x0501_c000;
    pub const CFUNC_KEYS_REAL: u32 = 0x0501_a000;
    /// `CFuncPlug` in the original; kept under its old name.
    pub const CFUNC_SHADER: u32 = 0x0500_b000;
    pub const CFUNC_PLUG: u32 = 0x0500_b000;
    pub const CFUNC_TREE_ROTATE: u32 = 0x0501_e000;
    pub const CFUNC_KEYS_NATURAL: u32 = 0x0503_0000;
    pub const CFUNC_TREE_SUB_VISUAL_SEQUENCE: u32 = 0x0503_1000;
    pub const CFUNC_SHADERS: u32 = 0x0501_4000;
    pub const CFUNC_SHADER_LAYER_UV: u32 = 0x0501_5000;
    pub const CPLUG_FILE_PSH: u32 = 0x0904_5000;
    pub const CPLUG_FILE_VHLSL: u32 = 0x0907_4000;
    pub const CPLUG_FILE_GPU_V: u32 = 0x0907_5000;
    pub const CPLUG_FILE_GPU_P: u32 = 0x0907_6000;
    pub const CPLUG_FILE_PHLSL: u32 = 0x0907_7000;

    pub const CPLUG: u32 = 0x0902_b000;
    pub const CPLUG_SHADER: u32 = 0x0900_2000;
    pub const CPLUG_SHADER_GENERIC: u32 = 0x0900_4000;
    pub const CPLUG_SOLID: u32 = 0x0900_5000;
    pub const CPLUG_VISUAL: u32 = 0x0900_6000;
    pub const CPLUG_SURFACE: u32 = 0x0900_c000;
    pub const CPLUG_SURFACE_GEOM: u32 = 0x0900_f000;
    pub const CPLUG_VISUAL_SPRITE: u32 = 0x0901_0000;
    pub const CPLUG_BITMAP: u32 = 0x0901_1000;
    pub const CPLUG_BITMAP_APPLY: u32 = 0x0901_2000;
    pub const CPLUG_TREE_VISUAL_MIP: u32 = 0x0901_5000;
    pub const CPLUG_SOUND: u32 = 0x0901_a000;
    pub const CPLUG_VISUAL_INDEXED_TRIANGLES: u32 = 0x0901_e000;
    pub const CPLUG_FILE_IMG: u32 = 0x0902_5000;
    pub const CPLUG_SHADER_APPLY: u32 = 0x0902_6000;
    pub const CPLUG_VISUAL_3D: u32 = 0x0902_c000;
    pub const CPLUG_FILE_GEN: u32 = 0x0902_f000;
    pub const CPLUG_MATERIAL_CUSTOM: u32 = 0x0903_a000;
    pub const CPLUG_VISUAL_GRID: u32 = 0x0903_b000;
    pub const CPLUG_VISUAL_2D: u32 = 0x0904_a000;
    pub const CPLUG_VISUAL_QUADS_2D: u32 = 0x0904_b000;
    pub const CPLUG_BITMAP_RENDER_OVERLAY: u32 = 0x0909_e000;
    pub const CPLUG_AUDIO: u32 = 0x0900_1000;
    pub const CPLUG_BITMAP_ADDRESS: u32 = 0x0904_7000;
    pub const CPLUG_TREE: u32 = 0x0904_f000;
    pub const CPLUG_TREE_GENERATED: u32 = 0x0905_0000;
    pub const CPLUG_VERTEX_STREAM: u32 = 0x0905_6000;
    pub const CPLUG_INDEX_BUFFER: u32 = 0x0905_7000;
    pub const CPLUG_TREE_LIGHT: u32 = 0x0906_2000;
    pub const CPLUG_SHADER_PASS: u32 = 0x0906_7000;
    pub const CPLUG_VISUAL_INDEXED: u32 = 0x0906_a000;
    pub const CPLUG_MATERIAL: u32 = 0x0907_9000;
    pub const CPLUG_BITMAP_SAMPLER: u32 = 0x0907_e000;
    pub const CPLUG_BITMAP_RENDER: u32 = 0x0908_6000;
    pub const CPLUG_BITMAP_RENDER_WATER: u32 = 0x0908_7000;
    pub const CPLUG_DECORATOR_TREE: u32 = 0x090a_2000;
    pub const CPLUG_DECORATOR_SOLID: u32 = 0x090a_3000;
    pub const CPLUG_SOUND_SURFACE: u32 = 0x0905_e000;
    pub const CPLUG_SOUND_ENGINE: u32 = 0x0908_e000;
    pub const CPLUG_SOUND_ENGINE_COMPONENT: u32 = 0x0908_f000;

    pub const CGAME_CTN_COLLECTOR: u32 = 0x0301_a000;
    pub const CGAME_CTN_DECORATION: u32 = 0x0303_8000;
    pub const CGAME_CTN_DECORATION_AUDIO: u32 = 0x0303_9000;
    pub const CGAME_CTN_DECORATION_MOOD: u32 = 0x0303_a000;
    pub const CGAME_CTN_DECORATION_SIZE: u32 = 0x0303_b000;
    pub const CGAME_CTN_DECORATION_TERRAIN_MODIFIER: u32 = 0x0303_c000;
    pub const CGAME_SKIN: u32 = 0x0303_1000;
    pub const CGAME_CTN_BLOCK_INFO: u32 = 0x0304_e000;
    pub const CGAME_CTN_BLOCK_INFO_FLAT: u32 = 0x0304_f000;
    pub const CGAME_CTN_BLOCK_INFO_FRONTIER: u32 = 0x0305_0000;
    pub const CGAME_CTN_BLOCK_INFO_CLASSIC: u32 = 0x0305_1000;
    pub const CGAME_CTN_BLOCK_INFO_ROAD: u32 = 0x0305_2000;
    pub const CGAME_CTN_BLOCK_INFO_CLIP: u32 = 0x0305_3000;
    pub const CGAME_CTN_BLOCK_INFO_SLOPE: u32 = 0x0305_4000;
    pub const CGAME_CTN_BLOCK_INFO_PYLON: u32 = 0x0305_5000;
    pub const CGAME_CTN_BLOCK_INFO_RECT_ASYM: u32 = 0x0305_6000;
    pub const CGAME_CTN_BLOCK: u32 = 0x0305_7000;
    pub const CGAME_CTN_BLOCK_UNIT_INFO: u32 = 0x0303_6000;
    /// Old (TMO) id of `CGameCtnCollector`, used as feedback value by its subclasses.
    pub const CGAME_CTN_COLLECTOR_OLD: u32 = 0x2400_5000;

    pub const CHMS_PACK_LIGHT_MAP: u32 = 0x0602_1000;
    pub const CHMS_PACK_LIGHT_MAP_MOOD: u32 = 0x0602_3000;
    pub const CHMS_AMBIENT_OCC: u32 = 0x0602_6000;
    pub const CFUNC_WEATHER: u32 = 0x0503_4000;
    pub const CFUNC_CLOUDS: u32 = 0x0503_a000;
    pub const CMOTION_MANAGER_WEATHERS: u32 = 0x0805_3000;
    pub const CMOTION_EMITTER_PARTICLES: u32 = 0x0805_8000;
    pub const CSCENE_OBJECT: u32 = 0x0a00_5000;
    pub const CSCENE_MOBIL: u32 = 0x0a01_1000;
    pub const CSCENE_OBJECT_LINK: u32 = 0x0a01_4000;
    pub const CHMS_ITEM: u32 = 0x0600_3000;
    pub const CHMS_LIGHT: u32 = 0x0600_c000;
    pub const CSCENE_LIGHT: u32 = 0x0a00_b000;
}

use ids::*;

/// Feedback value reported when a node of `class` starts (FV
/// feedback base class lookup, plus measured entries).
/// `Some(0)`: the class reports nothing. `None`: unknown.
pub fn feedback_class_id(class: u32) -> Option<u32> {
    Some(match class {
        CGAME_CTN_BLOCK_INFO
        | CGAME_CTN_BLOCK_INFO_FLAT
        | CGAME_CTN_BLOCK_INFO_FRONTIER
        | CGAME_CTN_BLOCK_INFO_CLASSIC
        | CGAME_CTN_BLOCK_INFO_ROAD
        | CGAME_CTN_BLOCK_INFO_CLIP
        | CGAME_CTN_BLOCK_INFO_SLOPE
        | CGAME_CTN_BLOCK_INFO_PYLON
        | CGAME_CTN_BLOCK_INFO_RECT_ASYM
        | CGAME_CTN_BLOCK => CGAME_CTN_COLLECTOR_OLD,
        0x0305_d000 | 0x0305_e000 => 0x2401_c000, // CGameCtnZoneFlat/Frontier
        CGAME_SKIN
        | CGAME_CTN_DECORATION_TERRAIN_MODIFIER
        | CGAME_CTN_BLOCK_UNIT_INFO
        | 0x0a03_3000 // CSceneVehicleEnvironment
        | 0x0a03_9000 // CSceneVehicleStruct
        | 0x0a01_5000 // CSceneVehicleMaterialGroup
        | 0x0a01_0000 // CSceneVehicleEmitter
        | 0x0a00_4000 // CSceneSector
        | 0x0a06_2000 // CSceneTrafficGraph
        | 0x0600_3000 // CHmsItem
        | 0x0a01_4000 // CSceneObjectLink
        | 0x0500_5000 /* CFuncSkel */ => CMW_NOD,
        GX_LIGHT_AMBIENT => GX_LIGHT,
        // Parent classes, as for the measured classes below (the light files are smaller than one
        // page, where no value can be measured).
        CPLUG_LIGHT => CPLUG,
        GX_LIGHT_POINT => GX_LIGHT_NOT_AMBIENT,
        GX_LIGHT_BALL => GX_LIGHT_POINT,
        GX_LIGHT_FRUSTUM | GX_LIGHT_SPOT => GX_LIGHT_BALL,
        // FV uses GxLight; the installed Stadium sun lights (CSceneLight) only decode cleanly with
        // a value equivalent to 0x04006000, presumably GxLightNotAmbient, the parent class.
        GX_LIGHT_DIRECTIONAL => GX_LIGHT_NOT_AMBIENT,
        0x0503_0000 | 0x0500_6000 => CFUNC_KEYS, // CFuncKeysNatural, CFuncKeysSkel
        0x0503_1000 => CFUNC_TREE,               // CFuncTreeSubVisualSequence
        0x0a00_3000 => 0x0a00_1000,              // CScene3d -> CScene
        // Parent class (CSceneLocation), as for the measured scene classes; only in files below one page.
        0x0a03_6000 => 0x0a00_7000,              // CSceneLocationCamera
        0x0a01_1000 => 0x0a00_5000,              // CSceneMobil -> CSceneObject
        0x0a05_e000 => 0x0a01_1000,              // CSceneMobilLeaves -> CSceneMobil
        0x0a00_b000 | 0x0a00_e000 => 0x0a00_9000, // CSceneLight/SoundSource -> CScenePoc
        0x0a02_b000 => 0x0a06_0000,              // CSceneVehicleCar -> CSceneVehicle
        0x0803_4000 | 0x0802_8000 => 0x0800_1000, // CMotionPlayer, CMotions -> CMotion
        0x0805_4000 => 0x0804_e000,              // CMotionWeather -> CMotionManaged
        0x0804_c000 => 0x0804_c000,              // CMotionEmitterLeaves
        0x0804_d000 => 0x0804_b000,              // CMotionManagerLeaves -> CMotionManager
        0x0803_7000 => 0x0803_6000,              // CMotionSkel -> CMotionSkelSimple
        0x0802_9000 => CMW_CMD,                  // CMotionCmdBase
        0x0802_b000 => 0x0803_3000,              // CMotionShader -> CMotionTrack
        0x0600_4000 | 0x0600_5000 => 0x0600_4000, // CHmsZone(Dynamic)
        0x0600_c000 | 0x0600_d000 => 0x0600_b000, // CHmsLight/SoundSource -> CHmsPocEmitter
        CPLUG_VISUAL_INDEXED_TRIANGLES => CPLUG_VISUAL_INDEXED,
        CPLUG_VISUAL_SPRITE | CPLUG_VISUAL_GRID => CPLUG_VISUAL_3D,
        CPLUG_TREE_LIGHT | CPLUG_TREE_VISUAL_MIP => CPLUG_TREE,
        CPLUG_SOLID | CPLUG_SURFACE | CPLUG_SURFACE_GEOM | CPLUG_INDEX_BUFFER
        | CPLUG_VERTEX_STREAM | CPLUG_MATERIAL | CPLUG_MATERIAL_CUSTOM | CPLUG_BITMAP
        | CPLUG_SHADER_PASS | CPLUG_TREE => CPLUG,
        CPLUG_FILE_GEN => CPLUG_FILE_IMG,
        CPLUG_SHADER_APPLY => CPLUG_SHADER_GENERIC,
        CPLUG_BITMAP_APPLY => CPLUG_BITMAP_ADDRESS,
        // Known node classes without feedback in FV.
        // CPlugBitmapRenderOverlay: like its sibling RenderWater (unmeasured, one 245-byte file).
        CPLUG_BITMAP_RENDER_WATER | CPLUG_BITMAP_RENDER_OVERLAY | CPLUG_DECORATOR_TREE | CPLUG_DECORATOR_SOLID
        | 0x0805_5000 /* CMotionDayTime */ | 0x0a00_9000 /* CScenePoc */ => 0,
        // Measured on the installed packs (`pak-tool probe`). Only bits 0, 2, 4 and 6 of each byte
        // matter, so a value is known up to that equivalence; the plausible class is listed.
        CGAME_CTN_DECORATION_AUDIO => CMW_NOD,
        CGAME_CTN_DECORATION => 0x0600_8000,
        CGAME_CTN_DECORATION_MOOD => CMW_NOD,
        // Not measurable: every installed size node ends before a page boundary.
        CGAME_CTN_DECORATION_SIZE => CMW_NOD,
        CPLUG_SOUND_ENGINE | CPLUG_SOUND_SURFACE => CPLUG_SOUND,
        // CTrackManiaControlMatchSettingsCard in TrackManiaUnited.Menu.Gbx: its parent CTrackManiaControlCard
        // (0x2408f000). An earlier measurement, 0x45541555, was a different equivalence class and damaged the
        // first block of one page, i.e. the text "mMedalLi" and the Adler-32 of the file.
        0x240c_4000 => 0x2408_f000,
        // Parent classes, as for the measured classes above. Visual2D/Quads2D are confirmed by
        // the main menu file (inline quads in its 3D icons); CPlugSound and CFuncTreeRotate
        // only occur in files below one page, where no value can be measured.
        CPLUG_SOUND => CPLUG_AUDIO,
        CPLUG_VISUAL_2D => CPLUG_VISUAL,
        CPLUG_VISUAL_QUADS_2D => CPLUG_VISUAL_2D,
        CFUNC_TREE_ROTATE => CFUNC_TREE,
        CMOTION_EMITTER_PARTICLES => 0x0804_e000, // CMotionManaged
        CPLUG_SOUND_ENGINE_COMPONENT => CPLUG,
        CFUNC_KEYS_REAL => CFUNC_KEYS,
        // Parent classes (`MwIsKindOf` in the original); confirmed with known plaintext from the loose
        // `GameData\Clouds\...\DayTimeHighlands.MotionManagerWeathers.Gbx`.
        CMOTION_MANAGER_WEATHERS => 0x0804_b000, // CMotionManager
        CFUNC_WEATHER | CFUNC_CLOUDS => 0x0501_0000, // CFunc
        CHMS_PACK_LIGHT_MAP | CHMS_PACK_LIGHT_MAP_MOOD | CHMS_AMBIENT_OCC => CMW_NOD,
        // Measured over all shader files as 0x05031000 (same equivalence class): the parent
        // CFuncShader.
        CFUNC_SHADERS | CFUNC_SHADER_LAYER_UV => 0x0501_1000,
        CPLUG_FILE_VHLSL | CPLUG_FILE_PHLSL | CPLUG_FILE_PSH => 0,
        // Particle models: the parent classes (measured with `pak-tool probe`).
        super::particle::CMOTION_PARTICLE_EMITTER_MODEL | super::particle::CMOTION_PARTICLE_TYPE => CMW_NOD,
        super::particle::CFUNC_ENVELOPE | super::particle::CFUNC_COLOR_GRADIENT => 0x0501_0000, // CFunc
        _ => return None,
    })
}

/// Classes whose nodes the reader can start (it knows their feedback value and has chunk
/// parsers).
pub fn is_node_class(class: u32) -> bool {
    feedback_class_id(class).is_some() && has_parser(class)
}

pub fn has_parser(class: u32) -> bool {
    super::plug::has_parser(class)
        || super::game::has_parser(class)
        || super::engine::has_parser(class)
        || super::scene::has_parser(class)
}

/// All classes of the engine's class registry as (id, name, parent id; 0 for `CMwNod`), each
/// with the parent class it declares.
pub fn all() -> &'static [(u32, &'static str, u32)] {
    CLASSES
}

fn table() -> &'static HashMap<u32, (&'static str, u32)> {
    static T: OnceLock<HashMap<u32, (&'static str, u32)>> = OnceLock::new();
    T.get_or_init(|| CLASSES.iter().map(|&(id, n, p)| (id, (n, p))).collect())
}

/// Class name from the engine's class registry.
pub fn name(class: u32) -> Option<&'static str> {
    table().get(&class).map(|e| e.0)
}

/// Direct parent class from the engine's class registry (`None` for `CMwNod` and unknown ids).
pub fn parent(class: u32) -> Option<u32> {
    table().get(&class).map(|e| e.1).filter(|p| *p != 0)
}

/// Whether `class` is `base` or derives from it.
pub fn is_kind_of(mut class: u32, base: u32) -> bool {
    for _ in 0..16 {
        if class == base {
            return true;
        }
        match parent(class) {
            Some(p) => class = p,
            None => return false,
        }
    }
    false
}

/// Shape of a class id (engine 0x01..0x2f, class number, chunk part 0); says nothing about
/// whether the class exists.
pub fn is_class_id(v: u32) -> bool {
    v & 0xfff == 0 && (1..=0x2f).contains(&(v >> 24)) && ((v >> 12) & 0xfff) != 0
}

pub fn label(class: u32) -> String {
    name(class)
        .or_else(|| tmf_pak::classes::class_name(class))
        .map(str::to_string)
        .or_else(|| extra_name(class).map(str::to_string))
        .unwrap_or_else(|| format!("{class:08x}"))
}

/// Names of classes missing in `tmf_pak::classes` (all of them are in [`all`] as well).
pub fn extra_name(class: u32) -> Option<&'static str> {
    Some(match class {
        CGAME_CTN_DECORATION_AUDIO => "CGameCtnDecorationAudio",
        CGAME_CTN_DECORATION_MOOD => "CGameCtnDecorationMood",
        CPLUG_SHADER_PASS => "CPlugShaderPass",
        CPLUG_INDEX_BUFFER => "CPlugIndexBuffer",
        CPLUG_DECORATOR_TREE => "CPlugDecoratorTree",
        CPLUG_DECORATOR_SOLID => "CPlugDecoratorSolid",
        CHMS_PACK_LIGHT_MAP_MOOD => "CHmsPackLightMapMood",
        CHMS_AMBIENT_OCC => "CHmsAmbientOcc",
        CHMS_PACK_LIGHT_MAP => "CHmsPackLightMap",
        CFUNC_WEATHER => "CFuncWeather",
        CFUNC_CLOUDS => "CFuncClouds",
        CMOTION_MANAGER_WEATHERS => "CMotionManagerWeathers",
        CPLUG_SOUND_ENGINE => "CPlugSoundEngine",
        CPLUG_SOUND_ENGINE_COMPONENT => "CPlugSoundEngineComponent",
        CPLUG_SOUND_SURFACE => "CPlugSoundSurface",
        CFUNC_KEYS_REAL => "CFuncKeysReal",
        // Names of the two shader function classes are inferred from their content.
        CFUNC_SHADERS => "CFuncShaders",
        CFUNC_SHADER_LAYER_UV => "CFuncShaderLayerUV",
        CPLUG_FILE_PHLSL => "CPlugFilePHlsl",
        CPLUG_FILE_PSH => "CPlugFilePsh",
        GX_LIGHT_NOT_AMBIENT => "GxLightNotAmbient",
        super::particle::CFUNC_ENVELOPE => "CFuncEnvelope",
        super::particle::CFUNC_COLOR_GRADIENT => "CFuncColorGradient",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page cipher only sees bits 0x55 of each feedback byte; a class value must agree with its parent there.
    #[test]
    fn match_settings_card_reports_its_parent() {
        let card = 0x240c_4000;
        assert_eq!(parent(card), Some(0x2408_f000));
        assert_eq!(feedback_class_id(card), parent(card));
        assert_ne!(0x4554_1555u32 & 0x5555_5555, 0x2408_f000u32 & 0x5555_5555, "the old measured value was a different class");
    }
}
