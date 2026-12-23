//! Writes a [`Model`] as GLB: the built-in circuit as an example file, and test files for the reader.

use serde_json::{Value, json};

use crate::model::{Alpha, ImageData, Model};

pub fn container(json: &[u8], bin: &[u8]) -> Vec<u8> {
    let pad = |n: usize| n.next_multiple_of(4);
    let total = 12 + 8 + pad(json.len()) + 8 + pad(bin.len());
    let mut out = Vec::with_capacity(total);
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    for (kind, data, fill) in [(b"JSON", json, b' '), (b"BIN\0", bin, 0)] {
        out.extend((pad(data.len()) as u32).to_le_bytes());
        out.extend(kind);
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), fill);
    }
    out
}

struct Buffers {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Buffers {
    fn view(&mut self, bytes: &[u8]) -> usize {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        self.views.push(json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() }));
        self.bin.extend(bytes);
        self.views.len() - 1
    }

    fn floats<const N: usize>(&mut self, data: &[[f32; N]], bounds: bool) -> usize {
        let bytes: Vec<u8> = data.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes);
        let kind = ["SCALAR", "VEC2", "VEC3", "VEC4"][N - 1];
        let mut a = json!({ "bufferView": view, "componentType": 5126, "count": data.len(), "type": kind });
        if bounds {
            let fold = |start: f32, f: fn(f32, f32) -> f32| -> Vec<f32> {
                (0..N).map(|i| data.iter().fold(start, |m, v| f(m, v[i]))).collect()
            };
            a["min"] = json!(fold(f32::INFINITY, f32::min));
            a["max"] = json!(fold(f32::NEG_INFINITY, f32::max));
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }
}

pub fn write(model: &Model) -> Result<Vec<u8>, String> {
    let mut b = Buffers { bin: Vec::new(), views: Vec::new(), accessors: Vec::new() };
    let mut images = Vec::new();
    for img in &model.images {
        let png;
        let (bytes, mime): (&[u8], _) = match img {
            ImageData::Encoded(e) => (&e[..], if e.starts_with(&[0xFF, 0xD8]) { "image/jpeg" } else { "image/png" }),
            ImageData::Rgba { width, height, pixels } => {
                let mut out = std::io::Cursor::new(Vec::new());
                image::RgbaImage::from_raw(*width, *height, pixels.clone())
                    .ok_or("image size does not fit its pixels")?
                    .write_to(&mut out, image::ImageFormat::Png)
                    .map_err(|e| e.to_string())?;
                png = out.into_inner();
                (png.as_slice(), "image/png")
            }
            ImageData::Missing(why) => return Err(why.clone()),
        };
        images.push(json!({ "bufferView": b.view(bytes), "mimeType": mime }));
    }
    let materials: Vec<Value> = model
        .materials
        .iter()
        .map(|m| {
            let mut pbr = json!({ "baseColorFactor": m.color, "metallicFactor": 0.0 });
            if let Some(i) = m.image {
                pbr["baseColorTexture"] = json!({ "index": i });
            }
            let alpha = match m.alpha {
                Alpha::Opaque => "OPAQUE",
                Alpha::Mask => "MASK",
                Alpha::Blend => "BLEND",
            };
            json!({ "name": m.name, "pbrMetallicRoughness": pbr, "alphaMode": alpha, "doubleSided": m.double_sided })
        })
        .collect();
    let (mut nodes, mut meshes) = (Vec::new(), Vec::new());
    for p in &model.parts {
        let mut attributes = json!({ "POSITION": b.floats(&p.positions, true) });
        if !p.normals.is_empty() {
            attributes["NORMAL"] = json!(b.floats(&p.normals, false));
        }
        if !p.uvs.is_empty() {
            attributes["TEXCOORD_0"] = json!(b.floats(&p.uvs, false));
        }
        if !p.colors.is_empty() {
            attributes["COLOR_0"] = json!(b.floats(&p.colors, false));
        }
        let bytes: Vec<u8> = p.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
        let view = b.view(&bytes);
        b.accessors.push(json!({ "bufferView": view, "componentType": 5125, "count": p.triangles.len() * 3, "type": "SCALAR" }));
        nodes.push(json!({ "name": p.node, "mesh": meshes.len() }));
        meshes.push(json!({ "name": p.mesh, "primitives": [
            { "attributes": attributes, "indices": b.accessors.len() - 1, "material": p.material }
        ] }));
    }
    let mut root = json!({
        "asset": { "version": "2.0", "generator": "tmf-track3d" },
        "scene": 0,
        "scenes": [{ "nodes": (0..nodes.len()).collect::<Vec<_>>() }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": b.accessors,
        "bufferViews": b.views,
        "buffers": [{ "byteLength": b.bin.len() }]
    });
    if !images.is_empty() {
        root["textures"] = (0..images.len()).map(|i| json!({ "source": i, "sampler": 0 })).collect();
        root["samplers"] = json!([{}]);
        root["images"] = json!(images);
    }
    Ok(container(&serde_json::to_vec(&root).map_err(|e| e.to_string())?, &b.bin))
}
