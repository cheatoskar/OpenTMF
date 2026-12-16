//! Chunk parsers for `CSceneVehicleStruct` (`Vehicles\VehicleStructs\*.VehicleStruct.Gbx`) and the
//! nodes it holds inline: `CSceneVehicleMaterialGroup` (surface lists) and
//! `CSceneVehicleEmitter` (which particle model runs at which wheel, when and how strongly).
//!
//! Layouts from the `Chunk` serialization of `CSceneVehicleStruct` and `CSceneVehicleEmitter`
//! in the original. The installed files use the struct chunks
//! 0x005, 0x006, 0x009, 0x00a, 0x00f, 0x010, 0x012, 0x013, 0x014 and the emitter chunks
//! 0x002…0x005 only. Several struct chunks repeat a list per visual LOD; the LOD count comes from
//! chunk 0x006 (`Reader::vehicle_lods`).

use super::{F, Reader};
use crate::Result;

pub const CSCENE_VEHICLE_STRUCT: u32 = 0x0a03_9000;
pub const CSCENE_VEHICLE_MATERIAL_GROUP: u32 = 0x0a01_5000;
pub const CSCENE_VEHICLE_EMITTER: u32 = 0x0a01_0000;

pub(super) fn has_parser(class: u32) -> bool {
    matches!(class, CSCENE_VEHICLE_STRUCT | CSCENE_VEHICLE_MATERIAL_GROUP | CSCENE_VEHICLE_EMITTER)
}

pub(super) fn known_chunk(class: u32, c: u32) -> bool {
    match class {
        CSCENE_VEHICLE_STRUCT => matches!(
            c,
            0x0a03_9005 | 0x0a03_9006 | 0x0a03_9009 | 0x0a03_900a | 0x0a03_900f | 0x0a03_9010 | 0x0a03_9012..=0x0a03_9014
        ),
        CSCENE_VEHICLE_MATERIAL_GROUP => c == 0x0a01_5000,
        CSCENE_VEHICLE_EMITTER => matches!(c, 0x0a01_0002..=0x0a01_0005),
        _ => false,
    }
}

pub(super) fn parse_chunk(r: &mut Reader, f: &mut F, class: u32, c: u32) -> Result<()> {
    match class {
        CSCENE_VEHICLE_STRUCT => vehicle_struct(r, f, c),
        CSCENE_VEHICLE_MATERIAL_GROUP => {
            r.counted(f, "surface_ids", |r, g| r.u32(g, "surface_id").map(|_| ()))
        }
        CSCENE_VEHICLE_EMITTER => emitter(r, f, c),
        _ => Err(r.err(format!("no vehicle struct parser for chunk {c:08x}"))),
    }
}

/// Name of a part of the car model plus a word the game fills in when it binds the name.
fn part(r: &mut Reader, f: &mut F, name: &'static str) -> Result<()> {
    r.id(f, name)?;
    r.u32(f, "part_index").map(|_| ())
}

fn per_lod(
    r: &mut Reader,
    f: &mut F,
    name: &'static str,
    mut item: impl FnMut(&mut Reader, &mut F) -> Result<()>,
) -> Result<()> {
    let lods = r.vehicle_lods;
    r.list(f, name, lods, |r, g| r.counted(g, "items", &mut item))
}

fn vehicle_struct(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        // Wheels: steering / driven flags and the surface sensor name.
        0x0a03_9005 => r.counted(f, "wheels", |r, g| {
            r.bool(g, "flag_a")?;
            r.bool(g, "flag_b")?;
            r.id(g, "surface_name").map(|_| ())
        }),
        0x0a03_9006 => {
            let n = r.u32(f, "lod_count")?;
            if n > 16 {
                return Err(r.err(format!("lod_count {n}")));
            }
            r.vehicle_lods = n;
            Ok(())
        }
        // Suspension parts per LOD: three part names, two flags, wheel index.
        0x0a03_9009 => per_lod(r, f, "suspension_parts", |r, g| {
            part(r, g, "part")?;
            part(r, g, "parent")?;
            part(r, g, "body")?;
            r.bool(g, "flag_a")?;
            r.bool(g, "flag_b")?;
            r.u32(g, "wheel").map(|_| ())
        }),
        // Lights per LOD (the emitter's visual index points into the first LOD's list).
        0x0a03_900a => per_lod(r, f, "lights", |r, g| {
            part(r, g, "light")?;
            r.bool(g, "flag").map(|_| ())
        }),
        0x0a03_900f => per_lod(r, f, "wheel_parts", |r, g| {
            part(r, g, "wheel")?;
            part(r, g, "part_b")?;
            part(r, g, "hub")?;
            part(r, g, "guard")?;
            r.u32(g, "wheel_index")?;
            r.bool(g, "flag").map(|_| ())
        }),
        0x0a03_9010 => {
            let lods = r.vehicle_lods;
            r.list(f, "body_parts", lods, |r, g| {
                part(r, g, "body")?;
                part(r, g, "pilot_head")?;
                part(r, g, "shadow")?;
                part(r, g, "part_d")?;
                r.u32(g, "flags").map(|_| ())
            })
        }
        0x0a03_9012 => {
            r.u32(f, "version")?;
            r.nodes(f, "material_groups")
        }
        0x0a03_9013 => {
            r.node(f, "func_a")?;
            r.node(f, "func_b")?;
            r.node(f, "func_c").map(|_| ())
        }
        0x0a03_9014 => {
            r.u32(f, "version")?;
            r.nodes(f, "emitters")
        }
        _ => Err(r.err(format!("no vehicle struct parser for chunk {c:08x}"))),
    }
}

fn emitter(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0a01_0002 => r.bool(f, "align_to_speed").map(|_| ()),
        0x0a01_0003 => r.floats(f, "unknown_003", 6).map(|_| ()),
        0x0a01_0004 => {
            // 0 wheel emitter, 1 off, 2 water splash, 4 light trail.
            r.u32(f, "kind")?;
            r.node(f, "model_low")?;
            r.node(f, "model_medium")?;
            r.node(f, "model_high")?;
            r.u32(f, "wheel")?;
            r.u32(f, "light")?;
            r.u32(f, "material_group")?;
            r.bool(f, "needs_contact")?;
            r.bool(f, "move_with_car")?;
            r.bool(f, "flag_3c")?;
            r.floats(f, "loc", 12)?;
            r.floats(f, "intensity", 5)?;
            r.floats(f, "speed", 9).map(|_| ())
        }
        0x0a01_0005 => r.bool(f, "needs_sliding").map(|_| ()),
        _ => Err(r.err(format!("no vehicle emitter parser for chunk {c:08x}"))),
    }
}
