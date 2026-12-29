//! Curved surfaces laid flat, so that a pattern runs on over their facets: along a bend it counts the length of the arc.

use std::collections::{HashMap, VecDeque};

use glam::{Quat, Vec2, Vec3};

use super::panel::axes;

/// Cosine of the most two facets of one curved surface turn against each other (37 degrees).
const SMOOTH: f32 = 0.8;
/// So many triangles at one point are compared with each other; only made-up models have more.
const MEET: usize = 200;
/// Points nearer than this are one (m).
const NEAR: f32 = 5e-3;
/// Where a surface closes in itself the pattern has a seam: neighbours farther apart than this do not pull each other (m).
const SEAM: f32 = 4.0;
const ROUNDS: usize = 80;
/// Steeper than this (the part of the normal that is upright) a facet has its pattern upright.
const STEEP: f32 = 0.75;

/// The points of all facets, near ones as one.
#[derive(Default)]
struct Points {
    cells: HashMap<[i32; 3], Vec<usize>>,
    at: Vec<Vec3>,
}

impl Points {
    fn number(&mut self, p: Vec3) -> usize {
        let cell = |p: Vec3| (p / (4.0 * NEAR)).floor().as_ivec3().to_array();
        let (lo, hi) = (cell(p - NEAR), cell(p + NEAR));
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let there = self.cells.get(&[x, y, z]).into_iter().flatten().find(|k| self.at[**k].distance(p) < NEAR);
                    if let Some(k) = there {
                        return *k;
                    }
                }
            }
        }
        self.at.push(p);
        self.cells.entry(cell(p)).or_default().push(self.at.len() - 1);
        self.at.len() - 1
    }
}

struct Sets(Vec<usize>);

impl Sets {
    fn of(&mut self, mut k: usize) -> usize {
        while self.0[k] != k {
            self.0[k] = self.0[self.0[k]];
            k = self.0[k];
        }
        k
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.of(a), self.of(b));
        self.0[a.max(b)] = a.min(b);
    }
}

/// All triangles of one plane that hang together.
struct Facet {
    n: Vec3,
    area: f32,
    right: Vec3,
    up: Vec3,
    off: Vec2,
    links: Vec<usize>,
}

impl Facet {
    fn at(&self, p: Vec3) -> Vec2 {
        Vec2::new(p.dot(self.right), p.dot(self.up)) + self.off
    }
}

struct Link {
    ends: [usize; 2],
    shared: Vec<usize>,
    middle: Vec3,
    /// From one end of what they share to the other.
    edge: Vec3,
    long: f32,
}

/// Right and up on the facet with the normal `n` behind one with `from` and these axes. Steep ones keep to the upright.
fn carried(from: Vec3, [right, up]: [Vec3; 2], n: Vec3) -> [Vec3; 2] {
    let turn = Quat::from_rotation_arc(from, n);
    let (right, up) = (turn * right, turn * up);
    if n.y.abs() > STEEP {
        return [right, up];
    }
    let (r, u) = axes(n);
    let near = [[r, u], [u, -r], [-r, -u], [-u, r]].into_iter().max_by(|a, b| a[0].dot(right).total_cmp(&b[0].dot(right)));
    near.unwrap_or([right, up])
}

/// Metres to the right and up for the corners of every triangle; `None` for those of flat surfaces.
pub fn unroll(triangles: &[([Vec3; 3], Vec3)]) -> Vec<Option<[Vec2; 3]>> {
    let mut points = Points::default();
    let corners: Vec<[usize; 3]> = triangles.iter().map(|t| t.0.map(|p| points.number(p))).collect();
    let mut around: Vec<Vec<usize>> = vec![Vec::new(); points.at.len()];
    for (i, c) in corners.iter().enumerate() {
        c.iter().for_each(|k| around[*k].push(i));
    }
    let mut sets = Sets((0..triangles.len()).collect());
    for (k, all) in around.iter().enumerate() {
        let all = &all[..all.len().min(MEET)];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                let (n, m) = (triangles[*a].1, triangles[*b].1);
                if n.dot(m) > 0.999_998 && triangles[*b].0.iter().all(|p| (*p - points.at[k]).dot(n).abs() < 0.02) {
                    sets.join(*a, *b);
                }
            }
        }
    }
    let mut number: HashMap<usize, usize> = HashMap::new();
    let mut facets: Vec<Facet> = Vec::new();
    let of: Vec<usize> = (0..triangles.len())
        .map(|i| {
            let ([a, b, c], n) = triangles[i];
            let f = *number.entry(sets.of(i)).or_insert_with(|| {
                let (right, up) = axes(n);
                facets.push(Facet { n, area: 0.0, right, up, off: Vec2::ZERO, links: Vec::new() });
                facets.len() - 1
            });
            facets[f].area += (b - a).cross(c - a).length() * 0.5;
            f
        })
        .collect();
    let mut shared: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
    for (k, all) in around.iter().enumerate() {
        let mut here: Vec<usize> = all.iter().map(|i| of[*i]).collect();
        here.sort_unstable();
        here.dedup();
        here.truncate(MEET);
        for (i, a) in here.iter().enumerate() {
            for b in here[i + 1..].iter().filter(|b| facets[*a].n.dot(facets[**b].n) > SMOOTH) {
                shared.entry([*a, *b]).or_default().push(k);
            }
        }
    }
    let mut links: Vec<Link> = shared
        .into_iter()
        .filter_map(|(ends, shared)| {
            let first = points.at[shared[0]];
            let edge = shared.iter().map(|k| points.at[*k] - first).fold(Vec3::ZERO, |a, b| if b.length() > a.length() { b } else { a });
            let long = edge.length();
            let middle = shared.iter().map(|k| points.at[*k] - first).sum::<Vec3>() / shared.len() as f32 + first;
            (long > NEAR).then_some(Link { ends, shared, middle, edge, long })
        })
        .collect();
    links.sort_by_key(|l| l.ends);
    for (i, l) in links.iter().enumerate() {
        l.ends.iter().for_each(|f| facets[*f].links.push(i));
    }
    // From the largest upright facet of each surface to its neighbours: first all around a tunnel, then on along it. Row by
    // row the inner side of a bend would be shorter than the outer one, and the ceiling between them torn.
    let steep = |f: &Facet| f.n.y.abs() <= STEEP;
    let mut order: Vec<usize> = (0..facets.len()).filter(|f| !facets[*f].links.is_empty()).collect();
    order.sort_by(|a, b| steep(&facets[*b]).cmp(&steep(&facets[*a])).then(facets[*b].area.total_cmp(&facets[*a].area)).then(a.cmp(b)));
    let mut first = vec![false; facets.len()];
    let mut done = vec![false; facets.len()];
    for start in order {
        if done[start] {
            continue;
        }
        first[start] = true;
        // Facet and link it comes from, and the facet itself.
        let mut around: VecDeque<(Option<(usize, usize)>, usize)> = VecDeque::from([(None, start)]);
        let mut along = VecDeque::new();
        while let Some((from, to)) = around.pop_front().or_else(|| along.pop_front()) {
            if std::mem::replace(&mut done[to], true) {
                continue;
            }
            if let Some((f, l)) = from {
                let (before, middle): (&Facet, Vec3) = (&facets[f], links[l].middle);
                let (there, [right, up]) = (before.at(middle), carried(before.n, [before.right, before.up], facets[to].n));
                let t = &mut facets[to];
                (t.right, t.up, t.off) = (right, up, Vec2::ZERO);
                t.off = there - t.at(middle);
            }
            let t = &facets[to];
            for l in &t.links {
                let Link { ends, edge, .. } = &links[*l];
                let next = if edge.dot(t.right).abs() >= edge.dot(t.up).abs() { &mut around } else { &mut along };
                next.push_back((Some((to, *l)), ends[usize::from(ends[0] == to)]));
            }
        }
    }
    // Curved both ways, rows of facets have different lengths: that is spread over all of them.
    let pulls: Vec<bool> = links.iter().map(|l| (facets[l.ends[0]].at(l.middle) - facets[l.ends[1]].at(l.middle)).length() < SEAM).collect();
    for _ in 0..ROUNDS {
        let mut most = 0.0f32;
        for f in (0..facets.len()).filter(|f| !first[*f]) {
            let (mut sum, mut weight) = (Vec2::ZERO, 0.0);
            for l in facets[f].links.iter().filter(|l| pulls[**l]).map(|l| &links[*l]) {
                let other = &facets[l.ends[usize::from(l.ends[0] == f)]];
                sum += (other.at(l.middle) - facets[f].at(l.middle)) * l.long;
                weight += l.long;
            }
            if weight > 0.0 {
                facets[f].off += sum / weight;
                most = most.max((sum / weight).length());
            }
        }
        if most < 1e-4 {
            break;
        }
    }
    // One place for a point on all facets it holds together.
    let mut places: HashMap<[usize; 2], usize> = HashMap::new();
    let mut held: Vec<[usize; 2]> = Vec::new();
    for (i, c) in corners.iter().enumerate().filter(|(i, _)| !facets[of[*i]].links.is_empty()) {
        for k in c {
            places.entry([of[i], *k]).or_insert_with(|| {
                held.push([of[i], *k]);
                held.len() - 1
            });
        }
    }
    let mut same = Sets((0..held.len()).collect());
    for l in links.iter().zip(&pulls).filter(|l| *l.1).map(|l| l.0) {
        for k in &l.shared {
            same.join(places[&[l.ends[0], *k]], places[&[l.ends[1], *k]]);
        }
    }
    let mut mean = vec![(Vec2::ZERO, 0.0f32); held.len()];
    for (i, [f, k]) in held.iter().enumerate() {
        let m = &mut mean[same.of(i)];
        *m = (m.0 + facets[*f].at(points.at[*k]), m.1 + 1.0);
    }
    corners
        .iter()
        .zip(&of)
        .map(|(c, f)| {
            (!facets[*f].links.is_empty()).then(|| {
                c.map(|k| {
                    let (sum, n) = mean[same.of(places[&[*f, k]])];
                    sum / n
                })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thousands of facets that all meet in one point, as a model might hold them.
    #[test]
    fn a_made_up_model_does_not_take_minutes() {
        let n = 60_000;
        let at = |i: usize| {
            let (s, c) = (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
            Vec3::new(50.0 * c, 40.0 + (i % 7) as f32 * 0.1, 50.0 * s)
        };
        let all: Vec<_> = (0..n).map(|i| [Vec3::ZERO, at(i), at(i + 1)]).filter_map(|t| Some((t, (t[1] - t[0]).cross(t[2] - t[0]).try_normalize()?))).collect();
        let t = std::time::Instant::now();
        assert_eq!(unroll(&all).len(), all.len());
        assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    }

    /// A strip of walls along a bend of 90 degrees, 600 m off the origin as on a track: an outline (across, up) swept in
    /// facets of 3 degrees, `radius` to its middle. Every second one is cut across, as at the mouth of a tunnel.
    fn swept(outline: &[Vec2], radius: f32, rise: f32) -> Vec<([Vec3; 3], Vec3)> {
        let at = |i: usize, p: Vec2| {
            let (s, c) = (i as f32 * 3.0).to_radians().sin_cos();
            Vec3::new(600.0 + (radius + p.x) * c, 40.0 + p.y + rise * i as f32, 580.0 + (radius + p.x) * s)
        };
        let mut all = Vec::new();
        let mut add = |t: [Vec3; 3]| all.extend((t[1] - t[0]).cross(t[2] - t[0]).try_normalize().map(|n| (t, n)));
        for i in 0..30 {
            for w in outline.windows(2) {
                let [a, b, c, d] = [at(i, w[0]), at(i, w[1]), at(i + 1, w[1]), at(i + 1, w[0])];
                let cut = if i % 2 == 0 { 0.1 } else { 1.0 };
                let (e, f) = (a.lerp(b, cut), d.lerp(c, cut));
                [[a, e, f], [a, f, d], [e, b, c], [e, c, f]].into_iter().for_each(&mut add);
            }
        }
        all
    }

    /// The largest jump of the pattern between smooth neighbours at the points they share (m), and by how much it is
    /// stretched or pressed at most.
    fn jumps(all: &[([Vec3; 3], Vec3)]) -> (f32, [f32; 2]) {
        let flat = unroll(all);
        let (mut jump, mut stretch) = (0.0f32, [f32::MAX, 0.0f32]);
        for (i, ((p, n), u)) in all.iter().zip(&flat).enumerate() {
            let Some(u) = u else { continue };
            for ((q, m), v) in all[i + 1..].iter().zip(&flat[i + 1..]).filter_map(|(a, b)| Some((a, b.as_ref()?))) {
                let met: Vec<f32> = (0..9).filter(|k| p[k / 3].distance(q[k % 3]) < NEAR).map(|k| u[k / 3].distance(v[k % 3])).collect();
                if n.dot(*m) > SMOOTH && met.len() > 1 {
                    jump = met.into_iter().fold(jump, f32::max);
                }
            }
            for k in 0..3 {
                let share = u[k].distance(u[(k + 1) % 3]) / p[k].distance(p[(k + 1) % 3]);
                if p[k].distance(p[(k + 1) % 3]) > 0.2 {
                    stretch = [stretch[0].min(share), stretch[1].max(share)];
                }
            }
        }
        (jump, stretch)
    }

    #[test]
    fn a_pattern_runs_on_along_a_bent_wall() {
        for (radius, rise) in [(48.0, 0.0), (20.0, 0.0), (48.0, 0.4)] {
            let wall = swept(&[Vec2::ZERO, Vec2::Y * 8.0], radius, rise);
            let (jump, [least, most]) = jumps(&wall);
            assert!(jump < 0.01, "a jump of {jump} m at {radius} m");
            assert!(least > 0.97 && most < 1.03, "stretched from {least} to {most} at {radius} m, {rise}");
            // Level, it is as long as the arc and upright.
            if rise == 0.0 {
                let all: Vec<Vec2> = unroll(&wall).into_iter().flatten().flatten().collect();
                let [lo, hi] = [all.iter().fold(Vec2::MAX, |a, b| a.min(*b)), all.iter().fold(Vec2::MIN, |a, b| a.max(*b))];
                assert!((hi - lo - Vec2::new(radius * std::f32::consts::FRAC_PI_2, 8.0)).abs().max_element() < 0.1, "{}", hi - lo);
            }
        }
    }

    #[test]
    fn an_arch_in_a_bend_has_no_jumps_either() {
        let arch: Vec<Vec2> = (0..=12).map(|k| Vec2::from_angle((k as f32 * 15.0).to_radians()) * Vec2::new(7.0, 6.0)).collect();
        // The outer wall is a third longer than the inner one.
        for (rise, limits) in [(0.0, 0.9..1.3), (0.4, 0.3..1.6)] {
            let (jump, [least, most]) = jumps(&swept(&arch, 48.0, rise));
            assert!(jump < 0.01, "a jump of {jump} m");
            assert!(limits.contains(&least) && limits.contains(&most), "stretched from {least} to {most}");
        }
    }

    #[test]
    fn flat_surfaces_stay_out_of_it() {
        let wall = swept(&[Vec2::ZERO, Vec2::X * 8.0], 48.0, 0.0);
        assert!(unroll(&wall).iter().all(Option::is_none), "a level floor is flat, also in a bend");
        assert!(unroll(&[]).is_empty());
    }
}
