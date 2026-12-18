//! Visual parts of a `CPlugSolid` tree (geometry, material, tree locations, `CFuncTreeRotate`) and the
//! `CSceneObjectLink` location under which a block's mobil carries a linked mobil (the Rally windmill blades).

use tmf_pak::PackSet;

use crate::archive::{Archive, NodeDump, NodeRef, Options, Value, VertexAttr, VertexLayout, read_archive_with};

/// `CFuncTreeRotate` (chunk 0x0501e001: axis, angle from/to) with its `CFuncPlug` timing (chunk 0x0500b005).
/// `Compute`: angle = from + (to - from) * u with u the cycle position, then the tree's rotation
/// is replaced by the rotation about the normalised axis (tree rotation setter).
#[derive(Clone, Debug, PartialEq)]
pub struct TreeRotate {
    pub axis: [f32; 3],
    pub period_s: f32,
    pub phase: f32,
    pub angle_from: f32,
    pub angle_to: f32,
}

#[derive(Clone, Debug, Default)]
pub struct VisualMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// RGBA 0..1; white when the visual stores none.
    pub colors: Vec<[f32; 4]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct TreeNode {
    /// `GmIso4` of chunk 0x0904f01a: 3x3 rotation (row-major), then translation.
    pub location: [f32; 12],
    pub rotate: Option<TreeRotate>,
}

#[derive(Clone, Debug)]
pub struct SolidPart {
    /// Plain pack path of the material.
    pub material: String,
    pub mesh: VisualMesh,
    /// Trees from the solid's root down to the one holding the visual.
    pub trees: Vec<TreeNode>,
}

fn read(packs: &PackSet, path: &str) -> Option<Archive> {
    let r = packs.resolve(path)?;
    let a = read_archive_with(packs.open_stream_ref(r).ok()?, &Options { keep_skipped: true, ..Options::default() });
    a.root().is_some().then_some(a)
}

fn node<'a>(a: &'a Archive, v: Option<&Value>) -> Option<&'a NodeDump> {
    match v?.as_node()? {
        NodeRef::External(_) | NodeRef::Null | NodeRef::Deferred => None,
        r => a.nodes.get(&r.index()?),
    }
}

fn external(a: &Archive, src: &str, v: Option<&Value>) -> Option<String> {
    let NodeRef::External(i) = v?.as_node()? else { return None };
    a.ref_path(src, i).or_else(|| a.external_path(i)).filter(|p| !p.is_empty())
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
    let c = |s: u32| ((((w >> s) & 0x3ff) as i32) << 22 >> 22) as f32 / 511.0;
    [c(0), c(10), c(20)]
}

fn rotate_of(n: &NodeDump) -> Option<TreeRotate> {
    if n.class_id != 0x0501_e000 {
        return None;
    }
    let c = n.chunk(0x0501_e001)?;
    let axis = c.field("axis")?.as_floats()?;
    let params = c.field("params")?.as_floats()?;
    let plug = n.chunk(0x0500_b005)?;
    Some(TreeRotate {
        axis: [*axis.first()?, *axis.get(1)?, *axis.get(2)?],
        period_s: plug.field("period")?.as_f32()?,
        phase: plug.field("phase").and_then(Value::as_f32).unwrap_or(0.0),
        angle_from: *params.first()?,
        angle_to: *params.get(1)?,
    })
}

/// Indexed triangles of a `CPlugVisualIndexedTriangles` (vertex layout [`VertexLayout`], first UV set).
pub fn visual_mesh(v: &NodeDump) -> Option<VisualMesh> {
    let geo = v.chunk(0x0900_600e)?;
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
    let mut m = VisualMesh::default();
    for i in 0..count {
        let o = i * stride;
        m.positions.push([f32_at(raw, o), f32_at(raw, o + 4), f32_at(raw, o + 8)]);
        m.normals.push(match layout.normal {
            VertexAttr::Float => [f32_at(raw, o + 12), f32_at(raw, o + 16), f32_at(raw, o + 20)],
            VertexAttr::Packed => snorm10(u32::from_le_bytes(raw[o + 12..o + 16].try_into().unwrap())),
            VertexAttr::Absent => [0.0, 1.0, 0.0],
        });
        m.colors.push(match layout.color {
            VertexAttr::Float => [f32_at(raw, o + co), f32_at(raw, o + co + 4), f32_at(raw, o + co + 8), f32_at(raw, o + co + 12)],
            // BGRA
            VertexAttr::Packed => {
                let c = &raw[o + co..o + co + 4];
                [c[2] as f32 / 255.0, c[1] as f32 / 255.0, c[0] as f32 / 255.0, c[3] as f32 / 255.0]
            }
            VertexAttr::Absent => [1.0; 4],
        });
        m.uvs.push(uv.map_or([0.0; 2], |(d, st)| [f32_at(d, i * st), f32_at(d, i * st + 4)]));
    }
    let ib = bytes(v.chunk(0x0906_a001)?.field("indices")?)?;
    m.indices = ib.as_chunks::<2>().0.iter().map(|c| u32::from(u16::from_le_bytes(*c))).collect();
    (m.indices.len().is_multiple_of(3) && m.indices.iter().all(|&i| (i as usize) < count)).then_some(m)
}

fn walk(packs: &PackSet, a: &Archive, src: &str, tree: &NodeDump, trees: &mut Vec<TreeNode>, out: &mut Vec<SolidPart>, mips: bool) {
    let location = tree
        .chunk(0x0904_f01a)
        .and_then(|c| c.field("location"))
        .and_then(Value::as_floats)
        .and_then(|l| <[f32; 12]>::try_from(l).ok())
        .unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    let func = tree.chunk(0x0904_f011).and_then(|c| c.field("func"));
    let rotate = match func.and_then(Value::as_node) {
        Some(NodeRef::External(_)) => external(a, src, func).and_then(|p| read(packs, &p)).and_then(|f| f.root().and_then(rotate_of)),
        _ => node(a, func).and_then(rotate_of),
    };
    trees.push(TreeNode { location, rotate });
    if let Some(c) = tree.chunk(0x0904_f016)
        && let Some(material) = external(a, src, c.field("shader"))
        && let Some(mesh) = node(a, c.field("visual")).and_then(visual_mesh)
    {
        out.push(SolidPart { material, mesh, trees: trees.clone() });
    }
    for ch in tree.chunk(0x0904_f006).and_then(|c| c.field("children")).and_then(Value::as_list).unwrap_or(&[]) {
        if let Some(n) = ch.as_node().and_then(|r| a.nodes.get(&r.index()?)) {
            walk(packs, a, src, n, trees, out, mips);
        }
    }
    // `CPlugTreeVisualMip` keeps its detail levels in chunk 0x09015002, not among the children.
    if mips {
        for level in tree.chunk(0x0901_5002).and_then(|c| c.field("levels")).and_then(Value::as_list).unwrap_or(&[]) {
            let t = level.as_struct().and_then(|f| f.iter().find(|f| f.name == "tree")).and_then(|f| f.value.as_node());
            if let Some(n) = t.and_then(|r| a.nodes.get(&r.index()?)) {
                walk(packs, a, src, n, trees, out, mips);
            }
        }
    }
    trees.pop();
}

/// Every visual of the solid at `path` (plain pack path) with its material and tree chain.
pub fn solid_parts(packs: &PackSet, path: &str) -> Vec<SolidPart> {
    let Some(a) = read(packs, path) else { return Vec::new() };
    let Some(tree) = a.root().and_then(|r| node(&a, r.chunk(0x0900_5011).and_then(|c| c.field("tree")))) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    walk(packs, &a, path, tree, &mut Vec::new(), &mut out, false);
    out
}

/// [`solid_parts`] plus the visuals of every detail level of a `CPlugTreeVisualMip` (the shim places such
/// solids by one of their levels).
pub fn solid_parts_with_mips(packs: &PackSet, path: &str) -> Vec<SolidPart> {
    let Some(a) = read(packs, path) else { return Vec::new() };
    let Some(tree) = a.root().and_then(|r| node(&a, r.chunk(0x0900_5011).and_then(|c| c.field("tree")))) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    walk(packs, &a, path, tree, &mut Vec::new(), &mut out, true);
    out
}

fn refs<'a>(a: &'a Archive, src: &'a str) -> impl Iterator<Item = String> + 'a {
    a.refs.refs.iter().filter_map(move |r| a.refs.resolve(src, r))
}

fn eq_path(a: &str, b: &str) -> bool {
    let p = |s: &str| s.rsplit_once(':').map_or(s, |(_, r)| r).replace('/', "\\").to_ascii_lowercase();
    p(a) == p(b)
}

/// Location of the `CSceneObjectLink` (chunk 0x0a014001, `GmIso4`) through which a mobil of block `block_name`
/// (`<env>\TrackManiaElementDesc\TrackManiaElementDescClassic\<block>.TMEDClassic.Gbx`) carries the mobil whose
/// solid is `solid_path`. FV keeps only the block placement for such links.
pub fn link_location(packs: &PackSet, env: &str, block_name: &str, solid_path: &str) -> Option<[f32; 12]> {
    let info_path = format!("{env}\\TrackManiaElementDesc\\TrackManiaElementDescClassic\\{block_name}.TMEDClassic.Gbx");
    let info = read(packs, &info_path)?;
    let mobils: Vec<String> = refs(&info, &info_path).filter(|p| p.to_ascii_lowercase().ends_with(".mobil.gbx")).collect();
    for mp in mobils {
        let Some(m) = read(packs, &mp) else { continue };
        for n in m.nodes.values().filter(|n| n.class_id == 0x0a01_4000) {
            let Some(c) = n.chunk(0x0a01_4001) else { continue };
            let Some(linked) = external(&m, &mp, c.field("mobil")) else { continue };
            let Some(lm) = read(packs, &linked) else { continue };
            let solid = refs(&lm, &linked).find(|p| p.to_ascii_lowercase().ends_with(".solid.gbx"));
            if solid.is_some_and(|s| eq_path(&s, solid_path))
                && let Some(l) = c.field("location").and_then(Value::as_floats).and_then(|l| <[f32; 12]>::try_from(l).ok())
            {
                return Some(l);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs game data"]
    fn rally_windmill_blades() {
        let dir = tmf_paths::find_packs(None).expect("packs");
        let packs = PackSet::open(dir).expect("open packs");
        let parts = solid_parts(&packs, "Rally\\Media\\Solid\\Pale2.Solid.Gbx");
        assert_eq!(parts.len(), 1);
        let p = &parts[0];
        assert!(p.material.ends_with("RallyWindMillWings.Material.Gbx"), "{}", p.material);
        assert_eq!(p.mesh.positions.len(), 932);
        assert_eq!(p.mesh.indices.len(), 1446);
        let r = p.trees[0].rotate.as_ref().expect("rotate");
        assert_eq!(r.axis, [0.0, 1.0, 0.0]);
        assert_eq!(r.period_s, 8.0);
        assert!((r.angle_to - std::f32::consts::TAU).abs() < 1e-5);
        let l = link_location(&packs, "Rally", "RallyWindmill", "Rally\\Media\\Solid\\Pale2.Solid.Gbx").expect("link");
        assert_eq!(&l[9..], &[32.1, 24.6, 4.7]);
        assert_eq!(&l[..9], &[-1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, -1.0, 0.0]);
    }
}
