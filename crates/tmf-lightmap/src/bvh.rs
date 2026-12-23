//! Triangle BVH for occlusion rays (binned SAH build, any-hit traversal).

type V3 = [f32; 3];

#[inline]
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
pub fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
pub fn normalize(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 1e-20 { scale(a, 1.0 / l) } else { [0.0, 1.0, 0.0] }
}

/// Triangle as `v0` plus two edges (Möller-Trumbore layout).
#[derive(Clone, Copy, Debug)]
pub struct Tri {
    pub v0: V3,
    pub e1: V3,
    pub e2: V3,
}

impl Tri {
    pub fn new(a: V3, b: V3, c: V3) -> Self {
        Tri { v0: a, e1: sub(b, a), e2: sub(c, a) }
    }
}

#[derive(Clone, Copy, Debug)]
struct Node {
    min: V3,
    /// Leaf: first triangle; inner: right child (left child = this + 1).
    index: u32,
    max: V3,
    /// Leaf: triangle count; inner: `INNER | split axis`.
    count: u32,
}

pub struct Bvh {
    nodes: Vec<Node>,
    tris: Vec<Tri>,
}

const INNER: u32 = 0x8000_0000;
const BINS: usize = 12;
const LEAF: usize = 4;

#[derive(Clone, Copy)]
struct Aabb {
    min: V3,
    max: V3,
}

impl Aabb {
    const EMPTY: Aabb = Aabb { min: [f32::INFINITY; 3], max: [f32::NEG_INFINITY; 3] };
    fn grow(&mut self, p: V3) {
        for (k, v) in p.iter().enumerate() {
            self.min[k] = self.min[k].min(*v);
            self.max[k] = self.max[k].max(*v);
        }
    }
    fn union(&mut self, o: &Aabb) {
        self.grow(o.min);
        self.grow(o.max);
    }
    fn area(&self) -> f32 {
        let d = sub(self.max, self.min);
        if d[0] < 0.0 { 0.0 } else { d[0] * d[1] + d[1] * d[2] + d[2] * d[0] }
    }
}

struct Prim {
    bb: Aabb,
    c: V3,
}

impl Bvh {
    pub fn build(tris: Vec<Tri>) -> Bvh {
        let prims: Vec<Prim> = tris
            .iter()
            .map(|t| {
                let mut bb = Aabb::EMPTY;
                bb.grow(t.v0);
                bb.grow(add(t.v0, t.e1));
                bb.grow(add(t.v0, t.e2));
                Prim { c: scale(add(bb.min, bb.max), 0.5), bb }
            })
            .collect();
        let mut order: Vec<u32> = (0..tris.len() as u32).collect();
        let mut nodes = Vec::with_capacity(tris.len() / 2 + 1);
        if !tris.is_empty() {
            build_rec(&prims, &mut order, 0, &mut nodes);
        }
        let tris = order.iter().map(|&i| tris[i as usize]).collect();
        Bvh { nodes, tris }
    }

    /// Nodes (8 words: min, index, max, count) followed by the triangles (9 floats: v0, e1, e2), for the GPU;
    /// returns the words and the node count.
    pub fn flat(&self) -> (Vec<u32>, u32) {
        let mut out = Vec::with_capacity(self.nodes.len() * 8 + self.tris.len() * 9);
        for n in &self.nodes {
            out.extend(n.min.map(f32::to_bits));
            out.push(n.index);
            out.extend(n.max.map(f32::to_bits));
            out.push(n.count);
        }
        for t in &self.tris {
            out.extend(t.v0.iter().chain(&t.e1).chain(&t.e2).map(|v| v.to_bits()));
        }
        (out, self.nodes.len() as u32)
    }

    /// Largest leaf (diagnostics: a degenerate build shows as huge leaves).
    pub fn max_leaf(&self) -> usize {
        self.nodes.iter().filter(|n| n.count & INNER == 0).map(|n| n.count as usize).max().unwrap_or(0)
    }

    /// Deepest node over every triangle below `start` that touches the convex hull of the boxes `a` and `b`; `None`
    /// when there is none: a segment from one box into the other then hits nothing below `start`, else only triangles
    /// below the returned node. Conservative (triangles count with their box and their plane).
    pub fn touching(&self, a: (V3, V3), b: (V3, V3), start: u32) -> Option<u32> {
        let mut at = start;
        loop {
            let n = self.nodes.get(at as usize)?;
            if n.count & INNER == 0 {
                return self.touches(a, b, at).then_some(at);
            }
            at = match (self.touches(a, b, at + 1), self.touches(a, b, n.index)) {
                (true, true) => return Some(at),
                (true, false) => at + 1,
                (false, true) => n.index,
                (false, false) => return None,
            };
        }
    }

    /// Any triangle below `start` touches the hull; ends at the first one.
    fn touches(&self, a: (V3, V3), b: (V3, V3), start: u32) -> bool {
        let mut stack = vec![start];
        while let Some(ni) = stack.pop() {
            let n = &self.nodes[ni as usize];
            if !hull_touches(a, b, n.min, n.max) {
                continue;
            }
            if n.count & INNER != 0 {
                stack.extend([n.index, ni + 1]);
                continue;
            }
            if self.tris[n.index as usize..n.index as usize + n.count as usize].iter().any(|t| t.touches_hull(a, b)) {
                return true;
            }
        }
        false
    }

    /// Box of a node with its triangles (leaf) or its children.
    pub(crate) fn node(&self, node: u32) -> Option<(V3, V3, Result<&[Tri], [u32; 2]>)> {
        let n = self.nodes.get(node as usize)?;
        let below = if n.count & INNER != 0 { Err([node + 1, n.index]) } else { Ok(&self.tris[n.index as usize..n.index as usize + n.count as usize]) };
        Some((n.min, n.max, below))
    }

    /// A node without children.
    pub fn is_leaf(&self, node: u32) -> bool {
        self.nodes.get(node as usize).is_none_or(|n| n.count & INNER == 0)
    }

    /// `true` if anything is hit within `(0, t_max)`.
    pub fn occluded(&self, o: V3, d: V3, t_max: f32) -> bool {
        self.occluded_culled(o, d, t_max, 0)
    }

    /// Like [`Bvh::occluded`]; `cull` > 0 ignores triangles whose front (CCW) faces along `d`,
    /// `cull` < 0 those facing against `d` (one-sided occluders, like a shadow-map pass).
    pub fn occluded_culled(&self, o: V3, d: V3, t_max: f32, cull: i32) -> bool {
        self.occluded_below(0, o, d, t_max, cull)
    }

    /// [`Bvh::occluded_culled`] by the triangles below the node `start`.
    pub fn occluded_below(&self, start: u32, o: V3, d: V3, t_max: f32, cull: i32) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let inv = [1.0 / d[0], 1.0 / d[1], 1.0 / d[2]];
        let mut stack = [0u32; 128];
        let mut sp = 1;
        stack[0] = start;
        while sp > 0 {
            sp -= 1;
            let ni = stack[sp];
            let n = &self.nodes[ni as usize];
            if !slab(n.min, n.max, o, inv, t_max) {
                continue;
            }
            if n.count & INNER == 0 {
                let s = n.index as usize;
                for t in &self.tris[s..s + n.count as usize] {
                    if hit(t, o, d, t_max, cull) {
                        return true;
                    }
                }
            } else if sp + 2 <= stack.len() {
                // Near child last on the stack: close occluders end the search early.
                let (near, far) = if d[(n.count & 3) as usize] < 0.0 { (n.index, ni + 1) } else { (ni + 1, n.index) };
                stack[sp] = far;
                stack[sp + 1] = near;
                sp += 2;
            }
        }
        false
    }
}

/// The hull of two boxes is the union of the boxes between them (`lerp(a, b, t)`, t in 0..1): some of these must
/// overlap the box `min..max` on all axes at once, linear conditions on t.
fn hull_touches(a: (V3, V3), b: (V3, V3), min: V3, max: V3) -> bool {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for k in 0..3 {
        // c + s·t <= 0
        for (c, s) in [(a.0[k] - max[k], b.0[k] - a.0[k]), (min[k] - a.1[k], a.1[k] - b.1[k])] {
            if s == 0.0 {
                if c > 0.0 {
                    return false;
                }
            } else if s > 0.0 {
                t1 = t1.min(-c / s);
            } else {
                t0 = t0.max(-c / s);
            }
        }
    }
    t0 <= t1
}

impl Tri {
    /// The triangle touches the convex hull of the boxes `a` and `b`; conservative ([`Bvh::touching`]).
    pub fn touches_hull(&self, a: (V3, V3), b: (V3, V3)) -> bool {
        let mut bb = Aabb::EMPTY;
        bb.grow(self.v0);
        bb.grow(add(self.v0, self.e1));
        bb.grow(add(self.v0, self.e2));
        hull_touches(a, b, bb.min, bb.max) && !same_side(self, a, b)
    }
}

/// Both boxes lie on one side of the triangle's plane.
fn same_side(t: &Tri, a: (V3, V3), b: (V3, V3)) -> bool {
    let n = cross(t.e1, t.e2);
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for (min, max) in [a, b] {
        let c = dot(n, sub(scale(add(min, max), 0.5), t.v0));
        let r = (0..3).map(|k| n[k].abs() * (max[k] - min[k]) * 0.5).sum::<f32>();
        (lo, hi) = (lo.min(c - r), hi.max(c + r));
    }
    lo > 0.0 || hi < 0.0
}

#[inline]
fn slab(min: V3, max: V3, o: V3, inv: V3, t_max: f32) -> bool {
    let mut t0 = 0.0f32;
    let mut t1 = t_max;
    for k in 0..3 {
        let a = (min[k] - o[k]) * inv[k];
        let b = (max[k] - o[k]) * inv[k];
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        // NaN (0 * inf) leaves the bounds unchanged.
        if lo > t0 {
            t0 = lo;
        }
        if hi < t1 {
            t1 = hi;
        }
    }
    t0 <= t1
}

#[inline]
fn hit(t: &Tri, o: V3, d: V3, t_max: f32, cull: i32) -> bool {
    let p = cross(d, t.e2);
    // det = -d·n with n = e1 x e2 (front normal).
    let det = dot(t.e1, p);
    if det.abs() < 1e-12 || (cull > 0 && det < 0.0) || (cull < 0 && det > 0.0) {
        return false;
    }
    let inv = 1.0 / det;
    let s = sub(o, t.v0);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let q = cross(s, t.e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    let tt = dot(t.e2, q) * inv;
    tt > 0.0 && tt < t_max
}

fn build_rec(prims: &[Prim], idx: &mut [u32], first: u32, nodes: &mut Vec<Node>) -> usize {
    let me = nodes.len();
    let mut bb = Aabb::EMPTY;
    let mut cb = Aabb::EMPTY;
    for &i in idx.iter() {
        bb.union(&prims[i as usize].bb);
        cb.grow(prims[i as usize].c);
    }
    nodes.push(Node { min: bb.min, index: first, max: bb.max, count: idx.len() as u32 });
    if idx.len() <= LEAF {
        return me;
    }
    // Binned SAH over the widest centroid axis.
    let ext = sub(cb.max, cb.min);
    let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] { 0 } else if ext[1] >= ext[2] { 1 } else { 2 };
    if ext[axis] <= 1e-6 {
        return split_half(prims, idx, first, nodes, me, axis);
    }
    let k = BINS as f32 / ext[axis];
    let bin_of = |i: u32| (((prims[i as usize].c[axis] - cb.min[axis]) * k) as usize).min(BINS - 1);
    let mut bins = [(Aabb::EMPTY, 0usize); BINS];
    for &i in idx.iter() {
        let b = &mut bins[bin_of(i)];
        b.0.union(&prims[i as usize].bb);
        b.1 += 1;
    }
    let mut right_area = [0.0f32; BINS];
    let mut acc = Aabb::EMPTY;
    let mut cnt = 0;
    let mut right_cnt = [0usize; BINS];
    for s in (1..BINS).rev() {
        acc.union(&bins[s].0);
        cnt += bins[s].1;
        right_area[s] = acc.area();
        right_cnt[s] = cnt;
    }
    let mut best = (f32::INFINITY, 0);
    let mut acc = Aabb::EMPTY;
    let mut cnt = 0;
    for s in 1..BINS {
        acc.union(&bins[s - 1].0);
        cnt += bins[s - 1].1;
        let cost = acc.area() * cnt as f32 + right_area[s] * right_cnt[s] as f32;
        if cnt > 0 && right_cnt[s] > 0 && cost < best.0 {
            best = (cost, s);
        }
    }
    if best.1 == 0 {
        return split_half(prims, idx, first, nodes, me, axis);
    }
    // Partition in place.
    let mut l = 0;
    for j in 0..idx.len() {
        if bin_of(idx[j]) < best.1 {
            idx.swap(l, j);
            l += 1;
        }
    }
    if l == 0 || l == idx.len() {
        return split_half(prims, idx, first, nodes, me, axis);
    }
    nodes[me].count = INNER | axis as u32;
    let (a, b) = idx.split_at_mut(l);
    build_rec(prims, a, first, nodes);
    let right = build_rec(prims, b, first + l as u32, nodes);
    nodes[me].index = right as u32;
    me
}

/// Fallback when SAH finds no split (coincident centroids): halves by index, so leaves stay small.
fn split_half(prims: &[Prim], idx: &mut [u32], first: u32, nodes: &mut Vec<Node>, me: usize, axis: usize) -> usize {
    let l = idx.len() / 2;
    nodes[me].count = INNER | axis as u32;
    let (a, b) = idx.split_at_mut(l);
    build_rec(prims, a, first, nodes);
    let right = build_rec(prims, b, first + l as u32, nodes);
    nodes[me].index = right as u32;
    me
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_and_misses() {
        let mut tris = Vec::new();
        for i in 0..100 {
            let x = i as f32 * 2.0;
            tris.push(Tri::new([x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 0.0, 1.0]));
        }
        let bvh = Bvh::build(tris);
        assert!(bvh.occluded([50.2, 5.0, 0.2], [0.0, -1.0, 0.0], 100.0));
        assert!(!bvh.occluded([51.5, 5.0, 0.2], [0.0, -1.0, 0.0], 100.0));
        assert!(!bvh.occluded([50.2, 5.0, 0.2], [0.0, -1.0, 0.0], 4.0));
        assert!(!bvh.occluded([50.2, 5.0, 0.2], [0.0, 1.0, 0.0], 100.0));
    }
}
