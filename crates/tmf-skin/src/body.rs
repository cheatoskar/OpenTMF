//! Car body of a skin zip ("custom car models", profile option `EnableCarSkinGeom`).
//!
//! In the original: a skin counts as having geometry if
//! the zip holds a `MainBody`, `MainBodyHigh`, `Vehicle3`, `Vehicle2` or `Vehicle1` solid; it loads
//! `MainBodyHigh` when the vehicle quality allows it and falls back to `MainBody`; it takes every child tree
//! of the solid's root with its own location and visual, renames old names (`Skin` -> `sBody`,
//! `WheelFLs` -> `sFLWheel`, `LightRR` -> `RRLight`, ...), turns light and shadow helpers into the vehicle's
//! lights, and gives every other tree the vehicle material of its first letter (`s`/`d`/`g`/`p`, any other letter
//! rejects the body). The new quality group replaces the vehicle's visual group; collision stays.

use std::io::Read;
use std::path::Path;

use glam::{Mat4, Vec3};
use tmf_gbx::archive::{Archive, NodeDump, NodeRef, Options, Value, VertexAttr, VertexLayout, read_loose_with};
use tmf_scene::{CarModel, CarPart, Mesh, Vertex};

use crate::zipfile::read_entry;

/// Solid entries in the order the original tries them for full quality.
const BODY_ENTRIES: [&str; 2] = ["MainBodyHigh.Solid.Gbx", "MainBody.Solid.Gbx"];
/// Entries that mark a skin with geometry (class CPlugSolid).
const GEOMETRY_ENTRIES: [&str; 5] =
    ["MainBody.Solid.Gbx", "MainBodyHigh.Solid.Gbx", "Vehicle3.Solid.Gbx", "Vehicle2.Solid.Gbx", "Vehicle1.Solid.Gbx"];
/// Old tree names and their current form (static rename table).
const RENAMES: [(&str, &str); 21] = [
    ("WheelRRs", "sRRWheel"),
    ("WheelRRd", "dRRWheel"),
    ("WheelRLs", "sRLWheel"),
    ("WheelRLd", "dRLWheel"),
    ("WheelFRs", "sFRWheel"),
    ("WheelFRd", "dFRWheel"),
    ("WheelFLs", "sFLWheel"),
    ("WheelFLd", "dFLWheel"),
    ("Skin", "sBody"),
    ("Details", "dBody"),
    ("Glass", "gBody"),
    ("LightRR", "RRLight"),
    ("LightRL", "RLLight"),
    ("LightFR1", "FRLight1"),
    ("LightFR2", "FRLight2"),
    ("LightFR3", "FRLight3"),
    ("LightFL1", "FLLight1"),
    ("LightFL2", "FLLight2"),
    ("LightFL3", "FLLight3"),
    ("LightFProj", "LightFProj"),
    ("ShadowCast", ""),
];
/// Trees the original hands to the vehicle's light and shadow slots instead of drawing them.
const HELPERS: [&str; 10] =
    ["FRLight1", "FLLight1", "FRLight2", "FLLight2", "FRLight3", "FLLight3", "RLLight", "RRLight", "ProjShad", "LightFProj"];
/// Material letters and the vehicle material each stands for (by the `<Env>Car<Name>` material file names).
const MATERIALS: [(char, &str); 4] = [('s', "carskin"), ('d', "cardetails"), ('g', "carglass"), ('p', "carpilot")];
const WHEELS: [&str; 4] = ["FL", "FR", "RR", "RL"];

/// One drawable tree of a skin body.
#[derive(Clone, Debug)]
pub struct BodyPart {
    /// Current tree name without quality digit, e.g. `sBody`, `dFLWheel`.
    pub name: String,
    pub mesh: Mesh,
    /// Tree -> car.
    pub transform: Mat4,
}

#[derive(Clone, Debug, Default)]
pub struct SkinBody {
    /// Zip entry the body came from.
    pub entry: String,
    pub parts: Vec<BodyPart>,
    /// Light helpers by current name (`RRLight`, `FLLight1`, `LightFProj`, ...) and their place in the car: the original
    /// hangs the vehicle's lights there (analysis of the original executable), the lights of the stock car are gone.
    pub lights: Vec<(String, Mat4)>,
}

fn entry_index<R: Read + std::io::Seek>(z: &zip::ZipArchive<R>, name: &str) -> Option<usize> {
    z.file_names().find(|n| n.rsplit('/').next().is_some_and(|b| b.eq_ignore_ascii_case(name))).and_then(|n| z.index_for_name(n))
}

fn open(zip_path: &Path) -> Result<zip::ZipArchive<std::fs::File>, String> {
    let f = std::fs::File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    zip::ZipArchive::new(f).map_err(|e| format!("{}: {e}", zip_path.display()))
}

/// An entry of a skin zip by base name, ignoring case (`details.dds`, `MainBody.solid.Gbx` occur); `Ok(None)` if
/// absent. Skin textures the original applies: Diffuse, Details, ProjShad, Illum, DiffuseDirty,
/// DetailsDirty, PilotDirty (`.dds`).
pub fn read_entry_ci(zip_path: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    let mut z = open(zip_path)?;
    entry_index(&z, name).map(|i| read_entry(&mut z, i)).transpose()
}

/// Whether the skin brings its own car geometry.
pub fn has_geometry(zip_path: &Path) -> bool {
    open(zip_path).is_ok_and(|z| GEOMETRY_ENTRIES.iter().any(|n| entry_index(&z, n).is_some()))
}

/// The body of a skin zip; `Ok(None)` for skins without one.
pub fn read(zip_path: &Path) -> Result<Option<SkinBody>, String> {
    let mut z = open(zip_path)?;
    let mut last_err = None;
    for name in BODY_ENTRIES {
        let Some(i) = entry_index(&z, name) else { continue };
        match read_entry(&mut z, i).and_then(|b| read_solid(&b)) {
            Ok(mut body) => {
                body.entry = name.to_string();
                return Ok(Some(body));
            }
            Err(e) => last_err = Some(format!("{name}: {e}")),
        }
    }
    last_err.map_or(Ok(None), Err)
}

/// Current name of a skin tree (`None` for names the original drops).
fn canonical(name: &str) -> Option<&str> {
    let n = RENAMES.iter().find(|(old, _)| *old == name).map_or(name, |(_, new)| new);
    (!n.is_empty()).then_some(n)
}

fn node(a: &Archive, r: NodeRef) -> Option<&NodeDump> {
    a.nodes.get(&r.index()?)
}

/// `GmIso4` of chunk 0x0904f01a: the 3x3 rotation row by row, then the translation (as `tmf_render::linked::iso4`).
/// Read column by column the rotation comes out transposed: parts without rotation look right, but every rotated
/// part (suspension arms, drive shafts) points the wrong way.
fn iso4(l: &[f32]) -> Mat4 {
    Mat4::from_cols_array(&[l[0], l[3], l[6], 0.0, l[1], l[4], l[7], 0.0, l[2], l[5], l[8], 0.0, l[9], l[10], l[11], 1.0])
}

fn location(n: &NodeDump) -> Mat4 {
    match n.chunk(0x0904_f01a).and_then(|c| c.field("location")).and_then(Value::as_floats) {
        Some(l) if l.len() == 12 => iso4(l),
        _ => Mat4::IDENTITY,
    }
}

/// Body trees of a `CPlugSolid` file.
pub fn read_solid(bytes: &[u8]) -> Result<SkinBody, String> {
    let a = read_loose_with(bytes, &Options { keep_skipped: true, ..Options::default() }).map_err(|e| e.to_string())?;
    let stop = || a.stop.as_ref().map_or_else(|| "solid without tree".to_string(), |s| s.message.clone());
    let tree = a.root().and_then(|r| r.chunk(0x0900_5011)).and_then(|c| c.field("tree")).and_then(Value::as_node);
    let tree = tree.and_then(|t| node(&a, t)).ok_or_else(stop)?;
    let children = tree.chunk(0x0904_f006).and_then(|c| c.field("children")).and_then(Value::as_list).unwrap_or(&[]);
    let mut parts = Vec::new();
    let mut lights = Vec::new();
    for ch in children {
        let Some(n) = ch.as_node().and_then(|r| node(&a, r)) else { continue };
        let Some(raw) = n.chunk(0x0904_f00d).and_then(|c| c.field("name")).and_then(Value::as_str) else { continue };
        let Some(name) = canonical(raw) else { continue };
        if HELPERS.contains(&name) {
            if name != "ProjShad" {
                lights.push((name.to_string(), location(n)));
            }
            continue;
        }
        let letter = name.chars().next().unwrap_or(' ');
        if name.len() < 2 || !MATERIALS.iter().any(|(c, _)| *c == letter) {
            return Err(format!("tree {name}: bad material letter"));
        }
        let visual = n.chunk(0x0904_f016).and_then(|c| c.field("visual")).and_then(Value::as_node).and_then(|v| node(&a, v));
        let Some(mesh) = visual.and_then(visual_mesh) else { continue };
        parts.push(BodyPart { name: name.to_string(), mesh, transform: location(n) });
    }
    // A partly read solid would show a car with missing pieces.
    if !a.complete {
        return Err(stop());
    }
    Ok(SkinBody { entry: String::new(), parts, lights })
}

fn bytes(v: &Value) -> Option<&[u8]> {
    match v {
        Value::Bytes { len, preview } if preview.len() == *len => Some(preview),
        Value::Array { count, stride, preview } if preview.len() == *count as usize * stride => Some(preview),
        _ => None,
    }
}

fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn snorm10(w: u32) -> [f32; 3] {
    let c = |s: u32| (((w >> s) & 0x3ff) as i32 - if (w >> s) & 0x200 != 0 { 0x400 } else { 0 }) as f32 / 511.0;
    [c(0), c(10), c(20)]
}

/// Indexed triangles of a `CPlugVisualIndexedTriangles` (layout [`VertexLayout`]).
fn visual_mesh(v: &NodeDump) -> Option<Mesh> {
    let geo = v.chunk(0x0900_600e).or_else(|| v.chunk(0x0900_600d))?;
    let flags = geo.field("flags")?.as_u32()?;
    let count = geo.field("vertex_count")?.as_u32()? as usize;
    let layout = VertexLayout::from_flags(flags);
    let stride = layout.stride() as usize;
    let raw = bytes(v.chunk(0x0902_c004)?.field("vertices")?)?;
    if raw.len() != count * stride {
        return None;
    }
    let uv = geo.field("tex_coords").and_then(Value::as_list).and_then(|l| l.first()).and_then(Value::as_struct).and_then(|s| {
        let k = s.iter().find(|f| f.name == "kind")?.value.as_u32()? & 0xff;
        let data = bytes(&s.iter().find(|f| f.name == "data")?.value)?;
        let st = *[8, 12, 16].get(k as usize)?;
        (data.len() == count * st).then_some((data, st))
    });
    let co = layout.color_offset() as usize;
    let mut vertices: Vec<Vertex> = (0..count)
        .map(|i| {
            let o = i * stride;
            let normal = match layout.normal {
                VertexAttr::Float => [f32_at(raw, o + 12), f32_at(raw, o + 16), f32_at(raw, o + 20)],
                VertexAttr::Packed => snorm10(u32::from_le_bytes(raw[o + 12..o + 16].try_into().unwrap())),
                VertexAttr::Absent => [0.0; 3],
            };
            let color = match layout.color {
                VertexAttr::Float => [f32_at(raw, o + co), f32_at(raw, o + co + 4), f32_at(raw, o + co + 8), f32_at(raw, o + co + 12)],
                VertexAttr::Packed => {
                    let c = &raw[o + co..o + co + 4];
                    [c[2] as f32 / 255.0, c[1] as f32 / 255.0, c[0] as f32 / 255.0, c[3] as f32 / 255.0]
                }
                VertexAttr::Absent => [1.0; 4],
            };
            Vertex {
                position: [f32_at(raw, o), f32_at(raw, o + 4), f32_at(raw, o + 8)],
                normal,
                color,
                uv0: uv.map_or([0.0; 2], |(d, st)| [f32_at(d, i * st), f32_at(d, i * st + 4)]),
            }
        })
        .collect();
    let ib = v.chunk(0x0906_a001)?.field("indices").and_then(bytes)?;
    let indices: Vec<u32> = ib.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect();
    if !indices.len().is_multiple_of(3) || indices.iter().any(|&i| i as usize >= count) {
        return None;
    }
    if layout.normal == VertexAttr::Absent {
        for t in indices.chunks_exact(3) {
            let p = |i: u32| Vec3::from_array(vertices[i as usize].position);
            let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            for &i in t {
                let v = &mut vertices[i as usize].normal;
                *v = (Vec3::from_array(*v) + n).to_array();
            }
        }
    }
    for v in &mut vertices {
        v.normal = Vec3::from_array(v.normal).try_normalize().unwrap_or(Vec3::Y).to_array();
    }
    Some(Mesh { vertices, indices })
}

/// Wheel index (FV order FL, FR, RR, RL) and whether the part spins, from `<letter><wheel><part>` as the vehicle's
/// own trees name them (`fv_shim_vehicle.cpp` `ParseTreeName`): `Wheel` spins, `Hub`/`Guard` only steer.
fn wheel_of(name: &str) -> Option<(u8, bool)> {
    let rest = name.get(1..)?;
    let w = WHEELS.iter().position(|w| rest.starts_with(w))?;
    match rest.get(2..)? {
        "Wheel" => Some((w as u8, true)),
        "Hub" | "Guard" => Some((w as u8, false)),
        _ => None,
    }
}

/// Name of a skin tree as the vehicle knows it: the material letter dropped (`dFLArmTop` -> `FLArmTop`, `sBody` ->
/// `Body`). The vehicle's struct addresses its trees by these names (`1FLArmTop`, parent `1FLHub`, body `1Body`), and
/// the skin names are those with a material letter in front. In the original the new tree is named `%d%s` of the
/// quality and the name without its first character.
fn vehicle_name(name: &str) -> &str {
    name.get(1..).unwrap_or(name)
}

/// `base` with its visual parts replaced by the skin body. Materials stay those of the vehicle (the letter picks
/// one); wheel pivots move to the centre of the body's wheels, as the shim derives them for the vehicle's own model.
/// The `Body` trees pitch with a turbo about their own origin, `PilHead` follows the feedback springs, the suspension parts
/// (`ArmTop`, `Susp`, `Cardan`, ...) follow the hubs: the renderer finds both by the vehicle names.
/// Parts whose material the vehicle lacks are left out.
pub fn apply(base: &CarModel, body: &SkinBody) -> CarModel {
    let material_of = |letter: char| {
        let key = MATERIALS.iter().find(|(c, _)| *c == letter)?.1;
        base.materials.iter().position(|m| {
            let file = m.source_path.rsplit(['\\', '/']).next().unwrap_or(&m.source_path).to_ascii_lowercase();
            file.split('.').next().is_some_and(|s| s.ends_with(key))
        })
    };
    let mut out = CarModel { materials: base.materials.clone(), wheels: base.wheels, body_pivot: base.body_pivot, ..CarModel::default() };
    let mut lo = [Vec3::splat(f32::MAX); 4];
    let mut hi = [Vec3::splat(f32::MIN); 4];
    let mut staged = Vec::new();
    for p in &body.parts {
        let Some(material) = material_of(p.name.chars().next().unwrap_or(' ')) else { continue };
        let wheel = wheel_of(&p.name);
        if let Some((w, true)) = wheel {
            for v in &p.mesh.vertices {
                let q = p.transform.transform_point3(Vec3::from_array(v.position));
                lo[w as usize] = lo[w as usize].min(q);
                hi[w as usize] = hi[w as usize].max(q);
            }
        }
        staged.push((p, material, wheel));
    }
    for w in 0..4 {
        if lo[w].x <= hi[w].x {
            out.wheels[w].pivot = ((lo[w] + hi[w]) * 0.5).to_array();
        }
    }
    if let Some((p, _, _)) = staged.iter().find(|(p, _, _)| vehicle_name(&p.name) == "Body") {
        out.body_pivot = p.transform.w_axis.truncate().to_array();
    }
    for (p, material, wheel) in staged {
        let transform = match wheel {
            Some((w, _)) => Mat4::from_translation(-Vec3::from_array(out.wheels[w as usize].pivot)) * p.transform,
            None => p.transform,
        };
        out.parts.push(CarPart {
            mesh: out.meshes.len() as u32,
            material: material as u32,
            wheel: wheel.map(|(w, _)| w),
            spins: wheel.is_some_and(|(_, s)| s),
            transform: transform.to_cols_array_2d(),
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
            name: format!("1{}", vehicle_name(&p.name)),
            body: vehicle_name(&p.name) == "Body",
        });
        out.meshes.push(p.mesh.clone());
        out.mesh_uv1.push(None);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::{CarWheel, Material};

    fn quad(at: Vec3) -> Mesh {
        let v = |x: f32, y: f32| Vertex { position: (at + Vec3::new(x, y, 0.0)).to_array(), normal: [0.0, 0.0, 1.0], color: [1.0; 4], uv0: [0.0; 2] };
        Mesh { vertices: vec![v(-0.3, -0.3), v(0.3, -0.3), v(0.3, 0.3), v(-0.3, 0.3)], indices: vec![0, 1, 2, 0, 2, 3] }
    }

    fn base() -> CarModel {
        let m = |n: &str| Material { source_path: format!(r"Vehicles\Media\Material\{n}.Material.Gbx"), ..Material::default() };
        CarModel {
            materials: vec![m("CoastCarSkin"), m("CoastCarDetails"), m("CoastCarGlass")],
            wheels: [CarWheel { pivot: [0.8, 0.33, 1.3], radius: 0.33, front: true }; 4],
            ..CarModel::default()
        }
    }

    #[test]
    fn names_follow_the_rename_table() {
        assert_eq!(canonical("Skin"), Some("sBody"));
        assert_eq!(canonical("WheelFLd"), Some("dFLWheel"));
        assert_eq!(canonical("dRRHub"), Some("dRRHub"));
        assert_eq!(canonical("ShadowCast"), None);
        assert_eq!(wheel_of("sFLWheel"), Some((0, true)));
        assert_eq!(wheel_of("dRLHub"), Some((3, false)));
        assert_eq!(wheel_of("dFRArmTop"), None);
        assert_eq!(wheel_of("sBody"), None);
    }

    #[test]
    fn apply_maps_letters_and_recentres_wheels() {
        let centre = Vec3::new(-0.9, 0.35, 1.5);
        let body = SkinBody {
            entry: "MainBody.Solid.Gbx".into(),
            parts: vec![
                BodyPart { name: "sBody".into(), mesh: quad(Vec3::ZERO), transform: Mat4::from_translation(Vec3::Y) },
                BodyPart { name: "gBody".into(), mesh: quad(Vec3::ZERO), transform: Mat4::IDENTITY },
                BodyPart { name: "sFRWheel".into(), mesh: quad(Vec3::ZERO), transform: Mat4::from_translation(centre) },
                BodyPart { name: "pFRWheel".into(), mesh: quad(Vec3::ZERO), transform: Mat4::from_translation(centre) },
            ],
            lights: Vec::new(),
        };
        let car = apply(&base(), &body);
        // No pilot material on this vehicle: the `p` tree is left out.
        assert_eq!(car.parts.len(), 3);
        assert_eq!(car.parts.iter().map(|p| p.material).collect::<Vec<_>>(), vec![0, 2, 0]);
        let w = &car.parts[2];
        assert_eq!((w.wheel, w.spins), (Some(1), true));
        assert!((Vec3::from_array(car.wheels[1].pivot) - centre).length() < 1e-5);
        // Wheel parts are relative to their pivot, so the rest pose puts the mesh back at the centre.
        let rest = Mat4::from_translation(Vec3::from_array(car.wheels[1].pivot)) * Mat4::from_cols_array_2d(&w.transform);
        assert!((rest.transform_point3(Vec3::ZERO) - centre).length() < 1e-5);
        // Wheels without body geometry keep the vehicle's pivot.
        assert_eq!(car.wheels[0].pivot, [0.8, 0.33, 1.3]);
    }

    #[test]
    fn location_reads_the_rotation_row_by_row() {
        // Quarter turn about Y as stored in the files: +Z maps to +X, so the third column is (1, 0, 0).
        let l = [0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.5, 0.6, 0.7];
        let m = iso4(&l);
        assert!((m.transform_vector3(Vec3::Z) - Vec3::X).length() < 1e-6);
        assert!((m.transform_vector3(Vec3::X) + Vec3::Z).length() < 1e-6);
        assert_eq!(m.w_axis.truncate(), Vec3::new(0.5, 0.6, 0.7));
    }

    #[test]
    fn parts_carry_the_vehicle_names_so_the_renderer_finds_arms_and_body() {
        let body = SkinBody {
            entry: "MainBody.Solid.Gbx".into(),
            parts: vec![
                BodyPart { name: "sBody".into(), mesh: quad(Vec3::ZERO), transform: Mat4::from_translation(Vec3::new(0.0, 0.62, 0.16)) },
                BodyPart { name: "dBody".into(), mesh: quad(Vec3::ZERO), transform: Mat4::from_translation(Vec3::new(0.0, 0.62, 0.16)) },
                BodyPart { name: "dFLArmTop".into(), mesh: quad(Vec3::ZERO), transform: Mat4::IDENTITY },
                BodyPart { name: "dRRCardan".into(), mesh: quad(Vec3::ZERO), transform: Mat4::IDENTITY },
            ],
            lights: Vec::new(),
        };
        let car = apply(&base(), &body);
        let names: Vec<_> = car.parts.iter().map(|p| (p.name.as_str(), p.body)).collect();
        assert_eq!(names, vec![("1Body", true), ("1Body", true), ("1FLArmTop", false), ("1RRCardan", false)]);
        assert_eq!(car.body_pivot, [0.0, 0.62, 0.16]);
    }

    #[test]
    fn bad_letter_rejects_the_body() {
        assert_eq!(canonical("GameBoxDummy"), Some("GameBoxDummy"));
        assert!(!MATERIALS.iter().any(|(c, _)| *c == 'G'));
    }

    /// Real skins: `TMF_SKIN_BODY_DIR` with skin zips (copies, never the user's folder).
    #[test]
    #[ignore]
    fn reads_real_skin_bodies() {
        let dir = std::env::var("TMF_SKIN_BODY_DIR").expect("TMF_SKIN_BODY_DIR");
        let (mut n, mut failed) = (0, Vec::new());
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")) || !has_geometry(&p) {
                continue;
            }
            // Known gap: solids with embedded shaders (CPlugShaderApply chunk 0x09002015) are not readable yet.
            let body = match read(&p) {
                Ok(b) => b.expect("body"),
                Err(err) => {
                    failed.push(format!("{}: {err}", p.display()));
                    continue;
                }
            };
            assert!(body.parts.iter().any(|q| q.name.ends_with("Body")), "{}: no body tree", p.display());
            assert!(body.parts.iter().all(|q| !q.mesh.indices.is_empty()));
            n += 1;
        }
        eprintln!("{n} bodies read, not readable: {failed:#?}");
        assert!(n > 0);
    }

    /// Part list of one skin zip (`TMF_SKIN_ZIP`): name, transform translation and bounding box in car space.
    #[test]
    #[ignore]
    fn dump_skin_parts() {
        let zip = std::env::var("TMF_SKIN_ZIP").expect("TMF_SKIN_ZIP");
        let body = read(Path::new(&zip)).unwrap().expect("body");
        eprintln!("{} ({} parts)", body.entry, body.parts.len());
        for p in &body.parts {
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for v in &p.mesh.vertices {
                let q = p.transform.transform_point3(Vec3::from_array(v.position));
                lo = lo.min(q);
                hi = hi.max(q);
            }
            let (mut mlo, mut mhi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for v in &p.mesh.vertices {
                mlo = mlo.min(Vec3::from_array(v.position));
                mhi = mhi.max(Vec3::from_array(v.position));
            }
            eprintln!("{:12} t={:?} lo={:?} hi={:?} tris={}", p.name, p.transform.w_axis.truncate(), lo, hi, p.mesh.indices.len() / 3);
            eprintln!("    cols x={:?} y={:?} z={:?} local lo={:?} hi={:?}", p.transform.x_axis.truncate(), p.transform.y_axis.truncate(), p.transform.z_axis.truncate(), mlo, mhi);
        }
    }
}
