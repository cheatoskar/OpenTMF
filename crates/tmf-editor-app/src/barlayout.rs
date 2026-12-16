//! Layout of the editor's control bar, read from the game's own `UIConstruction2.Solid.Gbx`.
//!
//! The solid is the whole bar as flat quads: one tree node per control (`ButtonUndo`, `Bloc1Icon`,
//! `OverlayAuthorName`, ...) whose quad gives the place (solid units, x grows to the left of the
//! screen) and whose texture coordinates pick the icon cell. The quad named `Background` spans
//! the `EditorBackground` image, so every other quad maps onto that image by a plain scale.

use glam::{Mat4, Vec3};
use tmf_gbx::archive::{Archive, NodeDump, NodeRef, Options, Value, read_archive_with};
use tmf_pak::PackSet;

pub const SOLID: &str = r"Interface\Media\Solid\UIConstruction2.Solid.Gbx";

/// One control quad.
#[derive(Clone, Debug, PartialEq)]
pub struct Quad {
    pub name: String,
    /// Material path (`UI2Buttons`, `UIBorders`, `UI2Background`).
    pub material: String,
    /// Solid-space x/y extent: min x, min y, max x, max y.
    pub rect: [f32; 4],
    /// Texture rectangle u0, v0, u1, v1, v counted upward from the bottom of the image.
    pub uv: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub struct BarLayout {
    pub quads: Vec<Quad>,
}

impl BarLayout {
    pub fn load(set: &PackSet) -> Option<BarLayout> {
        let r = set.resolve(SOLID)?;
        let a = read_archive_with(set.open_stream_ref(r).ok()?, &Options { keep_skipped: true, ..Options::default() });
        let tree = a.root()?.chunk(0x0900_5011)?.field("tree")?.as_node()?;
        let mut out = BarLayout::default();
        walk(&a, tree, Mat4::IDENTITY, "", &mut out.quads, 0);
        Some(out)
    }

    pub fn get(&self, name: &str) -> Option<&Quad> {
        self.quads.iter().find(|q| q.name == name)
    }

    /// Maps solid space onto the pixel rectangle of the `Background` quad in the
    /// `EditorBackground` image (2048x512): returns the image-pixel rectangle of `q`.
    pub fn image_rect(&self, q: &Quad, image: [f32; 2]) -> Option<[f32; 4]> {
        let bg = self.get("Background")?;
        let (w, h) = (bg.rect[2] - bg.rect[0], bg.rect[3] - bg.rect[1]);
        // x is mirrored: the largest x is the left edge of the image.
        let px = |x: f32| (bg.rect[2] - x) / w * image[0];
        let py = |y: f32| (bg.rect[3] - y) / h * image[1];
        Some([px(q.rect[2]), py(q.rect[3]), px(q.rect[0]), py(q.rect[1])])
    }
}

fn node(a: &Archive, r: NodeRef) -> Option<&NodeDump> {
    a.nodes.get(&r.index()?)
}

fn bytes(v: &Value) -> Option<&[u8]> {
    match v {
        Value::Bytes { len, preview } if preview.len() == *len => Some(preview),
        Value::Array { count, stride, preview } if preview.len() == *count as usize * stride => Some(preview),
        _ => None,
    }
}

fn walk(a: &Archive, r: NodeRef, parent: Mat4, owner: &str, out: &mut Vec<Quad>, depth: u32) {
    let Some(n) = node(a, r).filter(|_| depth < 16) else { return };
    let name = n.field("name").and_then(Value::as_str).unwrap_or("");
    let loc = n.chunk(0x0904_f01a).and_then(|c| c.field("location")).and_then(Value::as_floats);
    let local = match loc {
        Some(l) if l.len() == 12 => Mat4::from_cols_array(&[l[0], l[1], l[2], 0.0, l[3], l[4], l[5], 0.0, l[6], l[7], l[8], 0.0, l[9], l[10], l[11], 1.0]),
        _ => Mat4::IDENTITY,
    };
    let m = parent * local;
    let owner = if name.is_empty() || name.contains("_Deco") { owner } else { name };
    if let Some(c) = n.chunk(0x0904_f016) {
        let visual = c.field("visual").and_then(Value::as_node).and_then(|v| node(a, v));
        let shader = c.field("shader").and_then(Value::as_node);
        if let (Some(v), Some(shader)) = (visual, shader)
            && let Some(q) = quad(a, v, m, owner, shader)
        {
            out.push(q);
        }
    }
    let children = n.chunk(0x0904_f006).and_then(|c| c.field("children")).and_then(Value::as_list).unwrap_or(&[]);
    for ch in children {
        if let Some(cr) = ch.as_node() {
            walk(a, cr, m, owner, out, depth + 1);
        }
    }
}

fn quad(a: &Archive, v: &NodeDump, m: Mat4, owner: &str, shader: NodeRef) -> Option<Quad> {
    let geo = v.chunk(0x0900_600e)?;
    let flags = geo.field("flags")?.as_u32()?;
    let count = geo.field("vertex_count")?.as_u32()? as usize;
    let stride = tmf_gbx::archive::vertex_stride(flags) as usize;
    let raw = bytes(v.chunk(0x0902_c004)?.field("vertices")?)?;
    if count == 0 || raw.len() != count * stride {
        return None;
    }
    let s = geo.field("tex_coords")?.as_list()?.first()?.as_struct()?;
    let kind = s.iter().find(|f| f.name == "kind")?.value.as_u32()? & 0xff;
    let uv = bytes(&s.iter().find(|f| f.name == "data")?.value)?;
    let ust = *[8usize, 12, 16].get(kind as usize)?;
    if uv.len() != count * ust {
        return None;
    }
    let f = |b: &[u8], o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    let (mut ulo, mut uhi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for i in 0..count {
        let p = m.transform_point3(Vec3::new(f(raw, i * stride), f(raw, i * stride + 4), f(raw, i * stride + 8)));
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
            let t = f(uv, i * ust + 4 * k);
            ulo[k] = ulo[k].min(t);
            uhi[k] = uhi[k].max(t);
        }
    }
    let material = match shader {
        NodeRef::External(i) => a.ref_path(SOLID, i).unwrap_or_default(),
        _ => String::new(),
    };
    Some(Quad { name: owner.to_string(), material, rect: [lo[0], lo[1], hi[0], hi[1]], uv: [ulo[0], ulo[1], uhi[0], uhi[1]] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the game packs"]
    fn layout_matches_the_bar_image() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = PackSet::open(&packs).unwrap();
        let l = BarLayout::load(&set).expect("solid");
        let px = |n: &str| l.image_rect(l.get(n).unwrap_or_else(|| panic!("{n}")), [2048.0, 512.0]).unwrap();
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.5);
        assert!(near(px("Background"), [0.0, 0.0, 2048.0, 512.0]));
        // Nine folder slots of 129 px across the strip of the image (438..1612).
        assert!(near(px("Bloc1Directory"), [449.6, 293.6, 578.6, 422.6]));
        assert!(near(px("Bloc9Directory"), [1481.6, 293.6, 1610.6, 422.6]));
        // Pill buttons, and the quad of the save button covers cell (64, 384, 64) of the 512 sheet.
        assert!(near(px("ButtonQuit"), [20.4, 15.2, 87.0, 81.9]));
        let q = l.get("ButtonSave").unwrap();
        assert!((q.uv[0] - 0.125).abs() < 0.01 && (q.uv[1] - 0.125).abs() < 0.01 && (q.uv[2] - 0.25).abs() < 0.01);
        for n in ["ButtonTest", "ButtonValidate", "ButtonObjectives", "ButtonReplay", "ButtonUndo", "ButtonRedo", "ButtonUnderGround", "ButtonEraser", "3DView"] {
            assert!(l.get(n).is_some(), "{n}");
        }
    }

    #[test]
    #[ignore = "needs the game packs"]
    fn dump_layout() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = PackSet::open(&packs).unwrap();
        let l = BarLayout::load(&set).expect("solid");
        for q in &l.quads {
            let px = l.image_rect(q, [2048.0, 512.0]).unwrap();
            eprintln!(
                "{:22} {:>8.1} {:>7.1} {:>7.1} {:>7.1} uv {:.3} {:.3} {:.3} {:.3} {}",
                q.name,
                px[0],
                px[1],
                px[2],
                px[3],
                q.uv[0],
                q.uv[1],
                q.uv[2],
                q.uv[3],
                q.material.rsplit('\\').next().unwrap_or("")
            );
        }
        assert!(l.get("Background").is_some());
    }

    #[test]
    #[ignore = "needs the game packs; prints the strings of a pack file named in TMF_STRINGS"]
    fn pack_strings() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = PackSet::open(&packs).unwrap();
        let path = std::env::var("TMF_STRINGS").unwrap();
        let bytes = set.read(&path).unwrap();
        let body = tmf_gbx::gbx::Gbx::parse(&bytes).map(|g| g.body).unwrap_or(bytes);
        let mut cur = Vec::new();
        for &b in &body {
            if (32..127).contains(&b) {
                cur.push(b);
            } else {
                if cur.len() >= 4 {
                    eprintln!("{}", String::from_utf8_lossy(&cur));
                }
                cur.clear();
            }
        }
    }

    #[test]
    #[ignore = "needs the game packs; prints folder, words and pack path of the Stadium blocks"]
    fn catalog_words() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = PackSet::open(&packs).unwrap();
        let cat = tmf_editor::catalog::BlockCatalog::load(&set, Some("Stadium")).unwrap();
        let mut v: Vec<_> = cat.blocks.values().collect();
        v.sort_by_key(|b| (b.collector_words[2], b.name.clone()));
        for b in v {
            eprintln!("{:6} {:40} {:28} {:?} {}", b.catalog_position, b.name, b.folder, b.collector_words, b.pack_path);
        }
    }
}
