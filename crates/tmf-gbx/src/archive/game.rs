//! Chunk parsers for `CGame*` classes. Collector and block info layouts ported from
//! ForeverValidator (`static_solid_archive_blockinfo_reader.cpp`, MIT); decoration classes
//! measured on the installed packs.

use super::classes::ids::*;
use super::{F, Reader};
use crate::Result;

const CGAME_CTN_ZONE_FLAT: u32 = 0x0305_d000;
const CGAME_CTN_ZONE_FRONTIER: u32 = 0x0305_e000;

fn is_block_info(class: u32) -> bool {
    matches!(
        class,
        CGAME_CTN_BLOCK_INFO
            | CGAME_CTN_BLOCK_INFO_FLAT
            | CGAME_CTN_BLOCK_INFO_FRONTIER
            | CGAME_CTN_BLOCK_INFO_CLASSIC
            | CGAME_CTN_BLOCK_INFO_ROAD
            | CGAME_CTN_BLOCK_INFO_CLIP
            | CGAME_CTN_BLOCK_INFO_SLOPE
            | CGAME_CTN_BLOCK_INFO_PYLON
            | CGAME_CTN_BLOCK_INFO_RECT_ASYM
            | CGAME_CTN_BLOCK
    )
}

fn is_collector(class: u32) -> bool {
    is_block_info(class) || class == CGAME_CTN_DECORATION
}

pub(super) fn has_parser(class: u32) -> bool {
    is_collector(class)
        || matches!(
            class,
            CGAME_CTN_BLOCK_UNIT_INFO
                | CGAME_SKIN
                | CGAME_CTN_DECORATION_AUDIO
                | CGAME_CTN_DECORATION_MOOD
                | CGAME_CTN_DECORATION_SIZE
                | CGAME_CTN_ZONE_FLAT
                | CGAME_CTN_ZONE_FRONTIER
                | CSCENE_LIGHT
                | CHMS_LIGHT
        )
}

pub(super) fn known_chunk(class: u32, c: u32) -> bool {
    if is_collector(class)
        && matches!(c, 0x0301_a006 | 0x0301_a007 | 0x0301_a009 | 0x0301_a00a | 0x0301_a00b)
    {
        return true;
    }
    if is_block_info(class) {
        return (0x0304_e000..=0x0304_e00f).contains(&c)
            || (class == CGAME_CTN_BLOCK_INFO_ROAD && c == CGAME_CTN_BLOCK_INFO_ROAD)
            || (class == CGAME_CTN_BLOCK_INFO_CLIP && c == 0x0305_3002)
            || (class == CGAME_CTN_BLOCK_INFO_PYLON && c == CGAME_CTN_BLOCK_INFO_PYLON);
    }
    match class {
        CGAME_CTN_BLOCK_UNIT_INFO => matches!(c, 0x0303_6000 | 0x0303_6001 | 0x0303_6003..=0x0303_6005),
        CGAME_CTN_DECORATION => (0x0303_8011..=0x0303_8016).contains(&c),
        CGAME_SKIN => (0x0303_1000..=0x0303_1004).contains(&c),
        CGAME_CTN_DECORATION_SIZE => (0x0303_b000..=0x0303_b001).contains(&c),
        CGAME_CTN_DECORATION_MOOD => (0x0303_a000..=0x0303_a005).contains(&c),
        CGAME_CTN_DECORATION_AUDIO => (0x0303_9000..=0x0303_9002).contains(&c),
        CGAME_CTN_ZONE_FLAT | CGAME_CTN_ZONE_FRONTIER if matches!(c, 0x0305_c001..=0x0305_c003 | 0x0305_c005) => true,
        CGAME_CTN_ZONE_FLAT => matches!(c, CGAME_CTN_ZONE_FLAT | 0x0305_d001),
        CGAME_CTN_ZONE_FRONTIER => matches!(c, CGAME_CTN_ZONE_FRONTIER | 0x0305_e001),
        CSCENE_LIGHT => matches!(c, 0x0a00_5001 | 0x0a00_5003 | 0x0a00_9000 | CSCENE_LIGHT),
        CHMS_LIGHT => c == 0x0600_c003,
        _ => false,
    }
}

pub(super) fn parse_chunk(r: &mut Reader, f: &mut F, class: u32, c: u32) -> Result<()> {
    if (0x0301_a000..=0x0301_afff).contains(&c) {
        return collector(r, f, c);
    }
    if is_block_info(class) {
        return block_info(r, f, c);
    }
    match class {
        CGAME_CTN_BLOCK_UNIT_INFO => block_unit_info(r, f, c),
        CGAME_CTN_DECORATION => decoration(r, f, c),
        CGAME_SKIN => skin(r, f, c),
        CGAME_CTN_DECORATION_SIZE => decoration_size(r, f, c),
        CGAME_CTN_DECORATION_MOOD => decoration_mood(r, f, c),
        CGAME_CTN_DECORATION_AUDIO => decoration_audio(r, f, c),
        CGAME_CTN_ZONE_FLAT | CGAME_CTN_ZONE_FRONTIER => zone(r, f, c),
        CSCENE_LIGHT | CHMS_LIGHT => scene_light(r, f, c),
        _ => Err(r.err(format!("no parser for chunk {c:08x}"))),
    }
}

/// Terrain zones (ForeverValidator `replay_collection_zone_sources.cpp`).
fn zone(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0305_c001 | 0x0305_c002 => {
            r.u32(f, "a")?;
            r.id(f, "name")?;
            r.u32(f, "type")?;
            if c == 0x0305_c001 {
                r.nodes(f, "nodes")?;
            }
            Ok(())
        }
        0x0305_c003 => {
            r.u32(f, "height")?;
            r.id(f, "name")?;
            r.id(f, "basic_zone")?;
            r.u32(f, "type").map(|_| ())
        }
        0x0305_c005 => r.u32(f, "has_water").map(|_| ()),
        CGAME_CTN_ZONE_FLAT | 0x0305_d001 => {
            r.node(f, "block")?;
            r.node(f, "clip")?;
            r.node(f, "road")?;
            if c == 0x0305_d001 {
                r.node(f, "pylon")?;
            }
            Ok(())
        }
        CGAME_CTN_ZONE_FRONTIER | 0x0305_e001 => {
            r.node(f, "block")?;
            r.id(f, "parent")?;
            r.id(f, "child").map(|_| ())
        }
        _ => Err(r.err("zone chunk")),
    }
}

fn collector(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0301_a006 => r.hex(f, "value").map(|_| ()),
        0x0301_a007 => r.skip(f, "data", 24),
        0x0301_a009 => {
            r.string(f, "page_name")?;
            if r.bool(f, "has_icon_fid")? != 0 {
                r.node(f, "icon")?;
            }
            r.id(f, "parent_collector_id").map(|_| ())
        }
        0x0301_a00a => r.id(f, "id").map(|_| ()),
        0x0301_a00b => {
            r.id(f, "name")?;
            r.id(f, "collection")?;
            r.id(f, "author").map(|_| ())
        }
        _ => Err(r.err("collector chunk")),
    }
}

fn block_info(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        CGAME_CTN_BLOCK_INFO | 0x0304_e001 | 0x0304_e004 | 0x0304_e005 | 0x0304_e008 => {
            r.id(f, "name")?;
            r.skip(f, "a", 20)?;
            r.hex(f, "b")?;
            r.node(f, "mobil_root")?;
            r.nodes(f, "ground_units")?;
            r.nodes(f, "air_units")?;
            mobil_variants(r, f, "ground_mobils")?;
            mobil_variants(r, f, "air_mobils")?;
            if matches!(c, 0x0304_e004 | 0x0304_e005 | 0x0304_e008) {
                r.skip(f, "nat8_natural_nat16", 7)?;
            }
            if matches!(c, 0x0304_e005 | 0x0304_e008) {
                r.u16(f, "nat16")?;
            }
            if c == 0x0304_e008 {
                r.string(f, "text")?;
            }
            Ok(())
        }
        0x0304_e002 | 0x0304_e003 | 0x0304_e006 | 0x0304_e007 | 0x0304_e00a | 0x0304_e00b => {
            Ok(())
        }
        0x0304_e009 | 0x0304_e00d | 0x0304_e00f => r.hex(f, "value").map(|_| ()),
        0x0304_e00c => r.floats(f, "isos", 24).map(|_| ()),
        0x0304_e00e => {
            r.hex(f, "value")?;
            r.node(f, "a")?;
            r.node(f, "b")?;
            r.node(f, "c").map(|_| ())
        }
        CGAME_CTN_BLOCK_INFO_ROAD => r.node(f, "road").map(|_| ()),
        0x0305_3002 => r.id(f, "clip_id").map(|_| ()),
        CGAME_CTN_BLOCK_INFO_PYLON => {
            r.node(f, "a")?;
            r.node(f, "b")?;
            r.node(f, "c").map(|_| ())
        }
        _ => Err(r.err("block info chunk")),
    }
}

fn mobil_variants(r: &mut Reader, f: &mut F, name: &'static str) -> Result<()> {
    r.counted(f, name, |r, g| r.nodes(g, "mobils"))
}

/// Skin chunks and the skin's internal archive. A skin maps short names (`LightSun`) to
/// default files; a mood's remap folder
/// can replace them.
fn skin(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0303_1000..=0x0303_1002 => {
            if c == 0x0303_1002 {
                r.string(f, "directory")?;
            }
            let n = r.count(0x1_0000)?;
            let names = r.count(0x1_0000)?;
            if names != n {
                return Err(r.err(format!("skin: {n} fids, {names} names")));
            }
            if c == 0x0303_1002 && r.count(0x1_0000)? != n {
                return Err(r.err("skin: class count"));
            }
            r.list(f, "entries", n, |r, g| {
                r.fid(g, "fid")?;
                r.string(g, "name")?;
                if c == 0x0303_1002 {
                    r.hex(g, "class")?;
                }
                Ok(())
            })
        }
        0x0303_1003 => {
            r.string(f, "string_24")?;
            r.string(f, "string_2c").map(|_| ())
        }
        0x0303_1004 => {
            let v = r.u8(f, "version")?;
            r.string(f, "directory")?;
            if v >= 1 {
                r.string(f, "string_24")?;
                r.string(f, "string_2c")?;
            }
            let n = r.u8(f, "count")?;
            r.list(f, "entries", n.into(), |r, g| {
                r.hex(g, "class")?;
                r.string(g, "name")?;
                if v >= 3 {
                    if r.strict_bool(g, "is_fid")? {
                        r.fid(g, "fid")?;
                    } else {
                        r.string(g, "folder")?;
                    }
                } else {
                    r.string(g, "path")?;
                }
                if v >= 2 {
                    r.bool(g, "flag")?;
                }
                Ok(())
            })?;
            if v >= 4 {
                r.string(f, "string_1c")?;
            }
            Ok(())
        }
        _ => Err(r.err("skin chunk")),
    }
}

fn block_unit_info(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0303_6000 => {
            r.skip(f, "data", 24)?;
            r.nodes(f, "sources")
        }
        0x0303_6001 => {
            r.id(f, "surface")?;
            r.skip(f, "offset", 8)
        }
        0x0303_6003 => {
            r.node(f, "replacement")?;
            r.id(f, "junction")?;
            r.skip(f, "data", 8)
        }
        0x0303_6004 => r.hex(f, "helper_mask").map(|_| ()),
        0x0303_6005 => r.id(f, "terrain_modifier").map(|_| ()),
        _ => Err(r.err("block unit info chunk")),
    }
}

fn decoration(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    let name = match c {
        0x0303_8011 => "size",
        0x0303_8012 => "audio",
        0x0303_8013 => "mood",
        0x0303_8014 => "deco_solid",
        0x0303_8015 => "terrain_modifier_covered",
        0x0303_8016 => "terrain_modifier_base",
        _ => return Err(r.err("decoration chunk")),
    };
    r.node(f, name).map(|_| ())
}

// Decoration size and audio: layouts measured on all installed files, names guessed.

fn decoration_size(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        CGAME_CTN_DECORATION_SIZE => {
            r.hex(f, "a")?;
            r.hex(f, "b")?;
            r.floats(f, "reals", 2)?;
            r.hex(f, "c").map(|_| ())
        }
        0x0303_b001 => {
            r.hex(f, "a")?;
            r.u32(f, "size_x")?;
            r.u32(f, "size_y")?;
            r.u32(f, "size_z")?;
            r.node(f, "scene").map(|_| ())
        }
        _ => Err(r.err("decoration size chunk")),
    }
}

/// Decoration mood chunks (including the encrypted one); names from the reflection table.
fn decoration_mood(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        CGAME_CTN_DECORATION_MOOD => {
            r.f32(f, "latitude")?;
            r.f32(f, "longitude")?;
            r.f32(f, "delta_gmt")?;
            // ms since midnight, e.g. 21600000 = 06:00.
            r.u32(f, "time_sun_rise")?;
            r.u32(f, "time_sun_fall").map(|_| ())
        }
        0x0303_a001 => {
            r.f32(f, "remapped_start_day_time")?;
            r.node(f, "remapping")?;
            r.string(f, "remap_folder").map(|_| ())
        }
        0x0303_a002 => {
            r.u32(f, "shadow_count_car_human")?;
            r.u32(f, "shadow_count_car_opponent")?;
            r.f32(f, "shadow_car_intensity")?;
            r.bool(f, "shadow_scene")?;
            r.bool(f, "background_is_locally_lighted").map(|_| ())
        }
        0x0303_a003 => r.bool(f, "unused").map(|_| ()),
        0x0303_a004 => r.fid(f, "pack_light_map").map(|_| ()),
        0x0303_a005 => r.node(f, "ambient_occlusion").map(|_| ()),
        _ => Err(r.err("decoration mood chunk")),
    }
}

fn decoration_audio(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        CGAME_CTN_DECORATION_AUDIO => {
            r.counted(f, "sounds", |r, g| {
                r.id(g, "name")?;
                r.node(g, "sound").map(|_| ())
            })?;
            r.counted(f, "musics", |r, g| {
                r.id(g, "name")?;
                r.node(g, "music").map(|_| ())
            })
        }
        0x0303_9001 => {
            r.node(f, "a")?;
            r.node(f, "b").map(|_| ())
        }
        0x0303_9002 => r.f32(f, "volume").map(|_| ()),
        _ => Err(r.err("decoration audio chunk")),
    }
}

/// `CSceneLight` (e.g. `Media\Moods\<mood>\Directional.SceneLight.Gbx`): an embedded
/// `CHmsLight` that holds the `GxLight`. Measured on the installed files.
fn scene_light(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0a00_5001 => r.id(f, "name").map(|_| ()),
        0x0a00_5003 => r.node(f, "node").map(|_| ()),
        0x0a00_9000 => r.u32(f, "value").map(|_| ()),
        CSCENE_LIGHT => r.embedded(f, "hms_light", CHMS_LIGHT),
        0x0600_c003 => {
            r.hex(f, "flags")?;
            r.node(f, "light")?;
            r.node(f, "flare")?;
            r.node(f, "node").map(|_| ())
        }
        _ => Err(r.err("scene light chunk")),
    }
}
