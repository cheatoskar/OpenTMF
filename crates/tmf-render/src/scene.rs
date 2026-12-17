//! CPU side of the scene: vertex/instance formats, grouping into instanced draws, culling and
//! transparent sorting. Testable without a GPU.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use tmf_scene::{RenderLayer, RenderScene};

use crate::material::MaterialClass;

/// Culling cell size in metres; groups are split per cell.
pub const CELL: f32 = 128.0;

/// 44 bytes; normal as Snorm8, colour as Unorm8, uv1 = lightmap UV, uv2 = the mesh's second
/// texture set (occlusion and lighting maps of the block shaders).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct GpuVertex {
    pub pos: [f32; 3],
    pub normal: [i8; 4],
    pub color: [u8; 4],
    pub uv0: [f32; 2],
    pub uv1: [f32; 2],
    pub uv2: [f32; 2],
}

/// 80 bytes: affine matrix as three rows; `lm` = lightmap rect (scale uv, offset uv; scale 0 =
/// none); `misc` = (material, class, tint RGBA8, flags).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct GpuInstance {
    pub rows: [[f32; 4]; 3],
    pub lm: [f32; 4],
    pub misc: [u32; 4],
}

pub const WHITE_RGBA8: u32 = 0xffff_ffff;

pub fn pack_rgba8(c: [f32; 4]) -> u32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    q(c[0]) | (q(c[1]) << 8) | (q(c[2]) << 16) | (q(c[3]) << 24)
}

pub(crate) fn snorm8(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

impl GpuInstance {
    pub fn new(m: Mat4, lm: [f32; 4], material: u32, class: MaterialClass, tint: u32) -> Self {
        let t = m.transpose();
        GpuInstance {
            rows: [
                t.x_axis.to_array(),
                t.y_axis.to_array(),
                t.z_axis.to_array(),
            ],
            lm,
            misc: [material, class.index(), tint, 0],
        }
    }
}

/// `uv0.v` is flipped: the pack meshes store it bottom-up relative to the DDS rows (checked against
/// the "Trackmania United" banners and flag strips of the C15 start in TMVS capture 404).
pub fn convert_vertex(v: &tmf_scene::Vertex, uv1: [f32; 2], uv2: [f32; 2]) -> GpuVertex {
    let n = Vec3::from_array(v.normal).normalize_or_zero();
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    GpuVertex {
        pos: v.position,
        normal: [snorm8(n.x), snorm8(n.y), snorm8(n.z), 0],
        color: [c(v.color[0]), c(v.color[1]), c(v.color[2]), c(v.color[3])],
        uv0: [v.uv0[0], 1.0 - v.uv0[1]],
        uv1,
        uv2: [uv2[0], 1.0 - uv2[1]],
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MeshRange {
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    pub center: Vec3,
    pub radius: f32,
    /// Local axis-aligned bounds.
    pub lo: Vec3,
    pub hi: Vec3,
}

pub fn mesh_aabb(vs: &[tmf_scene::Vertex]) -> (Vec3, Vec3) {
    if vs.is_empty() {
        return (Vec3::ZERO, Vec3::ZERO);
    }
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for v in vs {
        let p = Vec3::from_array(v.position);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    (lo, hi)
}

pub fn mesh_bounds(vs: &[tmf_scene::Vertex]) -> (Vec3, f32) {
    let (lo, hi) = mesh_aabb(vs);
    ((lo + hi) * 0.5, (hi - lo).length() * 0.5)
}

/// One instanced draw: shared mesh, class, shading model, cell and (without bindless) texture slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawGroup {
    pub class: MaterialClass,
    /// Shading model of all its materials (selects the pipeline variant).
    pub shading: u32,
    /// Always 0 with bindless.
    pub slot: u32,
    pub mesh: u32,
    pub first_instance: u32,
    pub count: u32,
    pub center: Vec3,
    pub radius: f32,
}

pub struct BuiltScene {
    pub instances: Vec<GpuInstance>,
    /// Scene instance index per GPU instance (for lightmap rects).
    pub scene_index: Vec<u32>,
    pub groups: Vec<DrawGroup>,
}

pub struct MaterialInfo<'a> {
    pub class: &'a [MaterialClass],
    pub slot: &'a [u32],
    /// Missing entries count as 0.
    pub shading: &'a [u32],
    /// `false`: not drawn (missing entries count as drawn).
    pub visible: &'a [bool],
}

/// Groups by (class, shading, slot, mesh, cell). With `merge_materials` (bindless: the material index lives
/// in the instance) different materials on one mesh share a draw. Only visible LOD 0 instances: the game's
/// distance switch to the coarser levels (0/32 m ...) is not applied, level 0 is
/// drawn at every distance (closer to the captures and cheaper than hiding the culled level in the vertex shader).
pub fn build_groups(
    scene: &RenderScene,
    ranges: &[MeshRange],
    mats: &MaterialInfo,
    merge_materials: bool,
    lm_rects: Option<&[[f32; 4]]>,
    cell: &dyn Fn(&MeshRange) -> f32,
) -> BuiltScene {
    struct Item {
        key: (MaterialClass, u32, u32, u32, i32, i32),
        inst: GpuInstance,
        scene_index: u32,
        center: Vec3,
        radius: f32,
    }
    let mut items = Vec::with_capacity(scene.instances.len());
    for (si, i) in scene.instances.iter().enumerate() {
        if !i.visible || i.lod_level != 0 {
            continue;
        }
        let Some(r) = ranges.get(i.mesh as usize) else {
            continue;
        };
        if r.index_count == 0 {
            continue;
        }
        let mi = i.material as usize;
        if !mats.visible.get(mi).copied().unwrap_or(true) {
            continue;
        }
        let class = if i.layer == RenderLayer::Background {
            MaterialClass::Sky
        } else {
            mats.class.get(mi).copied().unwrap_or(MaterialClass::Opaque)
        };
        let slot = if merge_materials {
            0
        } else {
            mats.slot.get(mi).copied().unwrap_or(0)
        };
        let m = Mat4::from_cols_array_2d(&i.transform);
        let scale = m
            .x_axis
            .truncate()
            .length()
            .max(m.y_axis.truncate().length())
            .max(m.z_axis.truncate().length());
        let t = m.w_axis.truncate();
        let lm = lm_rects
            .and_then(|r| r.get(si).copied())
            .unwrap_or([0.0; 4]);
        let material = if mi < mats.class.len() { i.material } else { 0 };
        let shading = mats.shading.get(mi).copied().unwrap_or(0);
        let cell = cell(r);
        items.push(Item {
            key: (
                class,
                shading,
                slot,
                i.mesh,
                (t.x / cell).floor() as i32,
                (t.z / cell).floor() as i32,
            ),
            inst: GpuInstance::new(m, lm, material, class, WHITE_RGBA8),
            scene_index: si as u32,
            center: m.transform_point3(r.center),
            radius: r.radius * scale,
        });
    }
    items.sort_by_key(|it| it.key);

    let mut out = BuiltScene {
        instances: Vec::with_capacity(items.len()),
        scene_index: Vec::with_capacity(items.len()),
        groups: Vec::new(),
    };
    let mut s = 0;
    while s < items.len() {
        let key = items[s].key;
        let mut e = s;
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        while e < items.len() && items[e].key == key {
            let it = &items[e];
            lo = lo.min(it.center - Vec3::splat(it.radius));
            hi = hi.max(it.center + Vec3::splat(it.radius));
            out.instances.push(it.inst);
            out.scene_index.push(it.scene_index);
            e += 1;
        }
        out.groups.push(DrawGroup {
            class: key.0,
            shading: key.1,
            slot: key.2,
            mesh: key.3,
            first_instance: s as u32,
            count: (e - s) as u32,
            center: (lo + hi) * 0.5,
            radius: (hi - lo).length() * 0.5,
        });
        s = e;
    }
    out
}

/// From `proj * view` with wgpu depth 0..1.
#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    planes: [Vec4; 6],
}

impl Frustum {
    pub fn from_view_proj(m: Mat4) -> Self {
        let r0 = m.row(0);
        let r1 = m.row(1);
        let r2 = m.row(2);
        let r3 = m.row(3);
        let norm = |p: Vec4| p / p.truncate().length().max(1e-12);
        Frustum {
            planes: [
                norm(r3 + r0),
                norm(r3 - r0),
                norm(r3 + r1),
                norm(r3 - r1),
                norm(r2),
                norm(r3 - r2),
            ],
        }
    }

    pub fn sphere_visible(&self, c: Vec3, r: f32) -> bool {
        self.planes.iter().all(|p| p.truncate().dot(c) + p.w >= -r)
    }
}

/// Opaque order: by shading model (one pipeline per run), then front to back by the distance
/// to the group's bounding sphere so early depth rejects hidden fragments.
pub fn front_to_back(groups: &[DrawGroup], visible: &mut [u32], cam: Vec3) {
    visible.sort_by_cached_key(|&g| {
        let g = &groups[g as usize];
        let d = (g.center.distance(cam) - g.radius).max(0.0);
        (g.shading, d.to_bits())
    });
}

/// Back to front by group centre distance (per group, not per triangle); stable on ties.
pub fn back_to_front(groups: &[DrawGroup], visible: &mut [u32], cam: Vec3) {
    visible.sort_by(|&a, &b| {
        let da = groups[a as usize].center.distance_squared(cam);
        let db = groups[b as usize].center.distance_squared(cam);
        db.total_cmp(&da).then(a.cmp(&b))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::{Instance, Material, Mesh, Vertex};

    fn inst(mesh: u32, material: u32, x: f32, layer: RenderLayer) -> Instance {
        Instance {
            mesh,
            material,
            transform: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)).to_cols_array_2d(),
            layer,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        }
    }

    fn scene(instances: Vec<Instance>) -> RenderScene {
        let tri = Mesh {
            vertices: vec![Vertex::default(); 3],
            indices: vec![0, 1, 2],
        };
        RenderScene {
            map_name: String::new(),
            meshes: vec![tri.clone(), tri],
            materials: vec![Material::default(); 3],
            instances,
        }
    }

    fn ranges() -> Vec<MeshRange> {
        vec![
            MeshRange {
                first_index: 0,
                index_count: 3,
                base_vertex: 0,
                center: Vec3::ZERO,
                radius: 1.0,
                lo: Vec3::splat(-1.0),
                hi: Vec3::splat(1.0),
            };
            2
        ]
    }

    const CLASSES: [MaterialClass; 3] = [
        MaterialClass::Opaque,
        MaterialClass::Opaque,
        MaterialClass::AlphaBlend,
    ];

    #[test]
    fn groups_split_by_class_slot_mesh_cell() {
        let mut hidden = inst(0, 0, 0.0, RenderLayer::World);
        hidden.visible = false;
        let mut lod1 = inst(0, 0, 0.0, RenderLayer::World);
        lod1.lod_level = 1;
        let sc = scene(vec![
            inst(0, 0, 1.0, RenderLayer::World),
            inst(0, 0, 2.0, RenderLayer::World),
            inst(0, 1, 3.0, RenderLayer::World), // other material, same class
            inst(1, 0, 4.0, RenderLayer::World),
            inst(0, 0, 500.0, RenderLayer::World), // other cell
            inst(0, 2, 5.0, RenderLayer::World),   // transparent
            inst(0, 0, 5.0, RenderLayer::Background),
            hidden,
            lod1,
            inst(7, 0, 0.0, RenderLayer::World), // invalid mesh
        ]);
        let slots = [1, 2, 3];
        let mats = MaterialInfo {
            class: &CLASSES,
            slot: &slots,
            shading: &[],
            visible: &[],
        };
        let per_tex = build_groups(&sc, &ranges(), &mats, false, None, &|_| CELL);
        assert_eq!(per_tex.instances.len(), 7);
        // without bindless: (opaque, slot1, m0, z0), (opaque, slot2, m0), (opaque, slot1, m1),
        // (opaque, slot1, m0, far), (blend), (sky)
        assert_eq!(per_tex.groups.len(), 6);
        let merged = build_groups(&sc, &ranges(), &mats, true, None, &|_| CELL);
        assert_eq!(
            merged.groups.len(),
            5,
            "Bindless: material 0 and 1 share the draw"
        );
        // class order: opaque, sky, transparent
        let classes: Vec<_> = merged.groups.iter().map(|g| g.class).collect();
        let mut sorted = classes.clone();
        sorted.sort();
        assert_eq!(classes, sorted);
        assert_eq!(
            merged
                .groups
                .iter()
                .filter(|g| g.class == MaterialClass::Sky)
                .count(),
            1
        );
        // every instance exactly once, contiguous
        let covered: u32 = merged.groups.iter().map(|g| g.count).sum();
        assert_eq!(covered as usize, merged.instances.len());
        for w in merged.groups.windows(2) {
            assert_eq!(w[0].first_instance + w[0].count, w[1].first_instance);
        }
        let blend = merged
            .groups
            .iter()
            .find(|g| g.class == MaterialClass::AlphaBlend)
            .unwrap();
        let bi = merged.instances[blend.first_instance as usize];
        assert_eq!(bi.misc[0], 2);
        assert_eq!(bi.misc[1], MaterialClass::AlphaBlend.index());
    }

    #[test]
    fn invisible_materials_are_not_grouped() {
        let sc = scene(vec![
            inst(0, 0, 1.0, RenderLayer::World),
            inst(0, 1, 2.0, RenderLayer::World),
            inst(1, 1, 3.0, RenderLayer::Background),
        ]);
        let slots = [0, 0, 0];
        let b = build_groups(
            &sc,
            &ranges(),
            &MaterialInfo {
                class: &CLASSES,
                slot: &slots,
                shading: &[],
                visible: &[true, false],
                },
            true,
            None,
            &|_| CELL,
        );
        assert_eq!(b.instances.len(), 1);
        assert_eq!(b.instances[0].misc[0], 0);
    }

    #[test]
    fn lightmap_rects_follow_scene_index() {
        let sc = scene(vec![
            inst(0, 0, 1.0, RenderLayer::World),
            inst(1, 0, 2.0, RenderLayer::World),
        ]);
        let rects = [[0.5, 0.5, 0.0, 0.0], [0.25, 0.25, 0.5, 0.5]];
        let slots = [0, 0, 0];
        let b = build_groups(
            &sc,
            &ranges(),
            &MaterialInfo {
                class: &CLASSES,
                slot: &slots,
                shading: &[],
                visible: &[],
                },
            true,
            Some(&rects),
            &|_| CELL,
        );
        for (gi, si) in b.scene_index.iter().enumerate() {
            assert_eq!(b.instances[gi].lm, rects[*si as usize]);
        }
    }

    #[test]
    fn instance_rows_transform_like_matrix() {
        let m = Mat4::from_scale_rotation_translation(
            Vec3::splat(2.0),
            glam::Quat::from_rotation_y(0.7),
            Vec3::new(10.0, 20.0, 30.0),
        );
        let gi = GpuInstance::new(m, [0.0; 4], 0, MaterialClass::Opaque, 0);
        let p = Vec3::new(1.0, 2.0, 3.0);
        let q = p.extend(1.0);
        let r = Vec3::new(
            Vec4::from_array(gi.rows[0]).dot(q),
            Vec4::from_array(gi.rows[1]).dot(q),
            Vec4::from_array(gi.rows[2]).dot(q),
        );
        assert!((r - m.transform_point3(p)).length() < 1e-4);
    }

    #[test]
    fn transparent_sorted_back_to_front() {
        let g = |x: f32| DrawGroup {
            class: MaterialClass::AlphaBlend,
            shading: 0,
            slot: 0,
            mesh: 0,
            first_instance: 0,
            count: 1,
            center: Vec3::new(x, 0.0, 0.0),
            radius: 1.0,
        };
        let groups = [g(10.0), g(50.0), g(-30.0), g(20.0)];
        let mut vis = vec![0, 1, 2, 3];
        back_to_front(&groups, &mut vis, Vec3::ZERO);
        assert_eq!(vis, vec![1, 2, 3, 0]);
        back_to_front(&groups, &mut vis, Vec3::new(50.0, 0.0, 0.0));
        assert_eq!(vis, vec![2, 0, 3, 1]);
    }

    #[test]
    fn opaque_sorted_by_shading_then_front_to_back() {
        let g = |x: f32, shading: u32| DrawGroup {
            class: MaterialClass::Opaque,
            shading,
            slot: 0,
            mesh: 0,
            first_instance: 0,
            count: 1,
            center: Vec3::new(x, 0.0, 0.0),
            radius: 1.0,
        };
        let groups = [g(10.0, 1), g(50.0, 0), g(-30.0, 1), g(20.0, 0), g(0.5, 1)];
        let mut vis = vec![0, 1, 2, 3, 4];
        front_to_back(&groups, &mut vis, Vec3::ZERO);
        assert_eq!(vis, vec![3, 1, 4, 0, 2]);
    }

    #[test]
    fn frustum_culls_behind_camera() {
        let view =
            glam::camera::rh::view::look_at_mat4(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), Vec3::Y);
        let proj = glam::camera::rh::proj::directx::perspective(1.2, 1.5, 0.1, 1000.0);
        let f = Frustum::from_view_proj(proj * view);
        assert!(f.sphere_visible(Vec3::new(0.0, 0.0, -50.0), 1.0));
        assert!(!f.sphere_visible(Vec3::new(0.0, 0.0, 50.0), 1.0));
        assert!(!f.sphere_visible(Vec3::new(0.0, 0.0, -2000.0), 1.0));
        assert!(
            f.sphere_visible(Vec3::new(0.0, 0.0, 5.0), 10.0),
            "intersects the near plane"
        );
    }

    #[test]
    fn vertex_conversion_packs_normal_and_color() {
        let v = Vertex {
            position: [1.0, 2.0, 3.0],
            normal: [0.0, 2.0, 0.0],
            color: [1.0, 0.5, 0.0, 1.0],
            uv0: [0.25, 4.0],
        };
        let g = convert_vertex(&v, [0.1, 0.2], [0.5, 0.25]);
        assert_eq!(g.normal, [0, 127, 0, 0]);
        assert_eq!(g.color, [255, 128, 0, 255]);
        assert_eq!(g.uv1, [0.1, 0.2]);
        assert_eq!(g.uv0, [0.25, -3.0]);
        assert_eq!(g.uv2, [0.5, 0.75]);
        assert_eq!(std::mem::size_of::<GpuVertex>(), 44);
        assert_eq!(std::mem::size_of::<GpuInstance>(), 80);
        assert_eq!(pack_rgba8([1.0, 0.0, 0.0, 1.0]), 0xff00_00ff);
    }
}
