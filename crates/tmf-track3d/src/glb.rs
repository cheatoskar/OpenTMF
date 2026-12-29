//! GLB (glTF 2.0 binary) reader for untrusted files: static triangles, node transforms, base colours and textures.
//!
//! An own reader on `serde_json` instead of the `gltf` crate: only this small part of the format is needed, and every
//! offset, count and reference has to be checked here anyway. Not read: skins, animations, morph targets, sparse
//! accessors, external files, Draco and meshopt compression (an error or a warning says so).

use glam::{DMat3, DMat4, DQuat, DVec3};
use serde_json::Value;

use crate::model::{Alpha, ImageData, MAX_IMAGE_SIDE, Model, ModelMaterial, Part, fitting_side};
use std::collections::HashMap;

pub const MAX_TRIANGLES: usize = 2_000_000;
pub const MAX_VERTICES: usize = 6_000_000;
const MAX_JSON_BYTES: usize = 16 << 20;
const MAX_NODES: usize = 200_000;
const MAX_MATERIALS: usize = 4096;
const MAX_IMAGES: usize = 1024;
/// Packed, all together; what several images share counts once.
const MAX_IMAGE_BYTES: usize = 128 << 20;
const MAX_WARNINGS: usize = 40;

/// Extensions a file may require: they change nothing here or are read.
const KNOWN_EXTENSIONS: &[&str] = &[
    "KHR_mesh_quantization",
    "KHR_texture_transform",
    "KHR_materials_unlit",
    "KHR_materials_emissive_strength",
    "KHR_materials_specular",
    "KHR_materials_ior",
    "KHR_materials_clearcoat",
    "KHR_materials_transmission",
    "KHR_lights_punctual",
];

pub fn parse(bytes: &[u8]) -> Result<Model, String> {
    let (json, bin) = chunks(bytes)?;
    let root: Value = serde_json::from_slice(json).map_err(|e| format!("JSON part unreadable: {e}"))?;
    if let Some(list) = root["extensionsRequired"].as_array() {
        for e in list.iter().filter_map(Value::as_str) {
            if !KNOWN_EXTENSIONS.contains(&e) {
                return Err(format!("the file needs the extension {e:.60}, which is not supported; export without compression"));
            }
        }
    }
    let mut r = Reader { root: &root, bin, model: Model::default(), vertices: 0, triangles: 0, skipped: 0, same: Vec::new() };
    r.images()?;
    r.materials()?;
    r.nodes()?;
    if r.skipped > 0 {
        r.model.warnings.push(format!("{} more warnings", r.skipped));
    }
    if r.model.parts.is_empty() {
        return Err(match r.model.warnings.first() {
            Some(w) => format!("no triangles found ({w})"),
            None => "no triangles found".into(),
        });
    }
    Ok(r.model)
}

pub(crate) fn chunks(bytes: &[u8]) -> Result<(&[u8], &[u8]), String> {
    let word = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if word(0) != Some(0x4654_6C67) {
        return Err("not a GLB file (a .gltf with separate files must be exported as .glb)".into());
    }
    if word(4) != Some(2) {
        return Err("only glTF version 2 is supported".into());
    }
    let total = word(8).ok_or("file cut off")? as usize;
    let file = bytes.get(..total).ok_or("file cut off")?;
    let (mut json, mut bin): (Option<&[u8]>, &[u8]) = (None, &[]);
    let mut at = 12;
    while at + 8 <= file.len() {
        let len = word(at).ok_or("file cut off")? as usize;
        let kind = word(at + 4).ok_or("file cut off")?;
        let data = at.checked_add(8).and_then(|s| file.get(s..s.checked_add(len)?)).ok_or("chunk reaches past the end of the file")?;
        match kind {
            0x4E4F_534A if json.is_none() => json = Some(data),
            0x004E_4942 if bin.is_empty() => bin = data,
            _ => {}
        }
        at += 8 + len;
    }
    let json = json.ok_or("JSON part missing")?;
    if json.len() > MAX_JSON_BYTES {
        return Err(format!("JSON part larger than {} MB", MAX_JSON_BYTES >> 20));
    }
    Ok((json, bin))
}

static NULL: Value = Value::Null;

struct Reader<'a> {
    root: &'a Value,
    bin: &'a [u8],
    model: Model,
    vertices: usize,
    triangles: usize,
    skipped: usize,
    /// For each image the first one with the same bytes.
    same: Vec<usize>,
}

fn index(v: &Value) -> Option<usize> {
    v.as_u64().and_then(|n| usize::try_from(n).ok())
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(200).collect()
}

fn floats<const N: usize>(v: &Value) -> Option<[f64; N]> {
    let a = v.as_array()?;
    if a.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (o, x) in out.iter_mut().zip(a) {
        *o = x.as_f64().filter(|x| x.is_finite())?;
    }
    Some(out)
}

/// Column-major local matrix of a node.
fn node_matrix(n: &Value) -> Result<DMat4, String> {
    if !n["matrix"].is_null() {
        let mut m = floats::<16>(&n["matrix"]).ok_or("node matrix unusable")?;
        (m[3], m[7], m[11], m[15]) = (0.0, 0.0, 0.0, 1.0);
        return Ok(DMat4::from_cols_array(&m));
    }
    let part = |key: &str| if n[key].is_null() { None } else { Some(&n[key]) };
    let bad = |key: &str| format!("node {key} unusable");
    let t = part("translation").map_or(Ok([0.0; 3]), |v| floats::<3>(v).ok_or_else(|| bad("translation")))?;
    let s = part("scale").map_or(Ok([1.0; 3]), |v| floats::<3>(v).ok_or_else(|| bad("scale")))?;
    let r = part("rotation").map_or(Ok([0.0, 0.0, 0.0, 1.0]), |v| floats::<4>(v).ok_or_else(|| bad("rotation")))?;
    let q = DQuat::from_array(r);
    let q = if q.length_squared() > 1e-12 { q.normalize() } else { DQuat::IDENTITY };
    Ok(DMat4::from_scale_rotation_translation(DVec3::from_array(s), q, DVec3::from_array(t)))
}

impl<'a> Reader<'a> {
    fn warn(&mut self, text: String) {
        if self.model.warnings.len() < MAX_WARNINGS {
            self.model.warnings.push(text);
        } else {
            self.skipped += 1;
        }
    }

    fn list(&self, key: &str) -> &'a [Value] {
        self.root[key].as_array().map_or(&[], Vec::as_slice)
    }

    /// Bytes and stride (0 = packed) of a buffer view.
    fn view(&self, i: usize) -> Result<(&'a [u8], usize), String> {
        let v = self.list("bufferViews").get(i).ok_or("buffer view missing")?;
        let buffer = index(&v["buffer"]).unwrap_or(0);
        if buffer != 0 || !self.root["buffers"][0]["uri"].is_null() {
            return Err("data outside the GLB file".into());
        }
        let at = if v["byteOffset"].is_null() { 0 } else { index(&v["byteOffset"]).ok_or("buffer view offset")? };
        let len = index(&v["byteLength"]).ok_or("buffer view length")?;
        let data = at.checked_add(len).and_then(|end| self.bin.get(at..end)).ok_or("buffer view reaches past the end")?;
        Ok((data, index(&v["byteStride"]).unwrap_or(0)))
    }

    /// Elements of an accessor as `N` floats; normalised integers become 0..1 or -1..1.
    fn accessor<const N: usize>(&self, i: usize, count: usize) -> Result<Vec<[f32; N]>, String> {
        let a = self.list("accessors").get(i).ok_or("accessor missing")?;
        if self.count(i)? != count {
            return Err("vertex data of different length".into());
        }
        let parts = match a["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            _ => return Err("accessor type".into()),
        };
        // Colours may come without alpha.
        if parts != N && !(N == 4 && parts == 3) {
            return Err(format!("accessor with {parts} instead of {N} components"));
        }
        let mut out = vec![[1.0f32; N]; count];
        if a["bufferView"].is_null() {
            out.fill([0.0; N]);
            return Ok(out);
        }
        let kind = index(&a["componentType"]).ok_or("component type")?;
        let size = component_size(kind)?;
        let normalized = a["normalized"].as_bool().unwrap_or(false);
        self.each_element(a, count, size * parts, |e, b| {
            for c in 0..parts {
                out[e][c] = component(kind, normalized, &b[c * size..(c + 1) * size]);
            }
        })?;
        Ok(out)
    }

    fn indices(&self, i: usize) -> Result<Vec<u32>, String> {
        let a = self.list("accessors").get(i).ok_or("index accessor missing")?;
        let count = self.count(i)?;
        let kind = index(&a["componentType"]).ok_or("component type")?;
        if a["type"].as_str() != Some("SCALAR") || !matches!(kind, 5121 | 5123 | 5125) {
            return Err("index type".into());
        }
        let mut out = vec![0u32; count];
        if !a["bufferView"].is_null() {
            self.each_element(a, count, component_size(kind)?, |e, b| {
                out[e] = b.iter().rev().fold(0, |n, &x| n << 8 | u32::from(x));
            })?;
        }
        Ok(out)
    }

    fn count(&self, i: usize) -> Result<usize, String> {
        let a = self.list("accessors").get(i).ok_or("accessor missing")?;
        if !a["sparse"].is_null() {
            return Err("sparse accessors are not supported".into());
        }
        index(&a["count"]).filter(|&n| n <= 3 * MAX_TRIANGLES.max(MAX_VERTICES)).ok_or_else(|| "accessor count".into())
    }

    fn each_element(&self, a: &Value, count: usize, size: usize, mut f: impl FnMut(usize, &[u8])) -> Result<(), String> {
        if count == 0 {
            return Ok(());
        }
        let (data, stride) = self.view(index(&a["bufferView"]).ok_or("buffer view")?)?;
        let stride = if stride == 0 { size } else { stride };
        if stride < size || stride > 1024 {
            return Err("buffer stride".into());
        }
        let at = if a["byteOffset"].is_null() { 0 } else { index(&a["byteOffset"]).ok_or("accessor offset")? };
        let end = (count - 1).checked_mul(stride).and_then(|n| n.checked_add(size)?.checked_add(at));
        if end.is_none_or(|e| e > data.len()) {
            return Err("accessor reaches past its buffer view".into());
        }
        for e in 0..count {
            let s = at + e * stride;
            f(e, &data[s..s + size]);
        }
        Ok(())
    }

    fn images(&mut self) -> Result<(), String> {
        let list = self.list("images");
        if list.len() > MAX_IMAGES {
            return Err(format!("more than {MAX_IMAGES} images"));
        }
        self.same = (0..list.len()).collect();
        let mut left = MAX_IMAGE_BYTES;
        let mut known: HashMap<(usize, usize), usize> = HashMap::new();
        for (i, img) in list.iter().enumerate() {
            let data = match index(&img["bufferView"]) {
                Some(v) => self.view(v).and_then(|(d, _)| {
                    let first = *known.entry((d.as_ptr() as usize, d.len())).or_insert(i);
                    if first < i {
                        self.same[i] = first;
                        return Ok(self.model.images[first].clone());
                    }
                    left = left.checked_sub(d.len()).ok_or("too much image data")?;
                    Ok(ImageData::Encoded(d.into()))
                }),
                None => Err("image outside the GLB file".to_string()),
            };
            let data = data.unwrap_or_else(|e| {
                self.warn(format!("image {i}: {e}"));
                ImageData::Missing(e)
            });
            self.model.images.push(data);
        }
        let own = |i: usize| if self.same[i] == i { self.model.images[i].size() } else { None };
        let sizes: Vec<(u32, u32)> = (0..self.model.images.len()).filter_map(own).collect();
        self.model.image_side = fitting_side(&sizes);
        if self.model.image_side < MAX_IMAGE_SIDE {
            self.warn(format!("very large images: shown with at most {0} x {0} pixels", self.model.image_side));
        }
        Ok(())
    }

    fn materials(&mut self) -> Result<(), String> {
        let list = self.list("materials");
        if list.len() > MAX_MATERIALS {
            return Err(format!("more than {MAX_MATERIALS} materials"));
        }
        for (i, m) in list.iter().enumerate() {
            let pbr = &m["pbrMetallicRoughness"];
            let mut name = text(&m["name"]);
            if name.is_empty() {
                name = format!("material_{i}");
            }
            let image = index(&pbr["baseColorTexture"]["index"])
                .and_then(|t| index(&self.list("textures").get(t)?["source"]))
                .and_then(|s| self.same.get(s).copied());
            let color = floats::<4>(&pbr["baseColorFactor"]).unwrap_or([1.0; 4]).map(|c| c.clamp(0.0, 1.0) as f32);
            self.model.materials.push(ModelMaterial {
                name,
                color,
                image,
                alpha: match m["alphaMode"].as_str() {
                    Some("MASK") => Alpha::Mask,
                    Some("BLEND") => Alpha::Blend,
                    _ => Alpha::Opaque,
                },
                double_sided: m["doubleSided"].as_bool().unwrap_or(false),
            });
        }
        // Primitives without a material.
        self.model.materials.push(ModelMaterial::named("no_material"));
        Ok(())
    }

    fn nodes(&mut self) -> Result<(), String> {
        let nodes = self.list("nodes");
        if nodes.len() > MAX_NODES {
            return Err(format!("more than {MAX_NODES} nodes"));
        }
        let children = |n: &'a Value| n["children"].as_array().into_iter().flatten().filter_map(index);
        let scene = index(&self.root["scene"]).unwrap_or(0);
        let roots: Vec<usize> = match self.list("scenes").get(scene) {
            Some(s) => s["nodes"].as_array().into_iter().flatten().filter_map(index).collect(),
            None => {
                let mut is_child = vec![false; nodes.len()];
                for c in nodes.iter().flat_map(children) {
                    if let Some(x) = is_child.get_mut(c) {
                        *x = true;
                    }
                }
                (0..nodes.len()).filter(|&i| !is_child[i]).collect()
            }
        };
        // glTF nodes form a tree; visiting each once also ends cycles.
        let mut seen = vec![false; nodes.len()];
        let mut stack: Vec<(usize, DMat4)> = roots.into_iter().rev().map(|i| (i, DMat4::IDENTITY)).collect();
        while let Some((i, parent)) = stack.pop() {
            let Some(node) = nodes.get(i) else {
                self.warn(format!("node {i} missing"));
                continue;
            };
            if std::mem::replace(&mut seen[i], true) {
                self.warn(format!("node {i} used twice"));
                continue;
            }
            let world = match node_matrix(node) {
                Ok(m) => parent * m,
                Err(e) => {
                    self.warn(format!("node {i}: {e}"));
                    continue;
                }
            };
            if let Some(m) = index(&node["mesh"]) {
                self.mesh(m, &text(&node["name"]), world)?;
            }
            stack.extend(children(node).map(|c| (c, world)));
        }
        Ok(())
    }

    fn mesh(&mut self, i: usize, node: &str, world: DMat4) -> Result<(), String> {
        let Some(mesh) = self.list("meshes").get(i) else {
            self.warn(format!("mesh {i} missing"));
            return Ok(());
        };
        let name = text(&mesh["name"]);
        for (p, prim) in mesh["primitives"].as_array().into_iter().flatten().enumerate() {
            match self.primitive(prim, world) {
                Ok(Some(mut part)) => {
                    part.node = node.into();
                    part.mesh = name.clone();
                    self.model.parts.push(part);
                }
                Ok(None) => {}
                Err(Stop::Skip(e)) => self.warn(format!("mesh {i} `{name}`, part {p}: {e}")),
                Err(Stop::TooLarge) => {
                    return Err(format!("the model has more than {MAX_TRIANGLES} triangles or {MAX_VERTICES} vertices"));
                }
            }
        }
        Ok(())
    }

    fn primitive(&mut self, prim: &Value, world: DMat4) -> Result<Option<Part>, Stop> {
        let mode = index(&prim["mode"]).unwrap_or(4);
        if !(4..=6).contains(&mode) {
            return Ok(None);
        }
        if !prim["extensions"]["KHR_draco_mesh_compression"].is_null() {
            return Err(Stop::Skip("Draco compression is not supported".into()));
        }
        let attr = |key: &str| index(&prim["attributes"][key]);
        let Some(position) = attr("POSITION") else { return Ok(None) };
        let vertices = self.count(position)?;
        let index_count = match index(&prim["indices"]) {
            Some(i) => self.count(i)?,
            None => vertices,
        };
        // Checked before anything is allocated: a small file can place one large mesh a thousand times.
        let count = if mode == 4 { index_count / 3 } else { index_count.saturating_sub(2) };
        self.vertices = self.vertices.saturating_add(vertices);
        self.triangles = self.triangles.saturating_add(count);
        if self.vertices > MAX_VERTICES || self.triangles > MAX_TRIANGLES {
            return Err(Stop::TooLarge);
        }
        if count == 0 || vertices == 0 {
            return Ok(None);
        }

        let order: Vec<u32> = match index(&prim["indices"]) {
            Some(i) => self.indices(i)?,
            None => (0..vertices as u32).collect(),
        };
        if order.iter().any(|&i| i as usize >= vertices) {
            return Err(Stop::Skip("vertex index out of range".into()));
        }
        let mirrored = world.determinant() < 0.0;
        let mut triangles = Vec::with_capacity(count);
        for t in 0..count {
            let [a, b, c] = match mode {
                4 => [order[t * 3], order[t * 3 + 1], order[t * 3 + 2]],
                5 if t % 2 == 1 => [order[t + 1], order[t], order[t + 2]],
                5 => [order[t], order[t + 1], order[t + 2]],
                _ => [order[0], order[t + 1], order[t + 2]],
            };
            triangles.push(if mirrored { [a, c, b] } else { [a, b, c] });
        }

        let positions = self
            .accessor::<3>(position, vertices)?
            .into_iter()
            .map(|p| world.transform_point3(DVec3::from(p.map(f64::from))).as_vec3().to_array())
            .collect();
        let turn = DMat3::from_mat4(world);
        let turn = if turn.determinant().abs() > 1e-30 { turn.inverse().transpose() } else { DMat3::IDENTITY };
        let normals = match attr("NORMAL") {
            Some(i) => self.accessor::<3>(i, vertices)?,
            None => Vec::new(),
        };
        let normals = normals
            .into_iter()
            .map(|n| (turn * DVec3::from(n.map(f64::from))).normalize_or_zero().as_vec3().to_array())
            .collect();

        let none = self.model.materials.len() - 1;
        let material = index(&prim["material"]).filter(|&m| m < none).unwrap_or(none);
        let slot = &self.list("materials").get(material).unwrap_or(&NULL)["pbrMetallicRoughness"]["baseColorTexture"];
        let shift = &slot["extensions"]["KHR_texture_transform"];
        let set = index(&shift["texCoord"]).or(index(&slot["texCoord"])).unwrap_or(0).min(15);
        let mut uvs = match attr(&format!("TEXCOORD_{set}")) {
            Some(i) => self.accessor::<2>(i, vertices)?,
            None => Vec::new(),
        };
        if !shift.is_null() {
            let scale = floats::<2>(&shift["scale"]).unwrap_or([1.0; 2]);
            let offset = floats::<2>(&shift["offset"]).unwrap_or([0.0; 2]);
            for uv in &mut uvs {
                *uv = [0, 1].map(|k| (f64::from(uv[k]) * scale[k] + offset[k]) as f32);
            }
            if shift["rotation"].as_f64().is_some_and(|r| r != 0.0) {
                self.warn("turned textures (KHR_texture_transform rotation) are shown unturned".into());
            }
        }
        let colors = match attr("COLOR_0") {
            Some(i) => self.accessor::<4>(i, vertices)?,
            None => Vec::new(),
        };
        Ok(Some(Part { material, positions, normals, uvs, colors, triangles, ..Part::default() }))
    }
}

enum Stop {
    Skip(String),
    TooLarge,
}

impl From<String> for Stop {
    fn from(e: String) -> Stop {
        Stop::Skip(e)
    }
}

fn component_size(kind: usize) -> Result<usize, String> {
    match kind {
        5120 | 5121 => Ok(1),
        5122 | 5123 => Ok(2),
        5125 | 5126 => Ok(4),
        _ => Err(format!("component type {kind}")),
    }
}

fn component(kind: usize, normalized: bool, b: &[u8]) -> f32 {
    let (v, max) = match kind {
        5120 => (f32::from(b[0] as i8), 127.0),
        5121 => (f32::from(b[0]), 255.0),
        5122 => (f32::from(i16::from_le_bytes([b[0], b[1]])), 32767.0),
        5123 => (f32::from(u16::from_le_bytes([b[0], b[1]])), 65535.0),
        5125 => return u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
        _ => return f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
    };
    if normalized { (v / max).max(-1.0) } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glb_write;
    use serde_json::json;

    fn glb(json: &Value, bin: &[u8]) -> Vec<u8> {
        glb_write::container(&serde_json::to_vec(json).unwrap(), bin)
    }

    /// One triangle (0,0,0) (1,0,0) (0,0,-1), facing up, with u16 indices.
    fn triangle() -> (Value, Vec<u8>) {
        let mut bin = Vec::new();
        for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0] {
            bin.extend(v.to_le_bytes());
        }
        for i in [0u16, 1, 2] {
            bin.extend(i.to_le_bytes());
        }
        let json = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "name": "n", "mesh": 0 }],
            "meshes": [{ "name": "m", "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR" }
            ],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 36, "byteLength": 6 }
            ],
            "buffers": [{ "byteLength": 42 }]
        });
        (json, bin)
    }

    fn with(edit: impl FnOnce(&mut Value)) -> Result<Model, String> {
        let (mut j, bin) = triangle();
        edit(&mut j);
        parse(&glb(&j, &bin))
    }

    fn normal(m: &Model) -> glam::Vec3 {
        let [a, b, c] = m.parts[0].triangles[0].map(|i| glam::Vec3::from_array(m.parts[0].positions[i as usize]));
        (b - a).cross(c - a).normalize()
    }

    #[test]
    fn a_plain_triangle() {
        let m = with(|_| {}).unwrap();
        assert_eq!((m.parts.len(), m.parts[0].triangles.as_slice()), (1, &[[0, 1, 2]][..]));
        assert_eq!((m.parts[0].node.as_str(), m.parts[0].mesh.as_str()), ("n", "m"));
        assert_eq!(m.materials[m.parts[0].material].name, "no_material");
        assert!((normal(&m) - glam::Vec3::Y).length() < 1e-6);
    }

    #[test]
    fn nested_transforms_and_mirrors() {
        let m = with(|j| {
            j["nodes"] = json!([
                { "translation": [10, 0, 0], "scale": [2, 2, 2], "children": [1] },
                { "mesh": 0, "translation": [1, 0, 0], "rotation": [0, 0.70710678, 0, 0.70710678] }
            ]);
        })
        .unwrap();
        // (1,0,0) turned by 90 degrees about y is (0,0,-1); then +1, times 2, +10.
        let p = glam::Vec3::from_array(m.parts[0].positions[1]);
        assert!((p - glam::Vec3::new(12.0, 0.0, -2.0)).length() < 1e-4, "{p}");
        let m = with(|j| j["nodes"][0]["scale"] = json!([-1, 1, 1])).unwrap();
        assert!((normal(&m) - glam::Vec3::Y).length() < 1e-6, "a mirrored node keeps its front side");
    }

    #[test]
    fn strips_and_fans() {
        let quad = |mode: u32| {
            let mut bin = Vec::new();
            let fan = [[0.0f32, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 0.0, 0.0]];
            let order = if mode == 5 { [0, 1, 3, 2] } else { [0, 1, 2, 3] };
            for i in order {
                for v in fan[i] {
                    bin.extend(v.to_le_bytes());
                }
            }
            let (mut j, _) = triangle();
            j["accessors"] = json!([{ "bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3" }]);
            j["bufferViews"] = json!([{ "buffer": 0, "byteLength": 48 }]);
            j["meshes"][0]["primitives"][0] = json!({ "mode": mode, "attributes": { "POSITION": 0 } });
            parse(&glb(&j, &bin)).unwrap()
        };
        for mode in [5, 6] {
            let m = quad(mode);
            let p = &m.parts[0];
            assert_eq!(p.triangles.len(), 2);
            for t in &p.triangles {
                let [a, b, c] = t.map(|i| glam::Vec3::from_array(p.positions[i as usize]));
                assert!((b - a).cross(c - a).y > 0.0, "mode {mode}");
            }
        }
    }

    #[test]
    fn broken_references_are_no_panic() {
        let edits: &[(&str, fn(&mut Value))] = &[
            ("index", |j| j["accessors"][0]["count"] = json!(2)),
            ("past its buffer view", |j| j["accessors"][0]["byteOffset"] = json!(1)),
            ("past its buffer view", |j| j["accessors"][0]["byteOffset"] = json!(u64::MAX)),
            ("count", |j| j["accessors"][0]["count"] = json!(u64::MAX)),
            ("count", |j| j["accessors"][0]["count"] = json!(-3)),
            ("past the end", |j| j["bufferViews"][0]["byteLength"] = json!(1_000_000)),
            ("past the end", |j| j["bufferViews"][0]["byteOffset"] = json!(u64::MAX)),
            ("stride", |j| j["bufferViews"][0]["byteStride"] = json!(4)),
            ("outside", |j| j["buffers"][0]["uri"] = json!("C:/secret.bin")),
            ("missing", |j| j["meshes"][0]["primitives"][0]["indices"] = json!(77)),
            ("missing", |j| j["nodes"][0]["mesh"] = json!(9)),
            ("missing", |j| j["scenes"][0]["nodes"] = json!([5])),
            ("sparse", |j| j["accessors"][0]["sparse"] = json!({ "count": 1 })),
            ("components", |j| j["accessors"][0]["type"] = json!("VEC2")),
            ("index type", |j| j["accessors"][1]["componentType"] = json!(5126)),
            ("component type", |j| j["accessors"][0]["componentType"] = json!(1)),
            ("matrix", |j| j["nodes"][0]["matrix"] = json!([1, 2, 3])),
            ("no triangles", |j| j["meshes"] = json!([])),
            ("no triangles", |j| j["meshes"][0]["primitives"][0]["mode"] = json!(1)),
            ("Draco", |j| j["extensionsRequired"] = json!(["KHR_draco_mesh_compression"])),
        ];
        for (want, edit) in edits {
            let e = with(*edit).unwrap_err();
            assert!(e.to_lowercase().contains(&want.to_lowercase()), "{want}: {e}");
        }
    }

    #[test]
    fn cycles_end_and_instances_have_a_limit() {
        let m = with(|j| j["nodes"] = json!([{ "mesh": 0, "children": [0, 1] }, { "mesh": 0, "children": [0] }])).unwrap();
        assert_eq!(m.parts.len(), 2);
        assert!(m.warnings.iter().any(|w| w.contains("twice")));
        // 6000 nodes with 1000 vertices each and hardly any bytes in the file.
        let e = with(|j| {
            j["accessors"][0] = json!({ "componentType": 5126, "count": 2000, "type": "VEC3" });
            j["scenes"][0]["nodes"] = (0..6000).collect();
            j["nodes"] = (0..6000).map(|_| json!({ "mesh": 0 })).collect();
        })
        .unwrap_err();
        assert!(e.contains("more than"), "{e}");
    }

    #[test]
    fn cut_and_changed_files_never_panic() {
        let (j, bin) = triangle();
        let file = glb(&j, &bin);
        for n in 0..file.len() {
            let _ = parse(&file[..n]);
        }
        // A small own generator instead of a fuzzing dependency.
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        for _ in 0..20_000 {
            let mut f = file.clone();
            for _ in 0..1 + next() % 4 {
                let at = next() % f.len();
                f[at] = next() as u8;
            }
            let _ = parse(&f);
        }
    }

    #[test]
    fn quantised_data_and_texture_transform() {
        let mut bin = Vec::new();
        for v in [[0i16, 0, 0, 0], [32767, 0, 0, 0], [0, 0, -32767, 0]] {
            v.iter().for_each(|c| bin.extend(c.to_le_bytes()));
        }
        for uv in [[0u8, 0], [255, 0], [0, 255]] {
            bin.extend(uv);
        }
        let (mut j, _) = triangle();
        j["bufferViews"] = json!([{ "buffer": 0, "byteLength": 24, "byteStride": 8 }, { "buffer": 0, "byteOffset": 24, "byteLength": 6 }]);
        j["accessors"] = json!([
            { "bufferView": 0, "componentType": 5122, "normalized": true, "count": 3, "type": "VEC3" },
            { "bufferView": 1, "componentType": 5121, "normalized": true, "count": 3, "type": "VEC2" }
        ]);
        j["meshes"][0]["primitives"][0] = json!({ "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "material": 0 });
        j["materials"] = json!([{ "name": "a", "pbrMetallicRoughness": { "baseColorTexture": {
            "index": 0, "extensions": { "KHR_texture_transform": { "scale": [2, 3], "offset": [0.5, 0] } } } } }]);
        let m = parse(&glb(&j, &bin)).unwrap();
        assert_eq!(m.parts[0].positions, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]]);
        assert_eq!(m.parts[0].uvs, [[0.5, 0.0], [2.5, 0.0], [0.5, 3.0]]);
        assert_eq!(m.materials[m.parts[0].material].image, None, "texture 0 does not exist");
    }
}
