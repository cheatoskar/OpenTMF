//! Chunk parsers for `CScene3d` files (`Menu\Scene3d\*.Scene3d.Gbx`, the environment base scenes)
//! and the scene classes they hold inline: `CSceneSector`, `CHmsZone(Dynamic)`,
//! `CSceneLocationCamera`.
//!
//! Layouts from the chunk serialisation of the scene classes in the original: scene, scene 3d,
//! sector, zone and location camera chunks, plus the scene object buffer
//! and the frustum location (see the per-function docs below).
//!
//! Locations (`GmIso4`) are 9 rotation floats, then the translation; the rotation is stored row by
//! row with column vectors (the camera's third column points at the planet in the menu scene).

use super::plug::fast_buffer_nodes;
use super::{Archive, F, NodeDump, NodeRef, Reader, Value};
use crate::Result;

pub const CSCENE: u32 = 0x0a00_1000;
pub const CSCENE3D: u32 = 0x0a00_3000;
pub const CSCENE_SECTOR: u32 = 0x0a00_4000;
pub const CSCENE_LOCATION_CAMERA: u32 = 0x0a03_6000;
pub const CHMS_ZONE: u32 = 0x0600_4000;
pub const CHMS_ZONE_DYNAMIC: u32 = 0x0600_5000;

pub(super) fn has_parser(class: u32) -> bool {
    matches!(class, CSCENE3D | CSCENE_SECTOR | CHMS_ZONE | CHMS_ZONE_DYNAMIC | CSCENE_LOCATION_CAMERA)
}

pub(super) fn known_chunk(class: u32, c: u32) -> bool {
    match class {
        CSCENE3D => {
            matches!(c, 0x0a00_1003..=0x0a00_1005 | 0x0a00_300c | 0x0a00_3010 | 0x0a00_3014 | 0x0a00_3018)
        }
        CSCENE_SECTOR => (0x0a00_4000..=0x0a00_4004).contains(&c),
        CSCENE_LOCATION_CAMERA => matches!(c, 0x0a00_5001 | 0x0a00_5003 | 0x0a03_6001),
        CHMS_ZONE | CHMS_ZONE_DYNAMIC => matches!(c, 0x0600_4000 | 0x0600_4002 | 0x0600_4003 | 0x0600_4005 | 0x0600_4006),
        _ => false,
    }
}

pub(super) fn parse_chunk(r: &mut Reader, f: &mut F, class: u32, c: u32) -> Result<()> {
    match class {
        CSCENE3D => scene3d_chunk(r, f, c),
        CSCENE_SECTOR => sector(r, f, c),
        CSCENE_LOCATION_CAMERA => location_camera(r, f, c),
        _ => zone(r, f, c),
    }
}

fn scene3d_chunk(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0a00_1003 => r.node(f, "motion_root").map(|_| ()),
        // `CFastArray<u32>::ArchiveCountAndElems`.
        0x0a00_1004 => r.skip_counted(f, "nats", 4).map(|_| ()),
        0x0a00_1005 => fast_buffer_nodes(r, f, "motion_managers"),
        0x0a00_300c => r.u32(f, "value").map(|_| ()),
        // Read into four consecutive floats; the menu scene has (5000, 0, 0, 0): the far clip.
        0x0a00_3010 => r.floats(f, "far_and_params", 4).map(|_| ()),
        0x0a00_3014 => {
            r.u32(f, "camera_mode")?;
            frustum_iso4(r, f)
        }
        0x0a00_3018 => {
            fast_buffer_nodes(r, f, "sectors")?;
            // Version 3 of the object buffers (chunk 0x017 is version 2, 0x016 version 1).
            r.u32(f, "buffers_flag")?;
            object_buffer(r, f, "mobils", "mobil_locations", true)?;
            object_buffer(r, f, "objects_e", "objects_e_locations", false)?;
            object_buffer(r, f, "lights", "light_locations", false)?;
            object_buffer(r, f, "objects_b", "objects_b_locations", false)?;
            object_buffer(r, f, "cameras", "camera_locations", false)?;
            object_buffer(r, f, "objects_31", "objects_31_locations", false)?;
            // Gates (version 2+) and paths: CFastBuffer node lists.
            fast_buffer_nodes(r, f, "gates")?;
            fast_buffer_nodes(r, f, "paths")?;
            // Then the original reads chunks 0x00e, 0x00f and 0x015 inline (no ids). 0x00e reads nothing
            // here; 0x00f a node and a node buffer; 0x015 the scene effects (`*.SceneFxNod.Gbx`).
            r.node(f, "node_0f")?;
            fast_buffer_nodes(r, f, "nodes_0f")?;
            r.node(f, "scene_fx").map(|_| ())
        }
        _ => Err(r.err("scene3d chunk")),
    }
}

/// Frustum location: a flag, an aligned box (x/y as tangents at distance 1, z as near and
/// far), then the camera location.
fn frustum_iso4(r: &mut Reader, f: &mut F) -> Result<()> {
    r.u32(f, "frustum_flag")?;
    r.floats(f, "frustum_box", 6)?;
    r.floats(f, "camera_location", 12).map(|_| ())
}

/// Scene object buffer: the objects (mobils as mobil pointers with a
/// version word, others as a versioned node buffer), then per object its sector index and
/// location.
fn object_buffer(r: &mut Reader, f: &mut F, name: &'static str, locations: &'static str, mobil_ptrs: bool) -> Result<()> {
    if mobil_ptrs {
        let n = r.u32(f, "count")?;
        r.list(f, name, n, |r, g| {
            // -2: the mobil follows as a node reference.
            r.hex(g, "mobil_ptr_kind")?;
            r.node(g, "mobil").map(|_| ())
        })?;
    } else {
        fast_buffer_nodes(r, f, name)?;
    }
    let n = r.u32(f, "location_count")?;
    r.list(f, locations, n, |r, g| {
        r.u32(g, "sector")?;
        r.floats(g, "location", 12).map(|_| ())
    })
}

fn sector(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0a00_4000 => {
            r.u32(f, "value")?;
            r.node(f, "zone").map(|_| ())
        }
        0x0a00_4001 => r.floats(f, "location", 12).map(|_| ()),
        0x0a00_4002 => r.id(f, "name").map(|_| ()),
        // Aligned box, old (v1) and current layout.
        0x0a00_4003 | 0x0a00_4004 => r.floats(f, "box", 6).map(|_| ()),
        _ => Err(r.err("scene sector chunk")),
    }
}

fn zone(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0600_4000 => r.u32(f, "value").map(|_| ()),
        0x0600_4002 => {
            fast_buffer_nodes(r, f, "nods")?;
            // Global fog.
            r.floats(f, "fog_rgb", 3)?;
            r.floats(f, "fog_linear_and_exp", 3)?;
            r.hex(f, "fog_flags").map(|_| ())
        }
        // The original reads a flag and six floats when it is set; the menu scene stores 16 bytes with
        // the flag clear [Q: the last 12 bytes are not matched to the original].
        0x0600_4003 => {
            if r.bool(f, "has_box")? != 0 {
                r.floats(f, "box", 6).map(|_| ())
            } else {
                r.skip(f, "unknown", 12)
            }
        }
        0x0600_4005 => fast_buffer_nodes(r, f, "nods2"),
        0x0600_4006 => r.node(f, "node").map(|_| ()),
        _ => Err(r.err("hms zone chunk")),
    }
}

/// `CSceneLocationCamera`: the `CSceneObject` name and node, then a lens value (five
/// floats; the menu camera stores 30, 60, 3, -1, -1).
fn location_camera(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0a00_5001 => r.id(f, "name").map(|_| ()),
        0x0a00_5003 => r.node(f, "node").map(|_| ()),
        _ => r.floats(f, "lens", 5).map(|_| ()),
    }
}

/// A location as read: rotation stored row by row (column vectors), then the translation.
pub type Iso4 = [f32; 12];

/// The parts of a parsed `CScene3d` a renderer needs.
#[derive(Debug, Clone, Default)]
pub struct Scene3d {
    /// Chunk 0x0a003014: camera location and frustum (x/y as tangents, z as near and far).
    pub camera: Option<SceneCamera>,
    pub mobils: Vec<SceneMobil>,
    pub lights: Vec<SceneLight>,
    /// Plain path of the scene effects file (chunk 0x015).
    pub scene_fx: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct SceneCamera {
    pub location: Iso4,
    pub tan_min: [f32; 2],
    pub tan_max: [f32; 2],
    pub near: f32,
    pub far: f32,
}

#[derive(Debug, Clone)]
pub struct SceneMobil {
    /// Plain path of the `CPlugSolid` model of the mobil's item.
    pub solid: Option<String>,
    pub location: Iso4,
}

#[derive(Debug, Clone)]
pub struct SceneLight {
    /// `GxLight*` class id.
    pub class: u32,
    /// `GxLight` chunk 0x04001009.
    pub color: [f32; 3],
    pub location: Iso4,
}

fn iso4(v: Option<&Value>) -> Option<Iso4> {
    v?.as_floats()?.try_into().ok()
}

fn node_of<'a>(a: &'a Archive, r: Option<NodeRef>) -> Option<&'a NodeDump> {
    a.nodes.get(&r?.index()?)
}

fn locations(c: &super::ChunkDump, name: &str) -> Vec<Iso4> {
    let list = c.field(name).and_then(Value::as_list).unwrap_or(&[]);
    list.iter()
        .filter_map(|v| iso4(super::value::find(v.as_struct()?, "location")))
        .collect()
}

/// Extracts camera, mobils and lights from a `CScene3d` archive read with [`super::read_archive_with`].
/// `source_path` is the plain path of the scene (for external references).
pub fn scene3d(a: &Archive, source_path: &str) -> Scene3d {
    let mut out = Scene3d::default();
    let Some(root) = a.root() else { return out };
    if let Some(c) = root.chunk(0x0a00_3014) {
        let b = c.field("frustum_box").and_then(Value::as_floats);
        if let (Some(b), Some(location)) = (b, iso4(c.field("camera_location"))) {
            out.camera = Some(SceneCamera {
                location,
                tan_min: [b[0], b[1]],
                tan_max: [b[3], b[4]],
                near: b[2],
                far: b[5],
            });
        }
    }
    let Some(c) = root.chunk(0x0a00_3018) else { return out };
    let mobils = c.field("mobils").and_then(Value::as_list).unwrap_or(&[]);
    for (m, location) in mobils.iter().zip(locations(c, "mobil_locations")) {
        let mobil = node_of(a, m.as_struct().and_then(|s| super::value::find(s, "mobil")).and_then(Value::as_node));
        let item = mobil.and_then(|n| n.field("item")).and_then(Value::as_node);
        let solid = node_of(a, node_of(a, item).and_then(|n| n.field("solid")).and_then(Value::as_node));
        let model = solid.and_then(|n| n.field("model_file")).and_then(Value::as_u32);
        out.mobils.push(SceneMobil { solid: model.and_then(|i| a.ref_path(source_path, i)), location });
    }
    let lights = c.field("lights").and_then(Value::as_list).unwrap_or(&[]);
    for (l, location) in lights.iter().zip(locations(c, "light_locations")) {
        let hms = node_of(a, node_of(a, l.as_node()).and_then(|n| n.field("hms_light")).and_then(Value::as_node));
        let Some(gx) = node_of(a, hms.and_then(|n| n.field("light")).and_then(Value::as_node)) else { continue };
        let color = gx.field("color").and_then(Value::as_floats).and_then(|c| c.try_into().ok()).unwrap_or([1.0; 3]);
        out.lights.push(SceneLight { class: gx.class_id, color, location });
    }
    out.scene_fx = match c.field("scene_fx").and_then(Value::as_node) {
        Some(NodeRef::External(i)) => a.ref_path(source_path, i),
        _ => None,
    };
    out
}
