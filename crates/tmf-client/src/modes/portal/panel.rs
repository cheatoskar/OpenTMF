//! The look of the surfaces that take portals on a track that names them (`tmf_modes::portals::Surfaces`): panels with an
//! oval the size of a portal, whatever the blocks are made of. The shape stays that of the blocks.

use glam::{Mat4, Vec2, Vec3};
use tmf_modes::portals::{Area, Look, Surfaces};
use tmf_render::{DynamicMaterial, MaterialClass, MaterialDesc, TexFormat, TextureImage};
use tmf_scene::{Instance, Material, Mesh, RenderLayer, RenderScene, Vertex};

use super::HALF;

/// Materials and textures, all of them ours: `<PATH><look>`, and with `ON` behind it what lies on the surface of a block.
const PATH: &str = "opentmf-portal/";
const ON: &str = "/on";
/// Side of a panel, a quarter of a block (m).
const PANEL: f32 = 8.0;
const PIXELS: u32 = 512;
/// How far what lies on a surface is off it (m).
const OFF: f32 = 0.02;
/// The same in the editor, whose camera is farther away and whose moving meshes have no offset of their own in depth.
const OFF_EDITED: f32 = 0.06;
/// Flags of the renderer: moved towards the eye, alpha used, blended.
const LYING: u32 = 0x4;
const BLENDED: u32 = 0x80 | 0x100;

pub fn is(material: &Material) -> bool {
    material.source_path.starts_with(PATH) && !lies_on(material)
}

/// It covers a part of a block, which is still there below it.
pub fn lies_on(material: &Material) -> bool {
    material.source_path.starts_with(PATH) && material.source_path.ends_with(ON)
}

fn look_of(path: &str) -> Option<Look> {
    let word = path.strip_prefix(PATH)?.trim_end_matches(ON);
    Look::ALL.into_iter().find(|l| l.word() == word)
}

/// Ending of the names of what is stuck on a surface.
pub const GLUED: &str = "notcollidable";

/// The blades that stand on the lawn of the Stadium. A car drives through them (`cars_drive_through_the_blades_of_the_lawn`).
pub fn is_blades(material: &Material) -> bool {
    name_of(&material.source_path) == "stadiumgrassfence"
}

/// Name of a material without folder and ending, in lower case.
pub fn name_of(source_path: &str) -> String {
    let file = source_path.rsplit(['\\', '/']).next().unwrap_or_default();
    file.split('.').next().unwrap_or_default().to_ascii_lowercase()
}

/// Right and up on a surface; the ground has the world's axes.
pub(super) fn axes(n: Vec3) -> (Vec3, Vec3) {
    let up = if n.y.abs() > 0.99 { Vec3::Z } else { (Vec3::Y - n * n.y).normalize() };
    (up.cross(n), up)
}

/// Gives all surfaces that take portals their look.
pub fn lay(scene: &mut RenderScene, surfaces: &Surfaces) {
    // The areas first: they lie on the blocks as these are.
    let areas = Look::ALL.map(|look| (look, on_areas(scene, surfaces, look)));
    if surfaces.look == Look::Quiet {
        let all = of_materials(scene, &surfaces.materials, false);
        add(scene, all, Look::Quiet, true);
    } else {
        let all = of_materials(scene, &surfaces.materials, true);
        add(scene, all, surfaces.look, false);
    }
    areas.into_iter().for_each(|(look, mesh)| add(scene, mesh, look, true));
}

/// The surfaces made of `surfaces` as one mesh; `instead`: they are gone from the scene then.
fn of_materials(scene: &mut RenderScene, surfaces: &[String], instead: bool) -> Mesh {
    let mut all = Mesh::default();
    if surfaces.is_empty() {
        return all;
    }
    let names: Vec<String> = scene.materials.iter().map(|m| name_of(&m.source_path)).collect();
    let taken: Vec<bool> = names.iter().map(|n| surfaces.contains(n)).collect();
    let covered: Vec<bool> = names.iter().map(|n| n.strip_suffix(GLUED).is_some_and(|n| surfaces.iter().any(|s| s == n))).collect();
    if instead {
        scene.instances.iter_mut().filter(|i| covered.get(i.material as usize) == Some(&true)).for_each(|i| i.visible = false);
    }
    for i in scene.instances.iter_mut().filter(|i| i.visible && i.layer == RenderLayer::World && taken.get(i.material as usize) == Some(&true)) {
        i.visible = !instead;
        let Some(mesh) = scene.meshes.get(i.mesh as usize).filter(|_| i.lod_level == 0) else { continue };
        let m = Mat4::from_cols_array_2d(&i.transform);
        let mut faces: Vec<([Vec3; 3], Vec3)> = Vec::with_capacity(mesh.indices.len() / 3);
        for t in mesh.indices.chunks_exact(3) {
            let corners = [0, 1, 2].map(|k| mesh.vertices.get(t[k] as usize).map(|v| m.transform_point3(v.position.into())));
            let [Some(a), Some(b), Some(c)] = corners else { continue };
            let Some(n) = (b - a).cross(c - a).try_normalize() else { continue };
            faces.push(([a, b, c], n));
        }
        let off = if instead { 0.0 } else { OFF };
        for ((corners, n), flat) in faces.iter().zip(super::unroll::unroll(&faces)) {
            let (right, up) = axes(*n);
            fan(&mut all, corners, *n, off, |p| match corners.iter().position(|c| *c == p).zip(flat) {
                Some((k, flat)) => [flat[k].x / PANEL, -flat[k].y / PANEL],
                None => [p.dot(right) / PANEL, -p.dot(up) / PANEL],
            });
        }
    }
    all
}

/// A convex piece of a surface, `off` in front of it.
fn fan(all: &mut Mesh, corners: &[Vec3], n: Vec3, off: f32, uv: impl Fn(Vec3) -> [f32; 2]) {
    let first = all.vertices.len() as u32;
    all.vertices.extend(corners.iter().map(|p| Vertex { position: (*p + n * off).to_array(), normal: n.to_array(), color: [1.0; 4], uv0: uv(*p) }));
    all.indices.extend((1..corners.len() as u32 - 1).flat_map(|k| [first, first + k, first + k + 1]));
}

/// What lies in the areas with this look, cut at their edges.
fn on_areas(scene: &RenderScene, surfaces: &Surfaces, look: Look) -> Mesh {
    let mut all = Mesh::default();
    let boxes: Vec<_> = surfaces.areas.iter().map(Cut::new).collect();
    if !surfaces.areas.iter().any(|a| a.look == look) {
        return all;
    }
    for i in scene.instances.iter().filter(|i| i.visible && i.layer == RenderLayer::World && i.lod_level == 0) {
        let material = scene.materials.get(i.material as usize);
        let (Some(mesh), false) = (scene.meshes.get(i.mesh as usize), material.is_some_and(|m| m.water || name_of(&m.source_path).ends_with(GLUED))) else { continue };
        let m = Mat4::from_cols_array_2d(&i.transform);
        let points: Vec<Vec3> = mesh.vertices.iter().map(|v| m.transform_point3(v.position.into())).collect();
        let (lo, hi) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        for (k, b) in boxes.iter().enumerate().filter(|(k, b)| surfaces.areas[*k].look == look && b.lo.cmple(hi).all() && b.hi.cmpge(lo).all()) {
            for t in mesh.indices.chunks_exact(3) {
                let [Some(&p), Some(&q), Some(&r)] = [t[0], t[1], t[2]].map(|c| points.get(c as usize)) else { continue };
                b.lay(&mut all, [p, q, r], OFF, &surfaces.areas[k + 1..]);
            }
        }
    }
    all
}

/// The same for the track in the editor: what each kind of area covers, with its material.
pub fn in_editor(world: &tmf_place::World, areas: &[Area]) -> Vec<(DynamicMaterial, Mesh)> {
    let mut all = Look::ALL.map(|_| Mesh::default());
    for (k, a) in areas.iter().enumerate() {
        let b = Cut::new(a);
        let mesh = Look::ALL.iter().position(|l| *l == a.look).map(|i| &mut all[i]);
        let Some(mesh) = mesh else { continue };
        world.within(b.lo, b.hi, |t| b.lay(mesh, t, OFF_EDITED, &areas[k + 1..]));
    }
    let material = |look: Look| DynamicMaterial {
        class: if look == Look::Quiet { MaterialClass::AlphaBlend } else { MaterialClass::Opaque },
        color: [1.0; 4],
        texture: Some(format!("{PATH}{}{ON}", look.word())),
    };
    Look::ALL.into_iter().map(material).zip(all).collect()
}

/// An area as the space between six planes.
struct Cut {
    middle: Vec3,
    /// Across, up and along the heading, half as long as the box.
    half: [Vec3; 3],
    lo: Vec3,
    hi: Vec3,
}

impl Cut {
    fn new(a: &Area) -> Cut {
        let along = Vec3::from_array(a.spot.forward());
        let [width, depth, height] = a.size;
        let half = [Vec3::Y.cross(along) * (width / 2.0), Vec3::Y * (height / 2.0), along * (depth / 2.0)];
        let (middle, reach) = (Vec3::from_array(a.spot.ground) + half[1], half[0].abs() + half[1] + half[2].abs() + 0.1);
        Cut { middle, half, lo: middle - reach, hi: middle + reach }
    }

    /// Adds the part of a triangle inside, unless it lies in one of the `later` areas: where areas lie over each other,
    /// one of them shows, that whose portals count.
    fn lay(&self, all: &mut Mesh, [p, q, r]: [Vec3; 3], off: f32, later: &[Area]) {
        let Some(n) = (q - p).cross(r - p).try_normalize() else { return };
        let piece = self.inside(vec![p, q, r]);
        let middle = piece.iter().sum::<Vec3>() / piece.len().max(1) as f32;
        if piece.len() > 2 && !later.iter().any(|a| a.holds(middle.to_array())) {
            fan(all, &piece, n, off, self.panels(n));
        }
    }

    /// The part of a convex piece inside, with a little room for faces on the border.
    fn inside(&self, mut piece: Vec<Vec3>) -> Vec<Vec3> {
        for (h, side) in self.half.iter().flat_map(|h| [(h, 1.0), (h, -1.0)]) {
            let (out, most) = (h.normalize() * side, h.length() + 0.05);
            let over = |p: Vec3| (p - self.middle).dot(out) - most;
            let mut kept = Vec::with_capacity(piece.len() + 1);
            for (k, &p) in piece.iter().enumerate() {
                let q = piece[(k + 1) % piece.len()];
                let (a, b) = (over(p), over(q));
                if a <= 0.0 {
                    kept.push(p);
                }
                if (a <= 0.0) != (b <= 0.0) {
                    kept.push(p + (q - p) * (a / (a - b)));
                }
            }
            piece = kept;
        }
        piece
    }

    /// Texture coordinates on a face: whole panels from edge to edge of the box, as near to their size as that goes.
    fn panels(&self, n: Vec3) -> impl Fn(Vec3) -> [f32; 2] {
        let up = if n.y.abs() > 0.99 { self.half[2].normalize() } else { (Vec3::Y - n * n.y).normalize() };
        let right = up.cross(n);
        let of = |axis: Vec3| {
            let reach: f32 = self.half.iter().map(|h| h.dot(axis).abs()).sum();
            let count = (2.0 * reach / PANEL).round().max(1.0);
            (axis * (count / (2.0 * reach).max(0.01)), count / 2.0)
        };
        let ((u, cu), (v, cv), middle) = (of(right), of(up), self.middle);
        move |p| [(p - middle).dot(u) + cu, cv - (p - middle).dot(v)]
    }
}

/// `on`: the block is still there below it.
fn add(scene: &mut RenderScene, all: Mesh, look: Look, on: bool) {
    if all.indices.is_empty() {
        return;
    }
    let path = format!("{PATH}{}{}", look.word(), if on { ON } else { "" });
    scene.instances.push(Instance {
        mesh: scene.meshes.len() as u32,
        material: scene.materials.len() as u32,
        transform: Mat4::IDENTITY.to_cols_array_2d(),
        layer: RenderLayer::World,
        visible: true,
        lod_level: 0,
        lod_far_distance: 0.0,
    });
    scene.meshes.push(all);
    scene.materials.push(Material { source_path: path.clone(), bitmap_paths: vec![path], ..Default::default() });
}

pub fn describe(source_path: &str) -> Option<MaterialDesc> {
    let look = look_of(source_path)?;
    let shader_flags = if source_path.ends_with(ON) { LYING } else { 0 } | if look == Look::Quiet { BLENDED } else { 0 };
    Some(MaterialDesc { shader: "portal-panel".into(), shader_flags, blend: 0x01, ..Default::default() })
}

pub fn texture(path: &str) -> Option<TextureImage> {
    let look = look_of(path)?;
    let mut pixels = Vec::with_capacity((PIXELS * PIXELS * 4) as usize);
    for (y, x) in (0..PIXELS).flat_map(|y| (0..PIXELS).map(move |x| (y, x))) {
        let c = color(look, (Vec2::new(x as f32, y as f32) + 0.5) / PIXELS as f32 * PANEL);
        pixels.extend(c.map(|v| (v * 255.0).round() as u8));
    }
    Some(TextureImage { format: TexFormat::Rgba8, width: PIXELS, height: PIXELS, mips: vec![pixels], cube: false })
}

/// Colour (sRGB, opacity) of a panel at a place on it (m): a plate in a frame of steel, bolted at its corners.
fn color(look: Look, at: Vec2) -> [f32; 4] {
    let [plate, steel, dark, shine, oval] = match look {
        Look::Panel => [[0.70, 0.90, 0.88], [0.40, 0.47, 0.49], [0.13, 0.17, 0.19], [0.88, 0.97, 0.96], [0.02, 0.33, 0.40]],
        Look::Dark => [[0.17, 0.20, 0.23], [0.30, 0.34, 0.37], [0.07, 0.08, 0.10], [0.36, 0.41, 0.45], [0.55, 0.92, 0.96]],
        Look::Quiet => return quiet(at - PANEL / 2.0),
    }
    .map(Vec3::from_array);
    let edge = |d: f32, half: f32| (1.0 - (d - half) / 0.02).clamp(0.0, 1.0);
    let p = at - PANEL / 2.0;
    // From the border inwards: joint, steel, a seam and the lit chamfer of the plate.
    let deep = PANEL / 2.0 - p.abs().max_element();
    let mut base = plate.lerp(shine, edge((deep - 0.42).abs(), 0.03));
    base = base.lerp(steel, edge(deep, 0.34)).lerp(dark, edge((deep - 0.36).abs(), 0.02)).lerp(dark, edge(deep, 0.05));
    let bolt = (p.abs() - (PANEL / 2.0 - 0.70)).length();
    base = base.lerp(dark, edge(bolt, 0.10)).lerp(steel, edge(bolt, 0.06));
    let inside = (p / HALF).length();
    if inside < 1.0 + 0.3 / HALF.x {
        let ring = edge((inside - 1.0).abs() * HALF.x, 0.13);
        return if inside < 1.0 { plate } else { base }.lerp(oval, ring).extend(1.0).to_array();
    }
    base.extend(1.0).to_array()
}

/// Only the oval: a pale line and a breath of the same inside it.
fn quiet(p: Vec2) -> [f32; 4] {
    let inside = (p / HALF).length();
    let line = (1.0 - ((inside - 1.0).abs() * HALF.x - 0.05) / 0.03).clamp(0.0, 1.0);
    [0.90, 0.97, 0.97, (line * 0.75).max(if inside < 1.0 { 0.10 } else { 0.0 })]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(material: &str) -> RenderScene {
        let at = |x: f32, y: f32| Vertex { position: [x, y, 0.0], normal: [0.0, 0.0, 1.0], ..Default::default() };
        RenderScene {
            meshes: vec![Mesh { vertices: vec![at(0.0, 0.0), at(32.0, 0.0), at(32.0, 8.0)], indices: vec![0, 1, 2] }],
            materials: vec![Material { source_path: format!("Stadium\\Media\\Material\\{material}.Material.Gbx"), ..Default::default() }],
            instances: [0, 1].map(|lod_level| Instance { mesh: 0, material: 0, transform: Mat4::from_translation(Vec3::Y * 24.0).to_cols_array_2d(), layer: RenderLayer::World, visible: true, lod_level, lod_far_distance: 0.0 }).to_vec(),
            ..Default::default()
        }
    }

    fn on(materials: &[&str]) -> Surfaces {
        tmf_modes::portals::surfaces(&[format!("portal on {}", materials.join(" "))])
    }

    #[test]
    fn an_area_covers_only_what_lies_in_it() {
        // The wall reaches from 0 to 32 across and from 24 to 32 up; the box takes 8 m of it.
        let mut s = wall("StadiumCircuit");
        lay(&mut s, &tmf_modes::portals::surfaces(&["portal area 28 24 0 0 8 1 8 dark"]));
        assert_eq!(s.instances.iter().map(|i| i.visible).collect::<Vec<_>>(), [true, true, true], "the block stays");
        assert!(lies_on(&s.materials[1]) && !is(&s.materials[1]) && describe(&s.materials[1].source_path).is_some());
        let v = &s.meshes[1].vertices;
        assert!(v.iter().all(|v| (23.9..=32.1).contains(&v.position[0]) && (v.position[2] - OFF).abs() < 1e-4));
        assert!(v.iter().flat_map(|v| v.uv0).all(|u| (-0.02..=1.02).contains(&u)), "one panel, from edge to edge");
        let mut far = wall("StadiumCircuit");
        lay(&mut far, &tmf_modes::portals::surfaces(&["portal area 28 60 0 0 8 1 8"]));
        assert_eq!(far.instances.len(), 2);
        // The quiet look of a material keeps the block as well.
        let mut quiet = wall("StadiumCircuit");
        lay(&mut quiet, &tmf_modes::portals::surfaces(&["portal on StadiumCircuit", "portal look quiet"]));
        assert!(quiet.instances.len() == 3 && quiet.instances.iter().all(|i| i.visible) && lies_on(&quiet.materials[1]));
    }

    #[test]
    fn panels_take_the_place_of_the_surface() {
        let mut s = wall("StadiumCircuit");
        lay(&mut s, &on(&["StadiumCircuit"]));
        assert_eq!(s.instances.iter().map(|i| i.visible).collect::<Vec<_>>(), [false, false, true]);
        assert!(is(&s.materials[1]) && s.meshes[1].indices.len() == 3);
        let mut sign = wall("StadiumCircuitNotCollidable");
        lay(&mut sign, &on(&["StadiumCircuit"]));
        assert!(sign.instances.len() == 2 && sign.instances.iter().all(|i| !i.visible), "nothing stuck on it shows");
        let v = s.meshes[1].vertices[2];
        assert_eq!((v.position, v.normal, v.uv0), ([32.0, 32.0, 0.0], [0.0, 0.0, 1.0], [4.0, -4.0]));
    }

    #[test]
    fn other_tracks_and_surfaces_stay_as_they_are() {
        for (material, surfaces) in [("StadiumCircuitNotCollidable", on(&["StadiumGrass"])), ("StadiumGrass", on(&["StadiumCircuit"])), ("StadiumCircuit", on(&[]))] {
            let mut s = wall(material);
            lay(&mut s, &surfaces);
            assert!(s.instances.len() == 2 && s.instances.iter().all(|i| i.visible));
        }
    }

    #[test]
    fn a_portal_covers_the_oval() {
        let middle = Vec2::splat(PANEL / 2.0);
        for look in Look::ALL {
            let [inside, side, top] = [Vec2::X * 0.8, Vec2::X, Vec2::Y].map(|to| color(look, middle + to * HALF));
            assert!(inside == color(look, middle) && side != inside && top != inside, "{look:?}");
        }
        assert!(texture("opentmf-portal/panel").is_some() && texture("Stadium/x.dds").is_none());
        assert!(texture("opentmf-portal/quiet/on").unwrap().mips[0].chunks(4).any(|p| p[3] == 0), "the block shows through");
    }
}
