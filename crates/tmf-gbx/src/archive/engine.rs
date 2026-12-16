//! Chunk parsers for engine classes outside `CPlug*`/`CGame*` (`CFunc*`, `CMotion*`, `CHms*`).
//!
//! Layouts taken from each class's chunk serialisation in the original; field names from the
//! class reflection tables. Archive primitives:
//! node pointer = [`Reader::node`], file reference = [`Reader::fid`],
//! id (lookback string) = [`Reader::id`]. A chunk that delegates to another chunk of the same class reads the
//! other chunk first.

use super::classes::ids::*;
use super::plug::fast_buffer_nodes;
use super::{F, Reader};
use crate::Result;

pub(super) fn has_parser(class: u32) -> bool {
    matches!(
        class,
        CFUNC_WEATHER
            | CFUNC_CLOUDS
            | CMOTION_MANAGER_WEATHERS
            | CHMS_PACK_LIGHT_MAP
            | CHMS_PACK_LIGHT_MAP_MOOD
            | CHMS_AMBIENT_OCC
            | CSCENE_MOBIL
            | CSCENE_OBJECT_LINK
            | CHMS_ITEM
            | CMOTION_EMITTER_PARTICLES
    ) || super::particle::has_parser(class)
        || super::vehicle_struct::has_parser(class)
}

pub(super) fn known_chunk(class: u32, c: u32) -> bool {
    match class {
        // 0x10, 0x12 and 0x15 (inline CFuncClouds) are not used by any installed file.
        CFUNC_WEATHER => {
            (0x0503_4000..=0x0503_4017).contains(&c)
                && !matches!(c, 0x0503_4010 | 0x0503_4012 | 0x0503_4015)
        }
        CFUNC_CLOUDS => (0x0503_a000..=0x0503_a004).contains(&c),
        CMOTION_MANAGER_WEATHERS => (0x0805_3000..=0x0805_3001).contains(&c),
        CHMS_PACK_LIGHT_MAP => (0x0602_1000..=0x0602_1004).contains(&c),
        CHMS_PACK_LIGHT_MAP_MOOD => c == 0x0602_3000,
        CHMS_AMBIENT_OCC => c == 0x0602_6000,
        CMOTION_EMITTER_PARTICLES => c == 0x0800_1000 || c == 0x0805_8002,
        CSCENE_MOBIL => (0x0a00_5000..=0x0a00_5004).contains(&c) || (0x0a01_1000..=0x0a01_1006).contains(&c),
        // 0x003…0x008 (older flag layouts) are not decoded yet.
        CHMS_ITEM => matches!(c, 0x0600_3000..=0x0600_3002 | 0x0600_3009..=0x0600_3011),
        CSCENE_OBJECT_LINK => (0x0a01_4000..=0x0a01_4003).contains(&c),
        _ if super::vehicle_struct::has_parser(class) => super::vehicle_struct::known_chunk(class, c),
        _ => super::particle::known_chunk(class, c),
    }
}

pub(super) fn parse_chunk(r: &mut Reader, f: &mut F, class: u32, c: u32) -> Result<()> {
    match class {
        CFUNC_WEATHER => func_weather(r, f, c),
        CFUNC_CLOUDS => func_clouds(r, f, c),
        CMOTION_MANAGER_WEATHERS => {
            fast_buffer_nodes(r, f, "func_weathers")?;
            if c == 0x0805_3001 {
                r.node(f, "bitmap_specular_dir")?;
            }
            Ok(())
        }
        CHMS_PACK_LIGHT_MAP => pack_light_map(r, f, c),
        CSCENE_MOBIL => scene_mobil(r, f, c),
        CHMS_ITEM => hms_item(r, f, c),
        CSCENE_OBJECT_LINK => scene_object_link(r, f, c),
        CMOTION_EMITTER_PARTICLES => motion_emitter_particles(r, f, c),
        // Used by the lightmap mood when it updates its GPU global constants.
        CHMS_PACK_LIGHT_MAP_MOOD => {
            r.f32(f, "f0")?;
            r.f32(f, "f1")?;
            r.f32(f, "amb_min")?;
            r.f32(f, "amb_max")?;
            r.f32(f, "dir_scale").map(|_| ())
        }
        // `TMOAmbOcc<Mood>.AmbientOcc.Gbx`, 57 bytes in every pack. `gain` is 1.5 (Day), 1.6 (Sunrise), 2.0 (Sunset)
        // [Q: values]; `a` is 0.024 and `n` 21 in all; the colour is not interpreted yet.
        CHMS_AMBIENT_OCC => {
            r.f32(f, "a")?;
            r.f32(f, "gain")?;
            r.u32(f, "n")?;
            r.floats(f, "color", 3).map(|_| ())
        }
        _ if super::vehicle_struct::has_parser(class) => super::vehicle_struct::parse_chunk(r, f, class, c),
        _ => super::particle::parse_chunk(r, f, class, c),
    }
}

/// `CMotionEmitterParticles` inline in a menu quad (`TrackManiaDialogsUnited.Menu.Gbx`, medal
/// smoke). Inferred from that single node alone: the counts and flags may hide
/// optional parts.
fn motion_emitter_particles(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        // CMotion: observed -1 only.
        0x0800_1000 => r.node(f, "motion_node").map(|_| ()),
        _ => {
            r.node(f, "model")?;
            r.u32(f, "a")?;
            r.u32(f, "b")?;
            r.u32(f, "c")?;
            r.floats(f, "location", 12)?;
            r.floats(f, "params", 6)?;
            r.floats(f, "color", 4)?;
            r.u32(f, "d").map(|_| ())
        }
    }
}

/// Global fog: 28 raw bytes.
fn fogs(r: &mut Reader, f: &mut F, n: u32) -> Result<()> {
    r.list(f, "fogs", n, |r, g| {
        r.floats(g, "rgb", 3)?;
        r.f32(g, "linear_start")?;
        r.f32(g, "linear_end")?;
        r.f32(g, "exp_density")?;
        r.hex(g, "flags").map(|_| ())
    })
}

fn sky_sea_pairs(r: &mut Reader, f: &mut F) -> Result<()> {
    r.list(f, "materials", 4, |r, g| {
        r.fid(g, "sky")?;
        r.fid(g, "sea").map(|_| ())
    })
}

fn light_images(r: &mut Reader, f: &mut F) -> Result<()> {
    r.fid(f, "image_light_amb")?;
    r.fid(f, "image_light_dir_sun").map(|_| ())
}

/// Weather function chunks.
fn func_weather(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0503_4000 => {
            r.id(f, "name")?;
            r.list(f, "materials_sky", 4, |r, g| r.fid(g, "material").map(|_| ()))?;
            r.fid(f, "material_sea")?;
            light_images(r, f)?;
            fogs(r, f, 1)?;
            r.floats(f, "reals_c4", 3).map(|_| ())
        }
        0x0503_4001 => {
            func_weather(r, f, 0x0503_4000)?;
            r.bool(f, "unused").map(|_| ())
        }
        0x0503_4002 => {
            r.id(f, "name")?;
            sky_sea_pairs(r, f)?;
            light_images(r, f)?;
            fogs(r, f, 1)?;
            r.floats(f, "reals_c4", 3)?;
            r.bool(f, "unused").map(|_| ())
        }
        0x0503_4003 => {
            func_weather(r, f, 0x0503_4002)?;
            r.f32(f, "camera_far_z").map(|_| ())
        }
        0x0503_4004 | 0x0503_4005 => {
            r.id(f, "name")?;
            sky_sea_pairs(r, f)?;
            fogs(r, f, 2)?;
            light_images(r, f)?;
            r.floats(f, "reals_c4", 3)?;
            r.bool(f, "unused")?;
            r.f32(f, "camera_far_z").map(|_| ())
        }
        0x0503_4006 => {
            r.floats(f, "sea_vec2_e8", 2)?;
            r.floats(f, "ldir_spec_intens", 2)?;
            r.floats(f, "ldir_spec_power", 2)?;
            r.floats(f, "sea_water_color_night", 3)?;
            r.floats(f, "sea_water_color_day", 3).map(|_| ())
        }
        0x0503_4007 => Ok(()),
        0x0503_4008 => {
            func_weather(r, f, 0x0503_4005)?;
            r.fid(f, "bitmap_rain").map(|_| ())
        }
        0x0503_4009 => {
            func_weather(r, f, 0x0503_4008)?;
            r.fid(f, "scene_fx").map(|_| ())
        }
        0x0503_400a | 0x0503_400e => {
            fogs(r, f, 2)?;
            r.id(f, "name")?;
            light_images(r, f)?;
            if c == 0x0503_400e {
                r.fid(f, "image_light_dir_moon")?;
                r.fid(f, "bitmap_flare_sun")?;
                r.fid(f, "bitmap_flare_moon")?;
                r.f32(f, "flare_angular_size_sun")?;
                r.f32(f, "flare_angular_size_moon")?;
            }
            r.floats(f, "reals_c4", 3)?;
            if c == 0x0503_400a {
                r.bool(f, "unused")?;
            }
            r.f32(f, "camera_far_z")?;
            r.fid(f, "bitmap_rain")?;
            r.fid(f, "scene_fx").map(|_| ())
        }
        0x0503_400b => {
            r.list(f, "materials_sky", 4, |r, g| r.fid(g, "material").map(|_| ()))?;
            r.fid(f, "material_sea0")?;
            r.fid(f, "material_sea1").map(|_| ())
        }
        0x0503_400c => {
            func_weather(r, f, 0x0503_400a)?;
            r.fid(f, "image_light_dir_moon").map(|_| ())
        }
        0x0503_400d => {
            func_weather(r, f, 0x0503_4006)?;
            r.floats(f, "sea_reflec_intens", 6).map(|_| ())
        }
        0x0503_400f => r.fid(f, "image_light_dir_dbl_sided").map(|_| ()),
        0x0503_4011 => r.fid(f, "bitmap_sky_grad_v").map(|_| ()),
        0x0503_4013 => r.fid(f, "image_fog_color").map(|_| ()),
        0x0503_4014 => r.fid(f, "image_sea_color").map(|_| ()),
        0x0503_4016 => r.node(f, "func_clouds").map(|_| ()),
        0x0503_4017 => r.node(f, "fog_blender").map(|_| ()),
        _ => Err(r.err("func weather chunk")),
    }
}

/// Cloud function chunks.
fn func_clouds(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0503_a000 => {
            let n = r.count(0x1_0000)?;
            r.list(f, "images", n, |r, g| r.fid(g, "image").map(|_| ()))?;
            r.f32(f, "real_3c")?;
            r.f32(f, "real_4c")?;
            r.fid(f, "fid_14")?;
            r.fid(f, "fid_1c")?;
            r.u32(f, "nat_54").map(|_| ())
        }
        // The game multiplies the value by 1.94384 after reading 0x0503a001.
        0x0503_a001 | 0x0503_a004 => {
            func_clouds(r, f, 0x0503_a000)?;
            r.f32(f, "real_50").map(|_| ())
        }
        0x0503_a002 => {
            let n = r.count(0x1_0000)?;
            r.list(f, "record_units", n, |r, g| r.floats(g, "value", 2).map(|_| ()))
        }
        0x0503_a003 => {
            r.u32(f, "nat_30")?;
            r.floats(f, "reals_34", 2).map(|_| ())
        }
        _ => Err(r.err("func clouds chunk")),
    }
}

/// Pack lightmap chunks.
fn pack_light_map(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0602_1000 | 0x0602_1004 => {
            r.node(f, "pre_light_gen")?;
            r.node(f, "cube_ambient")?;
            let pairs = if c == 0x0602_1000 { 4 } else { 5 };
            r.list(f, "shader_pairs", pairs, |r, g| {
                r.fid(g, "add")?;
                r.fid(g, "accum").map(|_| ())
            })?;
            r.fid(f, "accum0")?;
            r.fid(f, "accum1")?;
            r.node(f, "accum_norm").map(|_| ())
        }
        0x0602_1001 => r.node(f, "points_in_sphere").map(|_| ()),
        0x0602_1002 => r.fid(f, "light_from_map").map(|_| ()),
        0x0602_1003 => r.node(f, "mood").map(|_| ()),
        _ => Err(r.err("pack light map chunk")),
    }
}

/// Scene object chunks.
fn scene_object(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0a00_5000 => Ok(()),
        0x0a00_5001 => r.id(f, "name").map(|_| ()),
        0x0a00_5002 => r.bool(f, "unused").map(|_| ()),
        0x0a00_5003 => r.node(f, "node").map(|_| ()),
        0x0a00_5004 => r.u32(f, "unused_nat").map(|_| ()),
        _ => Err(r.err("scene object chunk")),
    }
}

/// Scene mobil chunks; 0x000...0x002 read nothing.
fn scene_mobil(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0a01_1000..=0x0a01_1002 => Ok(()),
        0x0a01_1003 => {
            // Fast array of nodes: count, then one node pointer each (no version).
            let n = r.u32(f, "count")?;
            r.list(f, "objects", n, |r, f| r.node(f, "object").map(|_| ()))
        }
        0x0a01_1004 => r.node(f, "unused").map(|_| ()),
        // `m_Item->Archive(ar)`: a whole `CHmsItem` body.
        0x0a01_1005 => r.embedded(f, "item", CHMS_ITEM),
        0x0a01_1006 => r.node(f, "message_handler").map(|_| ()),
        _ => scene_object(r, f, c),
    }
}

/// Scene object link chunks. Location: 3x3 rotation, then translation.
fn scene_object_link(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0a01_4000 => {
            r.node(f, "object")?;
            r.floats(f, "location", 12)?;
            r.bool(f, "flag").map(|_| ())
        }
        // Flag set: mobil pointer, version 0; else a plain node reference.
        0x0a01_4001 => {
            if r.bool(f, "has_mobil")? != 0 {
                r.node(f, "mobil")?;
                // Read by the linked mobil's own archive call (vtable +200); meaning not decoded.
                r.u32(f, "link_version")?;
                r.id(f, "link_id0")?;
                r.id(f, "link_id1")?;
                r.hex(f, "link_nat")?;
            } else {
                r.node(f, "object")?;
            }
            r.floats(f, "location", 12)?;
            r.bool(f, "flag").map(|_| ())
        }
        0x0a01_4002 => {
            r.id(f, "socket")?;
            r.bool(f, "flag1")?;
            r.bool(f, "flag2").map(|_| ())
        }
        0x0a01_4003 => r.id(f, "socket").map(|_| ()),
        _ => Err(r.err("scene object link chunk")),
    }
}

/// Item chunks. Flag words are kept raw.
fn hms_item(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0600_3000 => {
            r.u32(f, "nat")?;
            r.bool(f, "collision_group")?;
            r.bool(f, "contact_interest")?;
            r.bool(f, "dynamic_type").map(|_| ())
        }
        0x0600_3001 => r.node(f, "solid").map(|_| ()),
        0x0600_3002 => {
            let n = r.u32(f, "count")?;
            r.list(f, "nods", n, |r, f| r.node(f, "nod").map(|_| ()))
        }
        0x0600_3009 => r.hex(f, "flags").map(|_| ()),
        0x0600_300a => {
            r.hex(f, "flags0")?;
            r.hex(f, "flags1").map(|_| ())
        }
        0x0600_300b..=0x0600_3011 => {
            r.hex(f, "flags0")?;
            r.hex(f, "flags1")?;
            r.u16(f, "shadow_tex_count").map(|_| ())
        }
        _ => Err(r.err("hms item chunk (0x003..0x008 not decoded)")),
    }
}
