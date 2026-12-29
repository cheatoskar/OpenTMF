//! Gates in the openings of blocks (`tmf_modes::doorway`) on the screen: what moves is cut to the outline of the opening,
//! and a frame on the walls of the tunnel around it carries the lamps. Free-standing ones are in `machines.rs`.

use glam::{Mat4, Vec2, Vec3};
use tmf_modes::doorway::{Form, Frame, Opens, reach};
use tmf_modes::items::Walls;
use tmf_modes::machines::Door;
use tmf_modes::objects::{GateKind, Object, Objects};
use tmf_render::{DynamicMeshId, DynamicObject};
use tmf_scene::Mesh;

use super::track::Faces;
use super::gate_look::{self, BAR};
use super::machines::{BLACK, Coat, DARK, GREEN, LIGHT, Make, ORANGE, RED, SLAT, STEEL, Shape, step};

/// Half as deep as the frame is, as what stops a car.
const DEEP: f32 = 0.5;
/// How far the frame goes over the edge of a thin wall.
const OVER: f32 = 0.35;

/// One gate from open to shut; equal ones share it.
#[derive(Clone)]
pub(super) struct Fitted {
    /// From nearly open to shut; open there is nothing.
    stages: Vec<DynamicMeshId>,
    frame: DynamicMeshId,
    lamps: DynamicMeshId,
    glow: DynamicMeshId,
}

/// The gates that need the same meshes.
pub(super) fn alike(a: &Door, b: &Door) -> bool {
    (a.kind, a.width, a.height, a.fit.map(|f| f.form)) == (b.kind, b.width, b.height, b.fit.map(|f| f.form))
}

fn matrix(f: &Frame) -> Mat4 {
    let [x, y, z] = f.axes.map(|a| Vec3::from_array(a).extend(0.0));
    Mat4::from_cols(x, y, z, Vec3::from_array(f.at).extend(1.0))
}

fn outline(form: Form, d: &Door) -> Vec<Vec2> {
    form.outline(d.width, d.height).into_iter().map(|p| Vec2::new(p[0] as f32, p[1] as f32)).collect()
}

/// What is there while the gate is `shut` (more than 0, up to 1): the parts of a free-standing gate, cut to the opening.
/// Not `fine`: flat faces in the same outline.
pub(super) fn leaf(d: &Door, form: Form, shut: f32, fine: bool) -> Mesh {
    let by = gate_look::growth(d.width, d.height);
    if by > 1.0 && fine && d.kind != GateKind::Iris {
        return gate_look::grown(leaf(&Door { width: d.width / by, height: d.height / by, ..*d }, form, shut, fine), by);
    }
    let (w, h, line) = (0.5 * d.width, d.height, outline(form, d));
    let mut out = Mesh::default();
    match d.kind {
        GateKind::Bars => {}
        GateKind::Slide => {
            // It moves as one piece.
            let (inner, one) = (w * (1.0 - shut), if fine { gate_look::leaf(w, h, true) } else { gate_look::plain(w, h, Vec2::X) });
            for side in [-1.0f32, 1.0] {
                one.cut_to(&mut out, Vec2::new(side * inner, 0.0), side < 0.0, &line);
            }
        }
        GateKind::Roll => {
            let bottom = h * (1.0 - shut);
            if !fine {
                gate_look::plain(d.width, h, Vec2::Y).cut_to(&mut out, Vec2::new(-w, bottom), false, &line);
                return out;
            }
            gate_look::bar(w).cut_to(&mut out, Vec2::Y * bottom, false, &line);
            let (slat, mut y) = (gate_look::slat(w), bottom + BAR);
            while y < h {
                slat.cut_to(&mut out, Vec2::Y * y, false, &line);
                y += SLAT;
            }
        }
        GateKind::Iris => {
            let r = reach(&form.outline(d.width, d.height), f64::from(h)) as f32;
            let around: Vec<Vec2> = line.iter().map(|p| *p - Vec2::Y * (0.5 * h)).collect();
            return gate_look::blades(0.5 * h, r, 1.0 - shut, &around, fine);
        }
    }
    out
}

/// The frame and its lamps.
fn frame(line: &[Vec2]) -> (Mesh, Mesh) {
    let (mut s, mut lamps) = (Shape::default(), Shape::default());
    let n = line.len();
    let inward = |i: usize| (line[(i + 1) % n] - line[i % n]).normalize_or_zero().perp();
    // Cars drive over what faces up.
    let flat = |v: Vec2| v.y > 0.7;
    // A corner moved out by so much.
    let out = |i: usize, by: f32| {
        let (a, b) = (inward((i + n - 1) % n), inward(i));
        let middle = (a + b).normalize_or_zero();
        line[i % n] - middle * (by / middle.dot(b).max(0.5))
    };
    let mut since = 0.0;
    for i in 0..n {
        let (a, b, into) = (line[i], line[(i + 1) % n], inward(i));
        let long = a.distance(b);
        let high = if flat(into) { 0.012 } else { 0.06 };
        let normal = into.extend(0.0);
        let parts = (long / 0.5).round().max(1.0) as usize;
        for z in [-1.0f32, 1.0] {
            let [oa, ob] = [out(i, OVER), out((i + 1) % n, OVER)];
            s.face(&[a, b, ob, oa].map(|p| p.extend(z * DEEP)), Vec3::Z * z, STEEL);
            // The step into the tunnel, and on it stripes at the edge.
            s.face(&[a, b, b + into * high, a + into * high].map(|p| p.extend(z * DEEP)), Vec3::Z * z, LIGHT);
            for k in 0..parts {
                let [p, q] = [k, k + 1].map(|k| a.lerp(b, k as f32 / parts as f32) + into * high);
                s.face(&[p.extend(z * DEEP), q.extend(z * DEEP), q.extend(z * 0.34), p.extend(z * 0.34)], normal, if (i + k) % 2 == 0 { ORANGE } else { BLACK });
            }
            // Lamps along the sides and the top, about every 1.6 m, large enough to tell red from green 45 m before the gate.
            if into.y < 0.35 {
                let count = ((since + long) / 1.6) as usize;
                for k in 0..count {
                    let at = a.lerp(b, (((k + 1) as f32 * 1.6 - since) / long).clamp(0.0, 1.0));
                    if at.y < 0.85 {
                        continue;
                    }
                    let half = into.perp() * 0.5;
                    let (p, q) = (at + half, at - half);
                    let (r, t) = (q + into * 0.28, p + into * 0.28);
                    let [front, back] = [z * (DEEP + 0.02), z * (DEEP - 0.12)];
                    lamps.face(&[p, q, r, t].map(|v| v.extend(front)), Vec3::Z * z, [1.0; 3]);
                    lamps.face(&[t.extend(front), r.extend(front), r.extend(back), t.extend(back)], normal, [1.0; 3]);
                }
                if z > 0.0 {
                    since = (since + long) - count as f32 * 1.6;
                }
            }
        }
        let [p, q] = [a, b].map(|p| p + into * high);
        s.face(&[p.extend(-0.34), q.extend(-0.34), q.extend(0.34), p.extend(0.34)], normal, DARK);
        let [oa, ob] = [out(i, OVER), out((i + 1) % n, OVER)];
        s.face(&[oa.extend(-DEEP), ob.extend(-DEEP), ob.extend(DEEP), oa.extend(DEEP)], -normal, STEEL);
    }
    (s.0, lamps.0)
}

impl Fitted {
    pub fn new(d: &Door, form: Form, make: Make, add: &mut impl FnMut(&Mesh, Coat) -> DynamicMeshId) -> Fitted {
        let (frame, lamps) = frame(&outline(form, d));
        Fitted {
            stages: (1..=make.steps).map(|i| add(&leaf(d, form, i as f32 / make.steps as f32, make.fine), Coat::Metal)).collect(),
            frame: add(&frame, Coat::Metal),
            lamps: add(&lamps, Coat::Plain),
            glow: add(&lamps, Coat::Glow),
        }
    }

    pub fn draw(&self, d: &Door, shut: f32, green: bool, out: &mut Vec<DynamicObject>) {
        let transform = matrix(&d.frame());
        let mut put = |mesh, transform, tint| out.push(DynamicObject { mesh, transform, tint });
        let tint = if green { GREEN } else { RED };
        put(self.frame, transform, [1.0; 4]);
        put(self.lamps, transform, tint);
        // At the depth of the lamps their shine would be hidden.
        put(self.glow, transform * Mat4::from_scale(Vec3::new(1.0, 1.0, 1.03)), tint.map(|v| 0.7 * v));
        if let Some(i) = step(shut, self.stages.len()).checked_sub(1) {
            put(self.stages[i], transform, [1.0; 4]);
        }
    }
}

/// The marks of the area whose cars and speed count for a gate that asks for more than a car: its corners, and arrows
/// towards the gate. None for other objects.
pub(super) fn marks(o: &Object, faces: Option<&Faces>) -> Vec<Mat4> {
    let Object::Gate { spot, fit, opens: Some(o), .. } = o else { return Vec::new() };
    if !marked(o) {
        return Vec::new();
    }
    let place = matrix(&Frame::of(spot, *fit));
    let mut out = Vec::new();
    let mut flat = |x: f32, z: f32, size: [f32; 2]| {
        // The foot of an opening may be under the road.
        let ends = [3.0, -4.0].map(|y| place.transform_point3(Vec3::new(x, y, z)).to_array());
        let y = faces.and_then(|f| f.face(ends[0], ends[1])).map_or(0.0, |(share, _)| 3.0 - 7.0 * share);
        out.push(place * Mat4::from_translation(Vec3::new(x, y, z)) * Mat4::from_scale(Vec3::new(size[0], 0.03, size[1])));
    };
    let Opens { area: [across, before, behind], .. } = *o;
    let w = 0.5 * across;
    let long = (0.15 * across.min(before + behind)).clamp(0.4, 2.0);
    for x in [-1.0f32, 1.0] {
        for (z, into) in [(-before, 1.0), (behind, -1.0)] {
            flat(x * (w - 0.5 * long), z, [long, 0.16]);
            flat(x * w, z + into * 0.5 * long, [0.16, long]);
        }
    }
    // Along the middle every 12 m.
    for k in 0..(before / 12.0) as u32 {
        flat(0.0, -12.0 * (k + 1) as f32, [0.16, 2.0]);
    }
    out
}

fn marked(o: &Opens) -> bool {
    o.rule.uses_area() && !o.for_cars()
}

/// Whether anything on the track has marks, for which the ground is needed.
pub(super) fn any_marks(objects: &Objects) -> bool {
    objects.iter().any(|o| matches!(o, Object::Gate { opens: Some(o), .. } if marked(o)))
}

/// In the orange of the bands on the blocks; whether the gate is open its lamps say.
pub(super) fn draw_marks(paint: DynamicMeshId, marks: &[Vec<Mat4>], out: &mut Vec<DynamicObject>) {
    let [r, g, b] = ORANGE;
    out.extend(marks.iter().flatten().map(|m| DynamicObject { mesh: paint, transform: *m, tint: [r, g, b, 1.0] }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_modes::objects::Course;

    fn door(kind: &str, form: &str, size: &str) -> Door {
        let c = Course::parse(&format!("opentmf-mode 2\ngate 0 0 0 0 {size} 1 {kind} in {form} 0 0")).unwrap();
        Door::of(c.objects.get(0).unwrap()).unwrap()
    }

    /// Of a mesh seen along the opening.
    fn covers(m: &Mesh, p: Vec2) -> bool {
        m.indices.chunks_exact(3).any(|t| {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from_array(m.vertices[t[i] as usize].position).truncate());
            let s = [(b - a).perp_dot(p - a), (c - b).perp_dot(p - b), (a - c).perp_dot(p - c)];
            (s.iter().all(|v| *v >= -1e-5) || s.iter().all(|v| *v <= 1e-5)) && (b - a).perp_dot(c - a).abs() > 1e-6
        })
    }

    /// What one sees of the gate is where it stops a car, and shut it leaves no gap.
    #[test]
    fn a_gate_in_an_opening_looks_as_it_stops() {
        for kind in ["slide", "roll", "iris"] {
            for (form, size) in [("square", "14 9"), ("arch", "14 9"), ("round", "12 12"), ("arch", "48 40"), ("square", "3 48")] {
                let d = door(kind, form, size);
                let form = d.fit.unwrap().form;
                let line = outline(form, &d);
                for (shut, fine) in [(1.0, true), (0.7, true), (0.35, true), (1.0, false), (0.7, false), (0.35, false)] {
                    let mesh = leaf(&d, form, shut, fine);
                    assert!(mesh.vertices.iter().all(|v| v.position[0].abs() <= 0.5 * d.width + 1e-3 && (-1e-3..=d.height + 1e-3).contains(&v.position[1])));
                    let mut parts = Vec::new();
                    d.parts(shut, &mut parts);
                    let stops = |p: Vec2| parts.iter().any(|b| {
                        let (o, up) = (p.extend(0.0) - Vec3::from_array(b.center), Vec3::from_array(b.up));
                        o.dot(up).abs() <= b.half[1] && o.dot(up.cross(Vec3::Z)).abs() <= b.half[0]
                    });
                    let (mut all, mut wrong) = (0, 0);
                    for (x, y) in (0..60).flat_map(|x| (0..60).map(move |y| (x, y))) {
                        let p = Vec2::new((x as f32 / 60.0 - 0.497) * d.width, (y as f32 + 0.4) / 60.0 * d.height);
                        let inside = (0..line.len()).all(|i| (line[(i + 1) % line.len()] - line[i]).normalize_or_zero().perp_dot(p - line[i]) > 0.03);
                        if inside {
                            all += 1;
                            wrong += u32::from(covers(&mesh, p) != stops(p));
                            assert!(shut < 1.0 || covers(&mesh, p), "{kind} {form:?}: a gap at {p}");
                        }
                    }
                    assert!(wrong * 40 < all, "{kind} {form:?} {shut}: {wrong} of {all} points differ");
                }
            }
        }
    }

    /// The frame leaves the way free but for the lamps, and lies flat where cars drive over it.
    #[test]
    fn the_frame_is_not_in_the_way() {
        for (form, size) in [("square", "14 9"), ("arch", "14 9"), ("round", "12 12")] {
            let d = door("slide", form, size);
            let line = outline(d.fit.unwrap().form, &d);
            let (frame, lamps) = frame(&line);
            assert!(!lamps.indices.is_empty());
            let deep = |p: [f32; 3]| (0..line.len()).map(|i| (line[(i + 1) % line.len()] - line[i]).normalize_or_zero().perp_dot(Vec2::new(p[0], p[1]) - line[i])).fold(f32::MAX, f32::min);
            assert!(frame.vertices.iter().all(|v| deep(v.position) < 0.07), "{form}");
            assert!(lamps.vertices.iter().all(|v| deep(v.position) < 0.30 && v.position[1] > 0.3), "{form}");
            assert!(frame.vertices.iter().chain(&lamps.vertices).all(|v| v.position[2].abs() <= DEEP + 0.03));
        }
    }
}
