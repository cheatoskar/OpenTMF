//! Chunk parsers for `CPlug*` classes. Layouts ported from ForeverValidator
//! (`src/format/static_solid/static_solid_archive_*_reader.cpp`,
//! `src/format/materials/material_archive_schema.h`, MIT).

use super::classes::ids::*;
use super::{F, Reader};
use crate::Result;

type Special = fn(&mut Reader, &mut F) -> Result<()>;

/// Classes whose node body is not a chunk stream.
pub(super) fn special_node(class: u32) -> Option<Special> {
    match class {
        CPLUG_FILE_GEN => Some(file_gen as Special),
        CPLUG_FILE_VHLSL | CPLUG_FILE_PHLSL | CPLUG_FILE_PSH => Some(file_text as Special),
        _ => None,
    }
}

pub(super) fn has_parser(class: u32) -> bool {
    matches!(
        class,
        CPLUG_SOLID
            | CPLUG_TREE
            | CPLUG_TREE_VISUAL_MIP
            | CPLUG_TREE_LIGHT
            | CPLUG_VISUAL_INDEXED_TRIANGLES
            | CPLUG_VISUAL_SPRITE
            | CPLUG_VISUAL_GRID
            | CPLUG_VISUAL_2D
            | CPLUG_VISUAL_QUADS_2D
            | CPLUG_SURFACE
            | CPLUG_SURFACE_GEOM
            | CPLUG_INDEX_BUFFER
            | CPLUG_MATERIAL
            | CPLUG_MATERIAL_CUSTOM
            | CPLUG_BITMAP
            | CPLUG_BITMAP_RENDER_WATER
            | CPLUG_BITMAP_RENDER_OVERLAY
            | CPLUG_FILE_GEN
            | CPLUG_SHADER_APPLY
            | CPLUG_SHADER_PASS
            | CPLUG_BITMAP_APPLY
            | CPLUG_DECORATOR_TREE
            | CPLUG_DECORATOR_SOLID
            | GX_LIGHT_AMBIENT
            | GX_LIGHT_DIRECTIONAL
            | CPLUG_LIGHT
            | GX_LIGHT_POINT
            | GX_LIGHT_BALL
            | GX_LIGHT_FRUSTUM
            | GX_LIGHT_SPOT
            | CPLUG_SOUND
            | CPLUG_SOUND_ENGINE
            | CPLUG_SOUND_ENGINE_COMPONENT
            | CPLUG_SOUND_SURFACE
            | CFUNC_KEYS_REAL
            | CFUNC_SHADERS
            | CFUNC_SHADER_LAYER_UV
            | CFUNC_TREE_ROTATE
            | CFUNC_KEYS_NATURAL
            | CFUNC_TREE_SUB_VISUAL_SEQUENCE
            | CPLUG_FILE_VHLSL
            | CPLUG_FILE_PHLSL
            | CPLUG_FILE_PSH
    )
}

/// FV `ChunkInfo != 0` for the plug classes.
pub(super) fn known_chunk(class: u32, c: u32) -> bool {
    match class {
        CPLUG_SOLID => (0x0900_5000..=0x0900_5012).contains(&c),
        CPLUG_TREE | CPLUG_TREE_VISUAL_MIP | CPLUG_TREE_LIGHT => {
            (0x0904_f000..=0x0904_f01a).contains(&c)
                || (0x0905_0000..=0x0905_0003).contains(&c)
                || (class == CPLUG_TREE_LIGHT && (0x0906_2000..=0x0906_2004).contains(&c))
                || (class == CPLUG_TREE_VISUAL_MIP && (0x0901_5000..=0x0901_5002).contains(&c))
        }
        CPLUG_VISUAL_INDEXED_TRIANGLES | CPLUG_VISUAL_SPRITE | CPLUG_VISUAL_GRID => {
            visual_known(c)
                || (class == CPLUG_VISUAL_INDEXED_TRIANGLES
                    && (c == CPLUG_SURFACE || c == 0x0906_a001))
                || (class == CPLUG_VISUAL_SPRITE && (c == 0x0901_0005 || c == 0x0901_0006))
                || (class == CPLUG_VISUAL_GRID && c == CPLUG_VISUAL_GRID)
        }
        CPLUG_VISUAL_2D | CPLUG_VISUAL_QUADS_2D => {
            (0x0900_6000..=0x0900_600e).contains(&c) || c == CPLUG_VISUAL_2D
        }
        CPLUG_SURFACE => c == CPLUG_SURFACE,
        CPLUG_SURFACE_GEOM => (0x0900_f000..=0x0900_f004).contains(&c),
        CPLUG_INDEX_BUFFER => c == CPLUG_INDEX_BUFFER,
        CPLUG_MATERIAL => (0x0907_9000..=0x0907_900f).contains(&c),
        CPLUG_MATERIAL_CUSTOM => matches!(
            c,
            0x0903_a004 | 0x0903_a006 | 0x0903_a00a | 0x0903_a00c | 0x0903_a00d | 0x0903_a00f
                | 0x0903_a011
        ),
        CPLUG_BITMAP => matches!(
            c,
            0x0901_1014
                | 0x0901_1015
                | 0x0901_1018
                | 0x0901_1019
                | 0x0901_101b..=0x0901_1025
                | 0x0901_1028
                | 0x0901_102e
                | 0x0901_1030
        ),
        CPLUG_BITMAP_RENDER_WATER => matches!(
            c,
            0x0908_6003 | 0x0908_6008 | 0x0908_600a..=0x0908_600e | 0x0908_7005 | 0x0908_7006
        ),
        CPLUG_BITMAP_RENDER_OVERLAY => matches!(c, 0x0908_6003 | 0x0908_6008 | 0x0908_600a..=0x0908_600e),
        CPLUG_SHADER_APPLY => matches!(
            c,
            0x0900_200e | 0x0900_2015 | 0x0900_2016 | 0x0900_4003 | 0x0902_6002..=0x0902_6006 | 0x0902_6008
        ),
        CPLUG_SHADER_PASS => matches!(c, 0x0906_7006 | 0x0906_7007 | 0x0906_700a),
        CPLUG_BITMAP_APPLY => matches!(c, 0x0907_e008 | 0x0904_7007 | 0x0904_7009 | 0x0901_2004),
        CPLUG_DECORATOR_SOLID => c == CPLUG_DECORATOR_SOLID,
        CPLUG_DECORATOR_TREE => (0x090a_2000..=0x090a_2009).contains(&c),
        GX_LIGHT_AMBIENT | GX_LIGHT_DIRECTIONAL => {
            (0x0400_1000..=0x0400_1009).contains(&c)
                || (class == GX_LIGHT_AMBIENT && c == GX_LIGHT_AMBIENT)
                || (class == GX_LIGHT_DIRECTIONAL && (0x0400_7000..=0x0400_7005).contains(&c))
        }
        CPLUG_LIGHT => c == 0x0901_d002,
        GX_LIGHT_POINT | GX_LIGHT_BALL | GX_LIGHT_FRUSTUM | GX_LIGHT_SPOT => {
            (0x0400_1000..=0x0400_1009).contains(&c)
                || c == 0x0400_3004
                || (class != GX_LIGHT_POINT && c == 0x0400_2006)
                || (class == GX_LIGHT_FRUSTUM && c == 0x0400_a006)
                || (class == GX_LIGHT_SPOT && (c == 0x0400_b001 || c == 0x0400_b002))
        }
        CPLUG_SOUND | CPLUG_SOUND_ENGINE | CPLUG_SOUND_SURFACE => {
            sound_base_known(c)
                || (class == CPLUG_SOUND_ENGINE && (0x0908_e000..=0x0908_e002).contains(&c))
                || (class == CPLUG_SOUND_SURFACE && (0x0905_e000..=0x0905_e001).contains(&c))
        }
        CPLUG_SOUND_ENGINE_COMPONENT => c == CPLUG_SOUND_ENGINE_COMPONENT,
        CFUNC_KEYS_REAL => matches!(c, 0x0500_2001 | 0x0500_2003 | 0x0501_a001),
        CFUNC_SHADERS => c == 0x0500_b005 || c == CFUNC_SHADERS,
        CFUNC_SHADER_LAYER_UV => c == 0x0500_b005 || (0x0501_5000..=0x0501_501f).contains(&c),
        CFUNC_TREE_ROTATE => c == 0x0500_b005 || c == 0x0501_e001,
        CFUNC_KEYS_NATURAL => keys_natural_known(c),
        CFUNC_TREE_SUB_VISUAL_SEQUENCE => {
            keys_natural_known(c) || (0x0500_b000..=0x0500_b005).contains(&c) || (0x0503_1000..=0x0503_1003).contains(&c)
        }
        _ => false,
    }
}

fn sound_base_known(c: u32) -> bool {
    c == 0x0900_1001 || (0x0901_a000..=0x0901_a00d).contains(&c)
}

fn visual_known(c: u32) -> bool {
    (0x0900_6000..=0x0900_600e).contains(&c)
        || c == CPLUG_VISUAL_3D
        || (0x0902_c001..=0x0902_c004).contains(&c)
}

pub(super) fn parse_chunk(r: &mut Reader, f: &mut F, class: u32, c: u32) -> Result<()> {
    match class {
        CPLUG_SOLID => solid(r, f, c),
        CPLUG_TREE | CPLUG_TREE_VISUAL_MIP | CPLUG_TREE_LIGHT => tree(r, f, class, c),
        CPLUG_VISUAL_INDEXED_TRIANGLES | CPLUG_VISUAL_SPRITE | CPLUG_VISUAL_GRID => {
            visual(r, f, class, c)
        }
        CPLUG_VISUAL_2D | CPLUG_VISUAL_QUADS_2D => match c {
            // 32-byte records per vertex (2D position, uv, colour; layout not decoded).
            CPLUG_VISUAL_2D => r.skip_counted(f, "vertices_2d", 32).map(|_| ()),
            _ => visual(r, f, class, c),
        },
        CPLUG_SURFACE => surface(r, f),
        CPLUG_SURFACE_GEOM => surface_geom(r, f, c),
        CPLUG_INDEX_BUFFER => {
            r.hex(f, "format")?;
            r.skip_counted(f, "indices", 2).map(|_| ())
        }
        CPLUG_MATERIAL => material(r, f, c),
        CPLUG_MATERIAL_CUSTOM => material_custom(r, f, c),
        CPLUG_BITMAP => bitmap(r, f, c),
        CPLUG_BITMAP_RENDER_WATER | CPLUG_BITMAP_RENDER_OVERLAY => render_water(r, f, c),
        CPLUG_SHADER_APPLY | CPLUG_SHADER_PASS | CPLUG_BITMAP_APPLY => shader(r, f, class, c),
        CPLUG_DECORATOR_SOLID => fast_buffer_nodes(r, f, "decorators"),
        CPLUG_DECORATOR_TREE => decorator_tree(r, f, c),
        GX_LIGHT_AMBIENT | GX_LIGHT_DIRECTIONAL | GX_LIGHT_POINT | GX_LIGHT_BALL | GX_LIGHT_FRUSTUM | GX_LIGHT_SPOT => {
            gx_light(r, f, c)
        }
        CPLUG_LIGHT => plug_light(r, f),
        CPLUG_SOUND | CPLUG_SOUND_ENGINE | CPLUG_SOUND_SURFACE | CPLUG_SOUND_ENGINE_COMPONENT => {
            sound(r, f, c)
        }
        CFUNC_KEYS_REAL => func_keys_real(r, f, c),
        CFUNC_SHADERS | CFUNC_SHADER_LAYER_UV | CFUNC_TREE_ROTATE => func_shader(r, f, c),
        CFUNC_KEYS_NATURAL => func_keys_natural(r, f, c),
        CFUNC_TREE_SUB_VISUAL_SEQUENCE => func_sub_visual_sequence(r, f, c),
        _ => Err(r.err(format!("no parser for chunk {c:08x}"))),
    }
}

/// `u32` reserved, `u32 count`, node references (`CFastBuffer<CMwNod*>`).
pub(super) fn fast_buffer_nodes(r: &mut Reader, f: &mut F, name: &'static str) -> Result<()> {
    r.u32(f, "reserved")?;
    r.nodes(f, name)
}

fn expect_skip_block(r: &mut Reader, f: &mut F, expected: Option<u32>) -> Result<()> {
    match (r.skip_len(), expected) {
        (Some(n), None) => r.skip(f, "data", n as usize),
        (Some(n), Some(e)) if n == e => r.skip(f, "data", n as usize),
        (n, _) => Err(r.err(format!("SKIP block expected (have {n:?})"))),
    }
}

// --- CPlugMaterial / CPlugMaterialCustom (FV static_solid_archive_material_reader.cpp) ---

fn material(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0907_9001 | 0x0907_9007 | 0x0907_900b => {
            let name = match c {
                0x0907_9001 => "material_fx",
                0x0907_9007 => "custom_material",
                _ => "custom_material_discarded",
            };
            r.node(f, name).map(|_| ())
        }
        0x0907_9008 | 0x0907_9009 | 0x0907_900c | 0x0907_900d => {
            let model = r.node(f, "model")?;
            if model != u32::MAX {
                return Ok(());
            }
            let shader_refs = c != 0x0907_9008;
            let n = r.count(0x1000_0000)?;
            r.list(f, "device_mats", n, |r, g| {
                r.hex(g, "device")?;
                let fid = r.bool(g, "shader_is_file")?;
                if fid > 1 {
                    return Err(r.err("device mat: bool"));
                }
                if fid == 1 {
                    r.fid(g, "shader")?;
                } else {
                    r.node(g, "shader")?;
                }
                if shader_refs {
                    r.fid(g, "shader_a")?;
                    r.fid(g, "shader_b")?;
                }
                Ok(())
            })?;
            if c == 0x0907_900c || c == 0x0907_900d {
                r.skip_counted(f, "d3d_formats", 4)?;
            }
            Ok(())
        }
        0x0907_9002 | 0x0907_900a | 0x0907_900e => r.hex(f, "surface_flags").map(|_| ()),
        0x0907_900f => r.skip(f, "legacy", 4),
        // FV reads nothing for the remaining (old) chunks.
        _ => Ok(()),
    }
}

fn gpu_fx_array(r: &mut Reader, f: &mut F, name: &'static str) -> Result<()> {
    r.counted(f, name, |r, g| {
        r.id(g, "name")?;
        let comps = r.u32(g, "components")?;
        let regs = r.u32(g, "registers")?;
        r.strict_bool(g, "enabled")?;
        if comps > 0x10_0000 || regs > 0x10_0000 {
            return Err(r.err("gpu fx size"));
        }
        let n = (comps * regs) as usize;
        if n <= 64 {
            r.floats(g, "values", n)?;
        } else {
            r.skip(g, "values", n * 4)?;
        }
        Ok(())
    })
}

fn material_custom(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0903_a004 => r.skip_counted(f, "ints", 4).map(|_| ()),
        0x0903_a006 => r.counted(f, "bitmaps", |r, g| {
            r.id(g, "name")?;
            r.hex(g, "unknown")?;
            r.node(g, "bitmap")?;
            Ok(())
        }),
        0x0903_a00a => {
            gpu_fx_array(r, f, "gpu_fx_a")?;
            gpu_fx_array(r, f, "gpu_fx_b")
        }
        0x0903_a00c => r.counted(f, "bitmap_skips", |r, g| {
            r.id(g, "name")?;
            r.strict_bool(g, "skip")?;
            Ok(())
        }),
        0x0903_a00d => {
            let flags = r.hex(f, "flags")?;
            r.hex(f, "shader_flags")?;
            r.hex(f, "shader_apply_flags")?;
            r.hex(f, "unknown")?;
            if flags & 1 != 0 {
                r.hex(f, "extra")?;
            }
            Ok(())
        }
        0x0903_a00f => expect_skip_block(r, f, None),
        0x0903_a011 => expect_skip_block(r, f, Some(4)),
        _ => Err(r.err("material custom chunk")),
    }
}

// --- CPlugShaderApply / CPlugShaderPass / CPlugBitmapApply (FV shader_reader.cpp) ---

fn shader(r: &mut Reader, f: &mut F, class: u32, c: u32) -> Result<()> {
    match (class, c) {
        (CPLUG_SHADER_PASS, 0x0906_7006) => r.nodes(f, "bitmap_samplers"),
        (CPLUG_SHADER_PASS, 0x0906_7007) => r.hex(f, "render_state").map(|_| ()),
        (CPLUG_SHADER_PASS, 0x0906_700a) => {
            r.counted(f, "ids", |r, g| r.id(g, "id").map(|_| ()))?;
            shader_pass_gpu(r, f, "vertex")?;
            shader_pass_gpu(r, f, "pixel")
        }
        (CPLUG_BITMAP_APPLY, 0x0907_e008) => {
            r.id(f, "name")?;
            r.node(f, "bitmap")?;
            r.hex(f, "filter")?;
            r.hex(f, "address")?;
            Ok(())
        }
        (CPLUG_BITMAP_APPLY, 0x0904_7007) => {
            r.hex(f, "coord_index")?;
            r.node(f, "func")?;
            // FV allows 0 and 1 only; 38 vehicle shaders use 2 with a 4x4 matrix.
            match r.u8(f, "transform_kind")? {
                0 => Ok(()),
                1 => r.floats(f, "transform", 6).map(|_| ()),
                2 => r.floats(f, "transform", 16).map(|_| ()),
                k => Err(r.err(format!("bitmap address: transform kind {k}"))),
            }
        }
        (CPLUG_BITMAP_APPLY, 0x0904_7009) => r.f32(f, "bump_env_scale").map(|_| ()),
        (CPLUG_BITMAP_APPLY, 0x0901_2004) => r.hex(f, "apply_flags").map(|_| ()),
        (CPLUG_SHADER_APPLY, 0x0900_200e) => {
            r.node(f, "legacy_a")?;
            r.nodes(f, "legacy_list")?;
            r.node(f, "legacy_b")?;
            r.nodes(f, "custom_shaders")
        }
        // 0x09002015 (older TMU files, e.g. skin bodies) has the same fields (GBX.NET `Chunk09002016 : Chunk09002015`).
        (CPLUG_SHADER_APPLY, 0x0900_2015 | 0x0900_2016) => {
            r.hex(f, "requirements_a")?;
            r.hex(f, "requirements_b")?;
            r.hex(f, "flags")?;
            r.node(f, "pass_shader")?;
            r.u16(f, "nat16")?;
            Ok(())
        }
        (CPLUG_SHADER_APPLY, 0x0900_4003) => {
            // 22 values: GxMaterial (colours, power, ...).
            r.floats(f, "material", 22).map(|_| ())
        }
        (CPLUG_SHADER_APPLY, 0x0902_6002) => r.nodes(f, "bitmap_applies"),
        // 0x09026003/5/6: one packed apply field (GBX.NET `Chunk09026003` and its subclasses).
        (CPLUG_SHADER_APPLY, 0x0902_6003..=0x0902_6006) => r.hex(f, "apply_field").map(|_| ()),
        (CPLUG_SHADER_APPLY, 0x0902_6008) => {
            r.hex(f, "apply_field_a")?;
            r.hex(f, "apply_field_b")?;
            Ok(())
        }
        _ => Err(r.err("shader chunk")),
    }
}

fn shader_pass_gpu(r: &mut Reader, f: &mut F, name: &'static str) -> Result<()> {
    let mut g = Vec::new();
    let res = (|| {
        let enabled = r.bool(&mut g, "enabled")?;
        if enabled > 1 {
            return Err(r.err("shader pass: bool"));
        }
        r.node(&mut g, "program")?;
        if enabled == 0 {
            return Ok(());
        }
        r.counted(&mut g, "load_fx", |r, h| {
            r.id(h, "name")?;
            r.floats(h, "value", 4).map(|_| ())
        })?;
        let n = r.count(0x1000_0000)?;
        r.list(&mut g, "constants", n, |r, h| r.floats(h, "vec4", 4).map(|_| ()))
    })();
    f.push(super::Field::new(name, super::Value::Struct(g)));
    res
}

// --- CPlugBitmap (FV bitmap_reader.cpp, see also crate::feedback) ---

fn bitmap(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0901_1019 | 0x0901_101b | 0x0901_101f | 0x0901_1021 | 0x0901_1023 | 0x0901_1024
        | 0x0901_102e | 0x0901_101d => r.hex(f, "value").map(|_| ()),
        0x0901_101c => r.skip(f, "data", 20),
        0x0901_101e => r.skip_counted(f, "pairs", 8).map(|_| ()),
        0x0901_1020 => r.skip_counted(f, "words", 4).map(|_| ()),
        0x0901_1014 | 0x0901_1015 | 0x0901_1018 | 0x0901_1022 => {
            let image = r.node(f, "image")?;
            let internal = image != u32::MAX && image != 0xffff_fffe && {
                let v = &f.last().unwrap().value;
                matches!(
                    v.as_node(),
                    Some(super::NodeRef::Inline(_) | super::NodeRef::Backref(_))
                )
            };
            let flags = r.hex(f, "flags")?;
            r.skip(f, "params", 20)?;
            // Deviation from FV: a render node only follows when bit 0x400 is set (checked on all
            // 1255 installed bitmaps).
            if (c == 0x0901_1018 || c == 0x0901_1022) && internal && flags & 0x400 != 0 {
                r.node(f, "render")?;
            }
            Ok(())
        }
        0x0901_1025 => r.skip(f, "data", 24),
        0x0901_1028 => r.skip(f, "data", 8),
        0x0901_1030 => Ok(()),
        _ => Err(r.err("bitmap chunk")),
    }
}

fn render_water(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0908_6003 => r.skip(f, "data", 8),
        0x0908_6008 => expect_skip_block(r, f, Some(8)),
        0x0908_600a | 0x0908_600d | 0x0908_600e => r.hex(f, "value").map(|_| ()),
        0x0908_600b => {
            r.skip(f, "a", 8)?;
            r.node(f, "node")?;
            r.skip(f, "b", 8)
        }
        0x0908_600c => r.node(f, "node").map(|_| ()),
        0x0908_7005 => expect_skip_block(r, f, Some(92)),
        0x0908_7006 => expect_skip_block(r, f, Some(4)),
        _ => Err(r.err("render water chunk")),
    }
}

/// Inline shader source (HLSL or assembly): text, then two words.
fn file_text(r: &mut Reader, f: &mut F) -> Result<()> {
    r.string(f, "text")?;
    r.hex(f, "a")?;
    r.hex(f, "b").map(|_| ())
}

/// `CPlugFileGen` body (FV `ParseCPlugFileGenPayload`).
fn file_gen(r: &mut Reader, f: &mut F) -> Result<()> {
    let archived = r.hex(f, "version")?;
    if archived & 0x8000_0000 != 0 {
        let version = archived & 0x7fff_ffff;
        if version > 5 {
            return Err(r.err("CPlugFileGen version"));
        }
        r.u32(f, "kind")?;
        r.skip_counted(f, "words", 4)?;
        r.skip_counted(f, "vec4s", 16)?;
        r.skip_counted(f, "words2", 4)?;
        if version > 2 {
            r.string(f, "text")?;
        }
        if version > 3 {
            r.nodes(f, "nodes")?;
        }
    } else {
        if archived > 0x32 {
            return Err(r.err("CPlugFileGen version"));
        }
        r.skip_counted(f, "words", 4)?;
        r.skip_counted(f, "vec4s", 16)?;
    }
    Ok(())
}

// --- CPlugSolid (FV solid_reader.cpp) ---

fn solid(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        CPLUG_SOLID => r.hex(f, "value").map(|_| ()),
        0x0900_5001..=0x0900_5005 | 0x0900_5008 | 0x0900_5009 => Ok(()),
        0x0900_5006 => {
            r.f32(f, "linear_speed")?;
            r.f32(f, "angular_speed")?;
            solid_mass(r, f)
        }
        0x0900_5007 => r.bool(f, "legacy").map(|_| ()),
        0x0900_500a => solid_tree_link_with_mode(r, f),
        0x0900_500b => r.skip(f, "flags_reals", 32),
        0x0900_500c => r.skip(f, "flags_reals", 72),
        0x0900_500d => {
            let (use_model, has_model) = solid_model_flags(r, f)?;
            if has_model != 0 {
                r.node(f, "model")?;
            }
            if use_model == 0 || has_model == 0 {
                r.node(f, "tree")?;
            }
            Ok(())
        }
        0x0900_500e => {
            solid_mass(r, f)?;
            r.f32(f, "linear_fluid_friction")?;
            r.f32(f, "response_a")?;
            r.f32(f, "response_b")?;
            Ok(())
        }
        0x0900_500f => r.floats(f, "reals", 2).map(|_| ()),
        0x0900_5010 => r.node(f, "ref_buffer").map(|_| ()),
        0x0900_5011 => {
            let (use_model, has_model) = solid_model_flags(r, f)?;
            if has_model != 0 {
                if r.bool(f, "model_is_file")? != 0 {
                    r.u32(f, "model_file")?;
                } else {
                    r.node(f, "model")?;
                }
            }
            if use_model == 0 || has_model == 0 {
                r.node(f, "tree")?;
            }
            Ok(())
        }
        0x0900_5012 => r.u8(f, "use_model_flags").map(|_| ()),
        _ => Err(r.err("solid chunk")),
    }
}

fn solid_model_flags(r: &mut Reader, f: &mut F) -> Result<(u32, u32)> {
    Ok((r.bool(f, "use_model")?, r.bool(f, "has_model")?))
}

fn solid_mass(r: &mut Reader, f: &mut F) -> Result<()> {
    r.f32(f, "mass")?;
    r.vec3(f, "center_of_mass")?;
    r.floats(f, "inertia", 9).map(|_| ())
}

fn solid_tree_link_with_mode(r: &mut Reader, f: &mut F) -> Result<()> {
    let (use_model, has_model) = solid_model_flags(r, f)?;
    if has_model != 0 {
        r.node(f, "model")?;
    }
    if use_model != 0 && has_model != 0 {
        return Ok(());
    }
    let mut mode = r.u32(f, "tree_mode")?;
    let primary = r.bool(f, "read_primary")?;
    let secondary = r.bool(f, "read_secondary")?;
    if mode == 3 {
        mode = 1;
    }
    match mode {
        0 | 2 => r.node(f, "tree").map(|_| ()),
        1 => {
            if primary != 0 {
                r.node(f, "tree")?;
            }
            if secondary != 0 {
                r.node(f, "tree_secondary")?;
            }
            Ok(())
        }
        _ => Err(r.err(format!("solid tree mode {mode}"))),
    }
}

// --- CPlugTree (FV tree_reader.cpp) ---

fn tree(r: &mut Reader, f: &mut F, class: u32, c: u32) -> Result<()> {
    if class == CPLUG_TREE_LIGHT {
        match c {
            0x0906_2000..=0x0906_2003 => return Ok(()),
            0x0906_2004 => return r.node(f, "light").map(|_| ()),
            _ => {}
        }
    }
    if class == CPLUG_TREE_VISUAL_MIP {
        match c {
            0x0901_5000 | 0x0901_5001 => return Ok(()),
            0x0901_5002 => {
                return r.counted(f, "levels", |r, g| {
                    r.f32(g, "distance")?;
                    r.node(g, "tree").map(|_| ())
                });
            }
            _ => {}
        }
    }
    match c {
        0x0904_f00e => {
            r.node(f, "visual")?;
            r.node(f, "shader")?;
            r.node(f, "surface")?;
            Ok(())
        }
        0x0904_f006 => fast_buffer_nodes(r, f, "children"),
        0x0904_f00d => {
            r.id(f, "name")?;
            let obj = r.node(f, "object")?;
            if obj != u32::MAX {
                r.id(f, "object_id")?;
            }
            Ok(())
        }
        0x0904_f011 | 0x0905_0000 => r.node(f, "func").map(|_| ()),
        0x0904_f012 | 0x0904_f016 => {
            r.node(f, "visual")?;
            r.node(f, "shader")?;
            r.node(f, "surface")?;
            r.node(f, "generator")?;
            Ok(())
        }
        0x0904_f014 => {
            r.node(f, "visual")?;
            r.node(f, "shader")?;
            r.node(f, "material")?;
            r.node(f, "surface")?;
            r.node(f, "generator")?;
            Ok(())
        }
        0x0904_f010 | 0x0904_f019 | 0x0904_f01a | 0x0904_f018 => {
            let flags = r.hex(f, "flags")?;
            if c == 0x0904_f018 {
                r.hex(f, "flags2")?;
            }
            if flags & 4 != 0 {
                r.floats(f, "location", 12)?;
            }
            Ok(())
        }
        0x0904_f000..=0x0904_f01a => Ok(()),
        0x0905_0001 | 0x0905_0002 => {
            if r.bool(f, "has_location")? != 0 {
                r.floats(f, "location", 12)?;
            }
            if c == 0x0905_0001 {
                r.node(f, "parent_a")?;
                r.node(f, "parent_b")?;
            }
            Ok(())
        }
        0x0905_0003 => r.node(f, "surface").map(|_| ()),
        _ => Err(r.err("tree chunk")),
    }
}

// --- CPlugVisual* / CPlugSurface* / GxLight (FV visual_surface_reader.cpp) ---

fn visual(r: &mut Reader, f: &mut F, class: u32, c: u32) -> Result<()> {
    if class == CPLUG_VISUAL_GRID && c == CPLUG_VISUAL_GRID {
        r.u32(f, "points_x")?;
        r.u32(f, "points_z")?;
        r.f32(f, "range_x")?;
        r.f32(f, "range_z")?;
        return Ok(());
    }
    match c {
        CPLUG_VISUAL | 0x0900_6002 | 0x0900_6003 | 0x0900_6007 | 0x0900_6008 | 0x0900_600a
        | 0x0900_600c | CPLUG_VISUAL_3D | 0x0902_c001 | 0x0902_c003 => Ok(()),
        0x0900_6001 => r.id(f, "name").map(|_| ()),
        0x0900_6004 | 0x0902_c002 => r.node(f, "node").map(|_| ()),
        0x0900_6005 => r.skip_counted(f, "vec3s", 12).map(|_| ()),
        0x0900_6006 | 0x0900_6009 => r.hex(f, "value").map(|_| ()),
        0x0900_600b => r.skip_counted(f, "records", 32).map(|_| ()),
        0x0900_600d => visual_geometry(r, f, false),
        0x0900_600e => visual_geometry(r, f, true),
        CPLUG_SURFACE => {
            r.id(f, "name")?;
            fast_buffer_nodes(r, f, "nodes")
        }
        0x0902_c004 => visual_vertices(r, f, class),
        0x0906_a001 => {
            if r.bool(f, "has_index_buffer")? != 0 {
                r.feedback(super::classes::feedback_class_id(CPLUG_INDEX_BUFFER).unwrap_or(0));
                index_buffer_stream(r, f)?;
            }
            Ok(())
        }
        0x0901_0005 => r.skip(f, "sprite_params", 24),
        0x0901_0006 => r.hex(f, "atlas_grid").map(|_| ()),
        _ => Err(r.err("visual chunk")),
    }
}

/// Embedded `CPlugIndexBuffer` chunk stream (FV `ParseIndexBufferArchive`).
fn index_buffer_stream(r: &mut Reader, f: &mut F) -> Result<()> {
    loop {
        let c = r.read_u32()?;
        if c == crate::gbx::FACADE {
            return Ok(());
        }
        if c != CPLUG_INDEX_BUFFER {
            return Err(r.err(format!("index buffer chunk {c:08x}")));
        }
        r.hex(f, "format")?;
        r.skip_counted(f, "indices", 2)?;
    }
}

/// Vertex layout from chunk 0x0900600e, needed by chunk 0x0902c004.
#[derive(Clone, Copy, Default)]
pub(super) struct VisualState {
    pub flags: u32,
    pub vertex_count: u32,
}

/// Chunk 0x0900600e, or its older form 0x0900600d without the bitmap packs (GBX.NET `Chunk0900600D`; skin bodies).
fn visual_geometry(r: &mut Reader, f: &mut F, bitmap_packs: bool) -> Result<()> {
    let flags = r.hex(f, "flags")?;
    let tex_streams = r.u32(f, "tex_coord_streams")?;
    let vertex_count = r.u32(f, "vertex_count")?;
    let refs = r.u32(f, "vertex_stream_refs")?;
    if tex_streams > 0x10_0000 || vertex_count > 0x100_0000 || refs != 0 {
        return Err(r.err("visual geometry header"));
    }
    r.list(f, "tex_coords", tex_streams, |r, g| {
        let w = r.hex(g, "kind")?;
        let stride = match w & 0xff {
            0 => 8,
            1 => 12,
            2 => 16,
            k => return Err(r.err(format!("tex coord kind {k}"))),
        };
        r.skip(g, "data", vertex_count as usize * stride)
    })?;
    if flags & 7 != 0 {
        return Err(r.err(format!("visual flags {flags:08x}")));
    }
    r.floats(f, "bounding_box", 6)?;
    if bitmap_packs {
        r.skip_counted(f, "bitmap_packs", 0x14)?;
    }
    r.visual = Some(VisualState {
        flags,
        vertex_count,
    });
    Ok(())
}

fn visual_vertices(r: &mut Reader, f: &mut F, class: u32) -> Result<()> {
    let st = r.visual;
    let Some(st) = st else {
        return Err(r.err("vertices before geometry header"));
    };
    // Sprites store 8 more bytes per vertex.
    let stride = vertex_stride(st.flags) + if class == CPLUG_VISUAL_SPRITE { 8 } else { 0 };
    r.skip(f, "vertices", st.vertex_count as usize * stride as usize)?;
    r.skip_counted(f, "tangents", 4)?;
    r.skip_counted(f, "binormals", 4)?;
    Ok(())
}

/// Storage of one optional vertex attribute in chunk 0x0902c004.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexAttr {
    Absent,
    /// Normal: snorm10 x3 in 4 bytes; colour: BGRA8.
    Packed,
    /// Normal: 3 floats; colour: RGBA as 4 floats.
    Float,
}

/// Vertex record layout: position (12 bytes), normal, colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexLayout {
    pub normal: VertexAttr,
    pub color: VertexAttr,
}

impl VertexLayout {
    /// Flags of chunk 0x0900600e, as GBX.NET `CPlugVisual3D.ReadWriteVertices` reads them: 0x200 makes normal (0x20)
    /// and colour (0x40) optional; without it (older exporters, e.g. skin bodies with flags 0x38) both are always
    /// stored. 0x80 packs the normal, 0x100 the colour. Pack visuals carry 0x380, which gives FV's layout.
    pub fn from_flags(flags: u32) -> VertexLayout {
        let optional = flags & 0x200 != 0;
        let attr = |present: bool, packed: bool| match (present, packed) {
            (false, _) => VertexAttr::Absent,
            (true, true) => VertexAttr::Packed,
            (true, false) => VertexAttr::Float,
        };
        VertexLayout {
            normal: attr(!optional || flags & 0x20 != 0, flags & 0x80 != 0),
            color: attr(!optional || flags & 0x40 != 0, flags & 0x100 != 0),
        }
    }

    /// Byte offset of the colour within a record.
    pub fn color_offset(&self) -> u32 {
        12 + match self.normal {
            VertexAttr::Absent => 0,
            VertexAttr::Packed => 4,
            VertexAttr::Float => 12,
        }
    }

    pub fn stride(&self) -> u32 {
        self.color_offset()
            + match self.color {
                VertexAttr::Absent => 0,
                VertexAttr::Packed => 4,
                VertexAttr::Float => 16,
            }
    }
}

/// Bytes per vertex record of chunk 0x0902c004 ([`VertexLayout::from_flags`]).
pub fn vertex_stride(flags: u32) -> u32 {
    VertexLayout::from_flags(flags).stride()
}

fn surface(r: &mut Reader, f: &mut F) -> Result<()> {
    r.node(f, "geom")?;
    r.counted(f, "materials", |r, g| {
        if r.bool(g, "explicit")? != 0 {
            r.node(g, "material")?;
        } else {
            r.u16(g, "material_id")?;
        }
        Ok(())
    })
}

fn surface_geom(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        CPLUG_SURFACE_GEOM => Ok(()),
        0x0900_f003 => {
            r.id(f, "name")?;
            r.floats(f, "box", 6).map(|_| ())
        }
        0x0900_f004 => {
            r.id(f, "name")?;
            let b = r.floats(f, "box", 6)?;
            // Extra feedback: minimum x of the bounding box.
            r.feedback((b[0] - b[3]).to_bits());
            let kind = r.u32(f, "type")?;
            match kind {
                0 => r.f32(f, "radius").map(|_| ())?,
                1 => r.vec3(f, "extents").map(|_| ())?,
                6 => r.floats(f, "params", 6).map(|_| ())?,
                7 => {
                    if r.u32(f, "mesh_version")? != 3 {
                        return Err(r.err("mesh version"));
                    }
                    r.skip_counted(f, "vertices", 12)?;
                    r.skip_counted(f, "triangles", 32)?;
                    if r.u32(f, "octree_version")? != 3 {
                        return Err(r.err("octree version"));
                    }
                    r.skip_counted(f, "octree", 32)?;
                }
                k => return Err(r.err(format!("surface type {k}"))),
            }
            r.u16(f, "material_id").map(|_| ())
        }
        _ => Err(r.err("surface geom chunk")),
    }
}

fn decorator_tree(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    if c == 0x090a_2001 {
        r.bool(f, "a")?;
        r.bool(f, "surface_from_visual")?;
        return Ok(());
    }
    r.id(f, "tree_id")?;
    if c == 0x090a_2004 || c == 0x090a_2005 {
        r.hex(f, "pre_material")?;
    }
    r.node(f, "material")?;
    if c == CPLUG_DECORATOR_TREE {
        r.node(f, "node")?;
        r.bool(f, "a")?;
        r.bool(f, "surface_from_visual")?;
        return Ok(());
    }
    r.node(f, "visual")?;
    if c <= 0x090a_2005 {
        r.bool(f, "a")?;
        r.bool(f, "surface_from_visual")?;
        return Ok(());
    }
    r.u32(f, "show_condition")?;
    r.u32(f, "visible_condition")?;
    r.bool(f, "visible_to_children")?;
    r.u32(f, "caster_condition")?;
    r.bool(f, "caster_to_children")?;
    r.bool(f, "surface_from_visual")?;
    if c == 0x090a_2008 || c == 0x090a_2009 {
        r.bool(f, "identity_condition")?;
    }
    if c == 0x090a_2009 {
        r.u32(f, "collision_condition")?;
    }
    Ok(())
}

fn gx_light(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0400_1000..=0x0400_1008 => Ok(()),
        0x0400_1009 => {
            r.floats(f, "color", 3)?;
            r.hex(f, "flags")?;
            r.floats(f, "params", 9).map(|_| ())
        }
        GX_LIGHT_AMBIENT => r.floats(f, "ambient", 2).map(|_| ()),
        GX_LIGHT_DIRECTIONAL => r.floats(f, "data", 3).map(|_| ()),
        0x0400_7001 => r.floats(f, "data", 4).map(|_| ()),
        0x0400_7002 => r.floats(f, "data", 6).map(|_| ()),
        0x0400_7003 => r.vec3(f, "color_a").map(|_| ()),
        0x0400_7004 => r.floats(f, "color_b", 4).map(|_| ()),
        // Day 40/18, sunset 4/18 in Stadium: elevation and azimuth in degrees (inferred).
        0x0400_7005 => r.floats(f, "angles_deg", 2).map(|_| ()),
        // Vehicle lights: flare size and bias along z.
        0x0400_3004 => r.floats(f, "flare", 2).map(|_| ()),
        // Word 0 is a small integer (0 or 1), then ten floats; their meaning is only partly known.
        0x0400_2006 => {
            r.u32(f, "ball_mode")?;
            r.floats(f, "ball", 10).map(|_| ())
        }
        // is_ortho, the perspective extents (x -tan, y -tan, 0.5, x +tan; the tangents have ratio 3:1) and 12 bytes
        // of uninitialised padding that differ between files.
        0x0400_a006 => {
            r.u32(f, "is_ortho")?;
            r.floats(f, "frustum", 4)?;
            r.skip(f, "padding", 12)
        }
        // analysis of the original executable: 0x0400b001 reads inner/outer/flare angle (+0x94..+0x9c) and the exponent
        // (+0xa8); 0x0400b002 a flag word (+0x90) and the six floats +0x94..+0xa8.
        0x0400_b001 => r.floats(f, "spot", 4).map(|_| ()),
        0x0400_b002 => {
            r.u32(f, "spot_flags")?;
            r.floats(f, "spot2", 6).map(|_| ())
        }
        _ => Err(r.err("light chunk")),
    }
}

/// `CPlugLight` chunk 0x0901d002: version, the embedded `CGxLight*` (class id, then its chunks up to
/// the end marker), function, flare bitmap, projector bitmap and a flag word.
fn plug_light(r: &mut Reader, f: &mut F) -> Result<()> {
    r.u32(f, "version")?;
    let class = r.hex(f, "light_class")?;
    if !matches!(
        class,
        GX_LIGHT_POINT | GX_LIGHT_BALL | GX_LIGHT_FRUSTUM | GX_LIGHT_SPOT
    ) {
        return Err(r.err(format!("embedded light class {class:08x}")));
    }
    r.embedded(f, "gx_light", class)?;
    r.node(f, "func_light")?;
    r.node(f, "bitmap_flare")?;
    r.node(f, "bitmap_projector")?;
    r.hex(f, "flags").map(|_| ())
}

// --- Sounds (layouts from tmf-audio `desc.rs`, measured on the loose Highland files) ---

fn sound(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0900_1001 => {
            r.hex(f, "value")?;
            r.node(f, "node").map(|_| ())
        }
        0x0901_a000 | 0x0901_a002 => r.node(f, "sample").map(|_| ()),
        // 0x001, 0x003..0x00a: sound chunks of the original (decoded for tmf-menu).
        0x0901_a001 => Ok(()),
        0x0901_a003 => {
            r.floats(f, "params", 2)?;
            r.u32(f, "a")?;
            r.u32(f, "b")?;
            r.u32(f, "c").map(|_| ())
        }
        0x0901_a004..=0x0901_a006 => {
            r.u32(f, "a")?;
            r.bool(f, "flag")?;
            if c >= 0x0901_a005 {
                r.u32(f, "b")?;
            }
            if c == 0x0901_a006 {
                r.u32(f, "c")?;
            }
            Ok(())
        }
        0x0901_a007 | 0x0901_a008 => {
            for name in ["a", "b", "c", "d"] {
                r.u32(f, name)?;
            }
            Ok(())
        }
        0x0901_a009 => {
            r.u32(f, "a")?;
            r.f32(f, "volume")?;
            r.bool(f, "flag_a")?;
            r.bool(f, "flag_b")?;
            r.u32(f, "b").map(|_| ())
        }
        0x0901_a00a => r.floats(f, "params", 11).map(|_| ()),
        0x0901_a00b | 0x0901_a00d => r.floats(f, "params", 5).map(|_| ()),
        0x0901_a00c => r.floats(f, "params", 11).map(|_| ()),
        CPLUG_SOUND_ENGINE => r.nodes(f, "components"),
        0x0908_e002 => {
            r.f32(f, "max_rpm")?;
            // Eight curves, no count stored (loose Highland file and all pack copies).
            for _ in 0..8 {
                r.embedded(f, "curve", CFUNC_KEYS_REAL)?;
            }
            Ok(())
        }
        CPLUG_SOUND_SURFACE => {
            r.f32(f, "range")?;
            let n = r.count(64)?;
            r.list(f, "slots", n, |r, g| {
                r.node(g, "impact_small")?;
                r.node(g, "impact_big")?;
                r.node(g, "texture")?;
                r.node(g, "skid").map(|_| ())
            })
        }
        0x0905_e001 => r.skip(f, "data", 8),
        CPLUG_SOUND_ENGINE_COMPONENT => {
            r.node(f, "sample")?;
            r.hex(f, "flags")?;
            r.f32(f, "volume")?;
            r.floats(f, "fade", 4)?;
            r.floats(f, "pitch", 2)?;
            r.floats(f, "pitch_range", 2).map(|_| ())
        }
        _ => Err(r.err("sound chunk")),
    }
}

fn func_keys_real(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0500_2001 => float_buffer(r, f, "x"),
        0x0500_2003 => r.hex(f, "id").map(|_| ()),
        0x0501_a001 => {
            float_buffer(r, f, "y")?;
            r.u32(f, "mode").map(|_| ())
        }
        _ => Err(r.err("keys chunk")),
    }
}

fn keys_natural_known(c: u32) -> bool {
    matches!(c, 0x0500_2000..=0x0500_2003 | 0x0503_0000)
}

/// FV `CFuncKeysNaturalArchivePayload`: key times, `x` in seconds of the animation clock.
fn func_keys_natural(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0500_2000 => r.string(f, "name").map(|_| ()),
        0x0500_2001 | 0x0503_0000 => float_buffer(r, f, "x"),
        0x0500_2002 => r.floats(f, "range", 2).map(|_| ()),
        0x0500_2003 => r.id(f, "id").map(|_| ()),
        _ => Err(r.err("keys natural chunk")),
    }
}

/// FV `CFuncTreeSubVisualSequenceArchivePayload`: the plug value (period, phase, ...), the sequence
/// id and the key times that select the sub-visual frames.
fn func_sub_visual_sequence(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0500_2000..=0x0500_2003 => func_keys_natural(r, f, c),
        0x0500_b000 => r.floats(f, "plug", 1).map(|_| ()),
        0x0500_b001 => {
            r.floats(f, "plug", 1)?;
            r.id(f, "name").map(|_| ())
        }
        0x0500_b002 => r.floats(f, "plug", 2).map(|_| ()),
        0x0500_b003 => r.floats(f, "plug", 3).map(|_| ()),
        0x0500_b004 => r.floats(f, "plug", 4).map(|_| ()),
        0x0500_b005 => {
            r.floats(f, "plug", 4)?;
            r.id(f, "name").map(|_| ())
        }
        0x0503_1000 => r.embedded(f, "keys", CFUNC_KEYS_NATURAL),
        0x0503_1001 => r.id(f, "sequence").map(|_| ()),
        0x0503_1002 => r.node(f, "keys").map(|_| ()),
        0x0503_1003 => r.floats(f, "range", 3).map(|_| ()),
        _ => Err(r.err("sub visual sequence chunk")),
    }
}

fn float_buffer(r: &mut Reader, f: &mut F, name: &'static str) -> Result<()> {
    let n = r.count(0x10_0000)? as usize;
    if n <= 256 {
        r.floats(f, name, n).map(|_| ())
    } else {
        r.skip(f, name, n * 4)
    }
}

// --- Shader functions (texture coordinate animation), measured on the 72 loose FuncShader files ---

fn func_shader(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0500_b005 => {
            r.f32(f, "period")?;
            r.f32(f, "phase")?;
            r.u32(f, "a")?;
            r.u32(f, "b")?;
            r.id(f, "name").map(|_| ())
        }
        CFUNC_SHADERS => r.nodes(f, "layers"),
        0x0501_5005 => {
            r.string(f, "name")?;
            r.u32(f, "kind").map(|_| ())
        }
        0x0501_500a | 0x0501_500d | 0x0501_5013 => r.floats(f, "params", 6).map(|_| ()),
        0x0501_5009 | 0x0501_5014 => r.floats(f, "params", 4).map(|_| ()),
        0x0501_5015 => {
            r.u32(f, "a")?;
            r.u32(f, "b")?;
            r.u32(f, "c")?;
            r.hex(f, "d").map(|_| ())
        }
        0x0501_5016 => r.u32(f, "value").map(|_| ()),
        // CFuncTreeRotate: unit axis, then two reals (observed 0 and 2 pi).
        0x0501_e001 => {
            r.vec3(f, "axis")?;
            r.floats(f, "params", 2).map(|_| ())
        }
        _ => Err(r.err("func shader chunk")),
    }
}
