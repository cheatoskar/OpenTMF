//! How much memory the pictures of a small file may take, packed and unpacked.

use serde_json::json;
use std::collections::BTreeSet;
use tmf_track3d::mesh::{TEXTURE_PREFIX, Visual, WHITE, picture};
use tmf_track3d::model::{ImageData, Model};
use tmf_track3d::{circuit, glb, glb_write};

/// A model with one triangle and one material for each picture; `views`: offset and length of each in `bytes`.
fn file(bytes: &[u8], views: &[(usize, usize)]) -> Vec<u8> {
    let mut bin: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let start = bin.len();
    bin.extend(bytes);
    let mut all = vec![json!({ "buffer": 0, "byteLength": start })];
    let (mut images, mut textures, mut materials, mut parts) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (i, (at, len)) in views.iter().enumerate() {
        let view = json!({ "buffer": 0, "byteOffset": start + at, "byteLength": len });
        // The same picture again names the same view.
        let known = all.iter().position(|v| *v == view).unwrap_or_else(|| {
            all.push(view);
            all.len() - 1
        });
        images.push(json!({ "bufferView": known, "mimeType": "image/png" }));
        textures.push(json!({ "source": i }));
        materials.push(json!({ "name": format!("asphalt {i}"), "pbrMetallicRoughness": { "baseColorTexture": { "index": i } } }));
        parts.push(json!({ "attributes": { "POSITION": 0 }, "material": i }));
    }
    let root = json!({
        "asset": { "version": "2.0" },
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": parts }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" }],
        "bufferViews": all,
        "buffers": [{ "byteLength": bin.len() }],
        "images": images,
        "textures": textures,
        "materials": materials,
    });
    glb_write::container(&serde_json::to_vec(&root).unwrap(), &bin)
}

/// Bytes the pictures of a model hold, each block of memory once.
fn held(m: &Model) -> usize {
    let blocks: BTreeSet<(usize, usize)> = m.images.iter().filter_map(|i| if let ImageData::Encoded(d) = i { Some((d.as_ptr() as usize, d.len())) } else { None }).collect();
    blocks.iter().map(|b| b.1).sum()
}

fn plain(side: u32, shade: u8) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::GrayImage::from_pixel(side, side, image::Luma([shade])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn drawn(file: &[u8]) -> Visual {
    picture(&glb::parse(file).unwrap(), &circuit::build().1, None)
}

/// Pictures the renderer asks for: how many, and their pixels in bytes.
fn loaded(v: &Visual) -> (usize, usize) {
    let paths: BTreeSet<&String> = v.materials.iter().flat_map(|m| &m.bitmap_paths).filter(|p| p.starts_with(TEXTURE_PREFIX) && *p != WHITE).collect();
    (paths.len(), paths.iter().map(|p| v.texture(p).unwrap().map_or(0, |(_, _, pixels)| pixels.len())).sum())
}

#[test]
fn a_picture_used_often_is_in_memory_once() {
    let m = glb::parse(&file(&vec![0; 15 << 20], &[(0, 15 << 20); 32])).unwrap();
    println!("32 times one picture of 15 MB: {} MB", held(&m) >> 20);
    assert_eq!((held(&m), m.images.len()), (15 << 20, 32));
    let png = plain(256, 90);
    let v = drawn(&file(&png, &[(0, png.len()); 32]));
    println!("32 materials with one picture: {:?} pictures and bytes loaded", loaded(&v));
    assert_eq!((v.materials.len(), loaded(&v)), (33, (1, 256 * 256 * 4)));
}

#[test]
fn all_packed_pictures_together_have_a_limit() {
    let views: Vec<(usize, usize)> = (0..32).map(|i| (i, 15 << 20)).collect();
    let m = glb::parse(&file(&vec![0; (15 << 20) + 32], &views)).unwrap();
    println!("32 pictures of 15 MB that overlap: {} MB", held(&m) >> 20);
    assert!(held(&m) <= 128 << 20 && m.warnings.iter().any(|w| w.contains("too much image data")), "{:?}", m.warnings);
}

#[test]
fn all_unpacked_pictures_together_have_a_limit() {
    let mut bytes = Vec::new();
    let views: Vec<(usize, usize)> = (0..5)
        .map(|i| {
            let png = plain(8192, i);
            bytes.extend(&png);
            (bytes.len() - png.len(), png.len())
        })
        .collect();
    let file = file(&bytes, &views);
    let (n, pixels) = loaded(&drawn(&file));
    println!("a file of {} kB: {n} pictures, {} MB unpacked", file.len() >> 10, pixels >> 20);
    assert!(n == 5 && pixels <= 1 << 30, "smaller, but all there");
}

#[test]
fn ordinary_pictures_stay_as_they_are() {
    let (a, b) = (plain(1024, 1), plain(2048, 2));
    let bytes = [&a[..], &b].concat();
    let v = drawn(&file(&bytes, &[(0, a.len()), (a.len(), b.len())]));
    assert_eq!(loaded(&v), (2, (1024 * 1024 + 2048 * 2048) * 4));
}
