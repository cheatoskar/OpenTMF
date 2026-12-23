//! The whole bake on the GPU: UV raster of the receivers into position/normal/id textures, world
//! triangles for the shadow maps, shadow-map visibility ([`crate::gpu`]), smoothing, encoding,
//! cell dilation and the mip level. The CPU only flattens the scene into buffers and reads back the
//! finished atlas (and, for diagnostics, the per-texel terms).
//!
//! Atlases larger than the memory budget are done in horizontal strips with a halo of
//! [`HALO`] rows (smoothing radius plus dilation reach), so every strip is exact in its core rows.

use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use rayon::prelude::*;
use tmf_scene::RenderScene;
use wgpu::util::DeviceExt;

use crate::bake::{Encoding, normal_matrix};
use crate::gpu::{DirUniform, GpuBaker, GpuRequest, STRIDE, box_range, dir_uniform};

/// Smoothing radius (2) plus the 64 dilation passes, rounded up to an even row count.
const HALO: u32 = 66;
/// Wall time one job of the block light pass aims for (driver watchdogs, phones, frames of a running game).
const LIGHT_JOB_TARGET: Duration = Duration::from_millis(15);
/// BVH nodes one texel may visit per job of the block light pass (it finishes the ray it is on); a texel with more to
/// do goes on in a later job. Bounds the time of the slowest thread, which no split by texels can shorten.
const LIGHT_JOB_VISITS: u32 = 300;
/// Texels of the first job, and the size below which jobs only shrink while one of this size takes longer than
/// 3x LIGHT_JOB_TARGET: smaller jobs leave a fast GPU half idle and run several times longer in all.
const LIGHT_JOB_TEXELS: u32 = 1 << 17;
/// Jobs of the block light pass on the queue at once: the next one is there when a job ends, also while a running
/// game puts its frames in between. Each stays a submission of its own for the driver's watchdog.
const LIGHT_JOBS_AHEAD: usize = 3;
const DILATE_PASSES: u32 = 64;
/// Depth array layers per chunk of sky slabs: two (nearest and farthest hit) for each slab map.
const SLAB_LAYERS: usize = 16;
/// Receiver slabs a chunk serves; it needs the maps of one slab more (the one before the first).
const CHUNK_SLABS: usize = SLAB_LAYERS / 2 - 1;
const MAX_SLABS: u64 = 256;
/// Texture and buffer bytes per atlas row and texel that a strip may use (about).
const BYTES_PER_TEXEL: u64 = 112;

const TYPES: &str = r#"
struct Inst {
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    // vertex base, first index, vertex count, flags (1 = mirrored)
    mi: vec4<u32>,
    n0: vec4<f32>,
    n1: vec4<f32>,
    n2: vec4<f32>,
    // x0, y0, x1, y1 in atlas pixels
    cell: vec4<f32>,
    // atlas x = u * px.x + px.y, atlas y = v * px.z + px.w
    px: vec4<f32>,
    // material, mesh, first triangle, triangle count
    ids: vec4<u32>,
};
"#;

const INST_FNS: &str = r#"
fn xf(i: Inst, p: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(i.m0.xyz, p) + i.m0.w, dot(i.m1.xyz, p) + i.m1.w, dot(i.m2.xyz, p) + i.m2.w);
}

fn vpos(v: u32) -> vec3<f32> {
    return vec3<f32>(verts[v * 8u], verts[v * 8u + 1u], verts[v * 8u + 2u]);
}

fn find_inst(t: u32, n: u32) -> u32 {
    var lo = 0u;
    var hi = n - 1u;
    while (lo < hi) {
        let mid = (lo + hi + 1u) / 2u;
        if (insts[mid].ids.z <= t) {
            lo = mid;
        } else {
            hi = mid - 1u;
        }
    }
    return lo;
}

// Order-preserving float -> uint, for atomic min/max.
fn enc(f: f32) -> u32 {
    let b = bitcast<u32>(f);
    return select(b | 0x80000000u, ~b, (b >> 31u) == 1u);
}
"#;

const EXPAND: &str = r#"
@group(0) @binding(0) var<uniform> ex: vec4<u32>;
@group(0) @binding(1) var<storage, read> insts: array<Inst>;
@group(0) @binding(2) var<storage, read> verts: array<f32>;
@group(0) @binding(3) var<storage, read> idx: array<u32>;
@group(0) @binding(4) var<storage, read_write> out: array<f32>;
@group(0) @binding(5) var<storage, read_write> bb: array<atomic<u32>>;
var<workgroup> wb: array<atomic<u32>, 6>;

@compute @workgroup_size(64)
fn cs_expand(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li < 3u) {
        atomicStore(&wb[li], 0xffffffffu);
    }
    if (li >= 3u && li < 6u) {
        atomicStore(&wb[li], 0u);
    }
    workgroupBarrier();
    let t = gid.y * ex.z + gid.x;
    if (t < ex.x) {
        let ins = insts[find_inst(t, ex.y)];
        let loc = t - ins.ids.z;
        // Past the instance's last triangle: the gap before the sun-only casters.
        let inside = loc < ins.ids.w;
        let li3 = select(0u, loc * 3u, inside);
        let ia = idx[ins.mi.y + li3];
        let ib = idx[ins.mi.y + li3 + 1u];
        let ic = idx[ins.mi.y + li3 + 2u];
        var ok = false;
        var pa = vec3<f32>(0.0);
        var pb = vec3<f32>(0.0);
        var pc = vec3<f32>(0.0);
        if (inside && ia < ins.mi.z && ib < ins.mi.z && ic < ins.mi.z) {
            pa = xf(ins, vpos(ins.mi.x + ia));
            pb = xf(ins, vpos(ins.mi.x + ib));
            pc = xf(ins, vpos(ins.mi.x + ic));
            if ((ins.mi.w & 1u) == 1u) {
                let tmp = pb;
                pb = pc;
                pc = tmp;
            }
            let lim = vec3<f32>(1.0e5);
            let sane = all(abs(pa) < lim) && all(abs(pb) < lim) && all(abs(pc) < lim);
            let cr = cross(pb - pa, pc - pa);
            ok = sane && dot(cr, cr) > 1.0e-12;
        }
        let o = t * 9u;
        if (ok) {
            out[o] = pa.x; out[o + 1u] = pa.y; out[o + 2u] = pa.z;
            out[o + 3u] = pb.x; out[o + 4u] = pb.y; out[o + 5u] = pb.z;
            out[o + 6u] = pc.x; out[o + 7u] = pc.y; out[o + 8u] = pc.z;
            for (var k = 0; k < 3; k++) {
                var p = pa;
                if (k == 1) { p = pb; }
                if (k == 2) { p = pc; }
                atomicMin(&wb[0], enc(p.x)); atomicMin(&wb[1], enc(p.y)); atomicMin(&wb[2], enc(p.z));
                atomicMax(&wb[3], enc(p.x)); atomicMax(&wb[4], enc(p.y)); atomicMax(&wb[5], enc(p.z));
            }
        } else {
            for (var k = 0u; k < 9u; k++) {
                out[o + k] = 0.0;
            }
        }
    }
    workgroupBarrier();
    if (li < 3u) {
        atomicMin(&bb[li], atomicLoad(&wb[li]));
    }
    if (li >= 3u && li < 6u) {
        atomicMax(&bb[li], atomicLoad(&wb[li]));
    }
}
"#;

const DIR_STRUCT: &str = r#"
struct Dir {
    r: vec4<f32>,
    u: vec4<f32>,
    d: vec4<f32>,
    lo: vec4<f32>,
    inv: vec4<f32>,
    misc: vec4<u32>,
    bias: vec4<f32>,
    slab: vec4<f32>,
};
"#;

/// Triangles are culled per cluster of `CLUSTER` consecutive world triangles.
const CLUSTER: u32 = 64;

const BOXES: &str = r#"
@group(0) @binding(0) var<uniform> bp: vec4<u32>;
@group(0) @binding(1) var<storage, read> tris: array<f32>;
@group(0) @binding(2) var<storage, read_write> boxes: array<vec4<f32>>;

@compute @workgroup_size(64)
fn cs_boxes(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if (c >= bp.y) {
        return;
    }
    var lo = vec3<f32>(1.0e30);
    var hi = vec3<f32>(-1.0e30);
    for (var t = c * 64u; t < min(c * 64u + 64u, bp.x); t++) {
        let o = t * 9u;
        let a = vec3<f32>(tris[o], tris[o + 1u], tris[o + 2u]);
        let b = vec3<f32>(tris[o + 3u], tris[o + 4u], tris[o + 5u]);
        let d = vec3<f32>(tris[o + 6u], tris[o + 7u], tris[o + 8u]);
        // Dropped triangles are written as zeros.
        if (all(a == b) && all(b == d)) {
            continue;
        }
        lo = min(lo, min(a, min(b, d)));
        hi = max(hi, max(a, max(b, d)));
    }
    if (lo.x > hi.x) {
        lo = vec3<f32>(0.0);
        hi = vec3<f32>(0.0);
    }
    let h = (hi - lo) * 0.5;
    boxes[c * 2u] = vec4<f32>((lo + hi) * 0.5, h.x);
    boxes[c * 2u + 1u] = vec4<f32>(h.y, h.z, 0.0, 0.0);
}
"#;

const CULL: &str = r#"
@group(0) @binding(0) var<uniform> cp: CullParams;
@group(0) @binding(1) var<storage, read> boxes: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> slabs: array<Dir>;
@group(0) @binding(3) var<storage, read_write> list: array<u32>;
@group(0) @binding(4) var<storage, read_write> args: array<atomic<u32>>;

// d = light direction, info = first slab, slab count, list words per slab, cluster count
struct CullParams {
    d: vec4<f32>,
    info: vec4<u32>,
};

// Appends every cluster to the list of each slab map whose depth window it touches; `args` holds the
// indirect draw arguments of the slabs (vertex count preset, instance count counted here).
@compute @workgroup_size(64)
fn cs_cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if (c >= cp.info.w) {
        return;
    }
    let b0 = boxes[c * 2u];
    let b1 = boxes[c * 2u + 1u];
    let dc = dot(b0.xyz, cp.d.xyz);
    let dr = dot(abs(cp.d.xyz), vec3<f32>(b0.w, b1.x, b1.y));
    let dlo = dc - dr;
    let dhi = dc + dr;
    for (var k = 0u; k < cp.info.y; k++) {
        let s = slabs[cp.info.x + k];
        let hi = s.lo.z;
        let lo = hi - 1.0 / s.inv.z;
        if (dhi >= lo - 0.05 && dlo <= hi + 0.05) {
            let slot = atomicAdd(&args[k * 4u + 1u], 1u);
            list[k * cp.info.z + slot] = c;
        }
    }
}
"#;

const CULL_VS: &str = r#"
@group(1) @binding(0) var<storage, read> list: array<u32>;

@vertex
fn vs_cull(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> @builtin(position) vec4<f32> {
    let tri = list[ii] * 64u + vi / 3u;
    let o = tri * 9u + (vi % 3u) * 3u;
    let q = project(vec3<f32>(tris[o], tris[o + 1u], tris[o + 2u]));
    return vec4<f32>(q.x * 2.0 - 1.0, q.y * 2.0 - 1.0, q.z, 1.0);
}
"#;

const REDUCE: &str = r#"
@group(0) @binding(0) var<uniform> rd: vec4<u32>;
@group(0) @binding(1) var postex: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> bb: array<atomic<u32>>;
var<workgroup> wb: array<atomic<u32>, 7>;

@compute @workgroup_size(8, 8)
fn cs_reduce(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li < 3u) {
        atomicStore(&wb[li], 0xffffffffu);
    }
    if (li >= 3u && li < 7u) {
        atomicStore(&wb[li], 0u);
    }
    workgroupBarrier();
    if (gid.x < rd.x && gid.y < rd.y) {
        let p = textureLoad(postex, vec2<i32>(gid.xy), 0);
        if (p.w > 0.5) {
            atomicMin(&wb[0], enc(p.x)); atomicMin(&wb[1], enc(p.y)); atomicMin(&wb[2], enc(p.z));
            atomicMax(&wb[3], enc(p.x)); atomicMax(&wb[4], enc(p.y)); atomicMax(&wb[5], enc(p.z));
            if (gid.y >= rd.z && gid.y < rd.w) {
                atomicAdd(&wb[6], 1u);
            }
        }
    }
    workgroupBarrier();
    if (li < 3u) {
        atomicMin(&bb[li], atomicLoad(&wb[li]));
    }
    if (li >= 3u && li < 6u) {
        atomicMax(&bb[li], atomicLoad(&wb[li]));
    }
    if (li == 6u) {
        atomicAdd(&bb[6], atomicLoad(&wb[6]));
    }
}
"#;

const REDUCE_FNS: &str = r#"
fn enc(f: f32) -> u32 {
    let b = bitcast<u32>(f);
    return select(b | 0x80000000u, ~b, (b >> 31u) == 1u);
}
"#;

const RASTER: &str = r#"
@group(0) @binding(0) var<uniform> rp: vec4<u32>;
@group(0) @binding(1) var<storage, read> insts: array<Inst>;
@group(0) @binding(2) var<storage, read> verts: array<f32>;
@group(0) @binding(3) var<storage, read> idx: array<u32>;
// x = 1: walk the triangles backwards (first writer wins), y = triangle count, z = leading triangles of shared sets:
// backwards they still come first, any other writer wins over them
@group(0) @binding(4) var<uniform> rf: vec4<u32>;

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) wp: vec3<f32>,
    @location(1) wn: vec3<f32>,
    @location(2) @interpolate(flat) face: vec3<f32>,
    @location(3) @interpolate(flat) cell: vec4<f32>,
    @location(4) @interpolate(flat) ids: vec2<u32>,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> VOut {
    var o: VOut;
    o.clip = vec4<f32>(3.0, 3.0, 0.5, 1.0);
    o.wp = vec3<f32>(0.0);
    o.wn = vec3<f32>(0.0);
    o.face = vec3<f32>(0.0);
    o.cell = vec4<f32>(0.0);
    o.ids = vec2<u32>(0u);
    var tri = vi / 3u;
    if (rf.x == 1u) {
        tri = select(rf.y - 1u - (tri - rf.z), rf.z - 1u - tri, tri < rf.z);
    }
    let corner = vi % 3u;
    let ins = insts[find_inst(tri, rp.w)];
    let base = ins.mi.y + (tri - ins.ids.z) * 3u;
    var ii = array<u32, 3>(idx[base], idx[base + 1u], idx[base + 2u]);
    if (ii[0] >= ins.mi.z || ii[1] >= ins.mi.z || ii[2] >= ins.mi.z) {
        return o;
    }
    let p0 = xf(ins, vpos(ins.mi.x + ii[0]));
    let p1 = xf(ins, vpos(ins.mi.x + ii[1]));
    let p2 = xf(ins, vpos(ins.mi.x + ii[2]));
    var wp = p0;
    if (corner == 1u) { wp = p1; }
    if (corner == 2u) { wp = p2; }
    let b = (ins.mi.x + ii[corner]) * 8u;
    let ln = vec3<f32>(verts[b + 3u], verts[b + 4u], verts[b + 5u]);
    let uv = vec2<f32>(verts[b + 6u], verts[b + 7u]);
    let px = vec2<f32>(uv.x * ins.px.x + ins.px.y, uv.y * ins.px.z + ins.px.w);
    o.clip = vec4<f32>(
        px.x / f32(rp.x) * 2.0 - 1.0,
        1.0 - (px.y - f32(rp.y)) / f32(rp.z) * 2.0,
        0.5,
        1.0);
    o.wp = wp;
    o.wn = ins.n0.xyz * ln.x + ins.n1.xyz * ln.y + ins.n2.xyz * ln.z;
    o.face = normalize(cross(p1 - p0, p2 - p0));
    o.cell = ins.cell;
    o.ids = vec2<u32>(ins.ids.x, ins.ids.y);
    return o;
}

fn normal_of(v: VOut) -> vec3<f32> {
    let l2 = dot(v.wn, v.wn);
    var n = v.face;
    if (l2 > 1.0e-12) {
        n = v.wn * inverseSqrt(l2);
    }
    return n;
}

fn covers(v: VOut, n: vec3<f32>) -> bool {
    let gx = v.clip.x;
    let gy = v.clip.y + f32(rp.y);
    if (gx < v.cell.x || gx >= v.cell.z || gy < v.cell.y || gy >= v.cell.w) {
        return false;
    }
    let lim = vec3<f32>(1.0e30);
    return all(abs(v.wp) < lim) && dot(n, n) > 0.5;
}

struct FOut {
    @location(0) pos: vec4<f32>,
    @location(1) nrm: vec4<f32>,
};

@fragment
fn fs(v: VOut) -> FOut {
    let n = normal_of(v);
    if (!covers(v, n)) {
        discard;
    }
    var o: FOut;
    o.pos = vec4<f32>(v.wp, 1.0);
    o.nrm = vec4<f32>(n, 0.0);
    return o;
}

// The material of a texel is the one of the first instance that wrote it (the allocation of
// the fitted per-material encodings did the same), those with a shared set only where no other
// writes; position and normal come from the last one.
@fragment
fn fs_ids(v: VOut) -> @location(0) vec2<u32> {
    if (!covers(v, normal_of(v))) {
        discard;
    }
    return v.ids;
}
"#;

const VIS_TAIL: &str = r#"
@group(1) @binding(0) var postex: texture_2d<f32>;
@group(1) @binding(1) var<storage, read_write> acc: array<vec4<f32>>;
@group(1) @binding(2) var depth: texture_depth_2d_array;
@group(1) @binding(3) var nrmtex: texture_2d<f32>;
@group(1) @binding(4) var<storage, read> slabs: array<Dir>;

// Visibility of `p` for a map of the receiver's slab (layer `la`, nearest hit from the light) and the
// map of the slab before it (layer `lb`, farthest hit): an occluder within the range exists when the
// nearest hit in the own slab lies above `p`, or the farthest hit in the slab before is not more than
// one slab length (= the range) above it. `dd` is the own slab's map; `sun` maps use `la` only.
fn lit_at(dd: Dir, la: i32, lb: i32, p: vec3<f32>) -> f32 {
    let q = project_with(dd, p);
    let res = f32(dd.misc.x);
    if (q.x < 0.0 || q.y < 0.0 || q.x >= 1.0 || q.y >= 1.0) {
        return 1.0;
    }
    let fx = q.x * res - 0.5;
    let fy = (1.0 - q.y) * res - 0.5;
    let x0 = floor(fx);
    let y0 = floor(fy);
    let tx = fx - x0;
    let ty = fy - y0;
    let lim = i32(dd.misc.x) - 1;
    let bias = dd.inv.w * dd.bias.x * dd.inv.z + 0.00002;
    var sum = 0.0;
    for (var j = 0; j < 2; j++) {
        for (var i = 0; i < 2; i++) {
            let c = vec2<i32>(clamp(i32(x0) + i, 0, lim), clamp(i32(y0) + j, 0, lim));
            let z = textureLoad(depth, c, la, 0);
            var lit = q.z <= z + bias;
            if (lb >= 0) {
                let zf = textureLoad(depth, c, lb, 0);
                lit = lit && !(zf > 0.0 && zf >= q.z);
            }
            let w = select(1.0 - tx, tx, i == 1) * select(1.0 - ty, ty, j == 1);
            sum += w * select(0.0, 1.0, lit);
        }
    }
    return sum;
}

// One dispatch per light direction (and chunk of its slabs): every texel looks up the layers of the
// slab it belongs to. `dir` is the uniform of the direction's first map with r.w = receiver slabs in
// this chunk, u.w = first of them and bias.w = index of the direction's first map in `slabs` (map
// `k + 1` is receiver slab `k`, map `k` the one before it).
@compute @workgroup_size(8, 8)
fn cs_atlas(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= dir.misc.y || gid.y >= dir.misc.z) {
        return;
    }
    let c = vec2<i32>(gid.xy);
    let p = textureLoad(postex, c, 0);
    if (p.w < 0.5) {
        return;
    }
    let pos = p.xyz;
    let n = textureLoad(nrmtex, c, 0).xyz;
    let ndl = dot(n, dir.d.xyz);
    let sky = dir.lo.w > 0.5;
    let w = select(1.0, max(ndl, 0.0), sky);
    // slab.z of a sun map: directions below the receiver's horizon count too.
    if (ndl <= 0.0 && (sky || dir.slab.z < 0.5)) {
        return;
    }
    var dd = dir;
    var la = 0;
    var lb = -1;
    if (dir.slab.w > 0.5) {
        let s = dir.slab.x - dot(pos, dir.d.xyz);
        let k = clamp(floor(s / dir.slab.y), 0.0, f32(dir.misc.w));
        let kc = k - dir.u.w;
        if (kc < 0.0 || kc >= dir.r.w) {
            return;
        }
        dd = slabs[u32(dir.bias.w + k + 1.0)];
        la = i32(2.0 * (kc + 1.0));
        lb = i32(2.0 * kc + 1.0);
    }
    let lit = lit_at(dd, la, lb, pos + n * (dir.inv.w * dir.bias.y));
    let i = gid.y * dir.misc.y + gid.x;
    var a = acc[i];
    if (sky) {
        a.y += w * lit;
        a.z += w;
    } else {
        // d.w: the sun term carries N·L of each direction.
        a.x += lit * select(1.0, max(ndl, 0.0), dir.d.w > 0.5);
    }
    acc[i] = a;
}
"#;

const FINISH: &str = r#"
struct FP {
    // width, rows, first atlas row of the window, atlas size
    a: vec4<u32>,
    // light direction, number of sun passes
    b: vec4<f32>,
    // sun filter, sky filter, encoding count, block lights baked (1/0)
    c: vec4<u32>,
    // sun term with N·L per direction (1/0)
    e: vec4<u32>,
};
@group(0) @binding(0) var<uniform> fp: FP;
@group(0) @binding(1) var postex: texture_2d<f32>;
@group(0) @binding(2) var nrmtex: texture_2d<f32>;
@group(0) @binding(3) var idtex: texture_2d<u32>;
@group(0) @binding(4) var<storage, read> acc: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read> encs: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> color: array<u32>;
@group(0) @binding(7) var<storage, read_write> smp: array<vec4<f32>>;
@group(0) @binding(8) var<storage, read> lmp: array<vec4<f32>>;

fn sun_of(i: u32) -> f32 {
    return acc[i].x / fp.b.w;
}

fn sky_of(i: u32) -> f32 {
    let a = acc[i];
    return select(1.0, a.y / a.z, a.z > 0.0);
}

fn to_u8(v: f32) -> u32 {
    return u32(clamp(v, 0.0, 1.0) * 255.0 + 0.5);
}

@compute @workgroup_size(8, 8)
fn cs_finish(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = fp.a.x;
    let h = fp.a.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let x = i32(gid.x);
    let y = i32(gid.y);
    let i = gid.y * w + gid.x;
    let pk = textureLoad(postex, vec2<i32>(x, y), 0);
    if (pk.w < 0.5) {
        color[i] = 0u;
        smp[i] = vec4<f32>(0.0);
        return;
    }
    let nk = textureLoad(nrmtex, vec2<i32>(x, y), 0).xyz;
    let fs = i32(fp.c.x);
    let fk = i32(fp.c.y);
    let r = max(fs, fk);
    var sun = sun_of(i);
    var sky = sky_of(i);
    if (r > 0) {
        var s_sum = 0.0;
        var s_n = 0.0;
        var k_sum = 0.0;
        var k_n = 0.0;
        for (var dy = -r; dy <= r; dy++) {
            for (var dx = -r; dx <= r; dx++) {
                let xx = x + dx;
                let yy = y + dy;
                let gy = i32(fp.a.z) + yy;
                if (xx < 0 || yy < 0 || xx >= i32(w) || yy >= i32(h) || gy < 0 || gy >= i32(fp.a.w)) {
                    continue;
                }
                let c = vec2<i32>(xx, yy);
                let pj = textureLoad(postex, c, 0);
                if (pj.w < 0.5) {
                    continue;
                }
                let nj = textureLoad(nrmtex, c, 0).xyz;
                let d = pj.xyz - pk.xyz;
                if (dot(nj, nk) < 0.9 || dot(d, d) > 4.0) {
                    continue;
                }
                let j = u32(yy) * w + u32(xx);
                if (abs(dx) <= fs && abs(dy) <= fs) {
                    s_sum += sun_of(j);
                    s_n += 1.0;
                }
                if (abs(dx) <= fk && abs(dy) <= fk) {
                    k_sum += sky_of(j);
                    k_n += 1.0;
                }
            }
        }
        if (s_n > 0.0) { sun = s_sum / s_n; }
        if (k_n > 0.0) { sky = k_sum / k_n; }
    }
    let ndl = select(dot(nk, fp.b.xyz), 1.0, fp.e.x != 0u);
    smp[i] = vec4<f32>(sun, ndl, sky, 1.0);
    let m = min(textureLoad(idtex, vec2<i32>(x, y), 0).x, fp.c.z - 1u);
    let e0 = encs[m * 4u];
    let e1 = encs[m * 4u + 1u];
    let e2 = encs[m * 4u + 2u];
    let e3 = encs[m * 4u + 3u];
    var rgb: vec3<f32>;
    if (e0.x < 0.5) {
        rgb = vec3<f32>(e0.y + e0.z * pow(max(sky, 1e-6), e1.y), e0.w + e1.x * pow(max(sun, 1e-6), e1.z), 0.0);
    } else {
        let dd = sun * max(ndl, 0.0);
        rgb = e0.yzw + e1.yzw * dd + e2.yzw * sky;
        if (fp.c.w != 0u) {
            rgb += e3.yzw * lmp[i].xyz;
        }
    }
    color[i] = to_u8(rgb.x) | (to_u8(rgb.y) << 8u) | (to_u8(rgb.z) << 16u) | (255u << 24u);
}
"#;

/// Block lights per atlas texel with one shadow ray each against a BVH of the occluders (same terms as
/// `bake::light_term` on the CPU).
const LIGHTS: &str = r#"
struct LP {
    // width, rows, first row of this dispatch, light count
    a: vec4<u32>,
    // grid origin, cell size
    b: vec4<f32>,
    // grid dims, offset of the cell starts in `lgt`
    c: vec4<u32>,
    // offset of the cell items in `lgt`, BVH node count, end row of this dispatch, 0
    d: vec4<u32>,
    // 0: the texels of a tile (columns e.z..e.w), first visit; 1: entries e.z..e.w of `list_in`, go on from the
    // progress in lmp.w. Ray budget per texel.
    e: vec4<u32>,
    // offsets in `lgt`: per material whether its encoding reads lamps, count (0: all do); sight masks, sight entries
    f: vec4<u32>,
    // sight grid: x and z of the first cell, cell size, height of the ray origins
    g: vec4<f32>,
    // sight grid: cells in x and z (0: none), targets, cells per side of a coarse one
    h: vec4<u32>,
};
@group(0) @binding(0) var<uniform> lp: LP;
@group(0) @binding(1) var postex: texture_2d<f32>;
@group(0) @binding(2) var nrmtex: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> lgt: array<u32>;
@group(0) @binding(4) var<storage, read> bvh: array<u32>;
@group(0) @binding(5) var<storage, read_write> lmp: array<vec4<f32>>;
// entries in `list_out`, rays traced
@group(0) @binding(6) var<storage, read_write> counters: array<atomic<u32>, 2>;
// texels that still have lights to go
@group(0) @binding(7) var<storage, read> list_in: array<u32>;
@group(0) @binding(8) var<storage, read_write> list_out: array<u32>;
@group(0) @binding(9) var idtex: texture_2d<u32>;
// BVH nodes visited by this thread in this job
var<private> rays: u32;

// Stops a texel for this job: its sum and where to go on (list entry, probe of a soft source, free probes so far).
fn park(i: u32, sum: vec3<f32>, entry: u32, probe: u32, mask: u32) {
    lmp[i] = vec4<f32>(sum, f32((entry * 16u + probe) * 512u + mask));
    list_out[atomicAdd(&counters[0], 1u)] = i;
    atomicAdd(&counters[1], rays);
}

fn lf(i: u32) -> f32 {
    return bitcast<f32>(lgt[i]);
}

fn bv3(i: u32) -> vec3<f32> {
    return vec3<f32>(bitcast<f32>(bvh[i]), bitcast<f32>(bvh[i + 1u]), bitcast<f32>(bvh[i + 2u]));
}

fn occluded(start: u32, o: vec3<f32>, d: vec3<f32>, t_max: f32) -> bool {
    if (lp.d.y == 0u) {
        return false;
    }
    let inv = 1.0 / select(d, vec3<f32>(1e-30), abs(d) < vec3<f32>(1e-30));
    let tri0 = lp.d.y * 8u;
    var stack: array<u32, 64>;
    var sp = 1u;
    stack[0] = start;
    while (sp > 0u) {
        sp -= 1u;
        rays++;
        let ni = stack[sp];
        let b = ni * 8u;
        let t0 = (bv3(b) - o) * inv;
        let t1 = (bv3(b + 4u) - o) * inv;
        let lo = min(t0, t1);
        let hi = max(t0, t1);
        let enter = max(max(lo.x, lo.y), max(lo.z, 0.0));
        let leave = min(min(hi.x, hi.y), min(hi.z, t_max));
        if (enter > leave) {
            continue;
        }
        let index = bvh[b + 3u];
        let count = bvh[b + 7u];
        if ((count & 0x80000000u) == 0u) {
            for (var k = 0u; k < count; k++) {
                let t = tri0 + (index + k) * 9u;
                let v0 = bv3(t);
                let e1 = bv3(t + 3u);
                let e2 = bv3(t + 6u);
                let p = cross(d, e2);
                let det = dot(e1, p);
                if (abs(det) < 1e-12) {
                    continue;
                }
                let id = 1.0 / det;
                let s = o - v0;
                let u = dot(s, p) * id;
                if (u < 0.0 || u > 1.0) {
                    continue;
                }
                let q = cross(s, e1);
                let v = dot(d, q) * id;
                if (v < 0.0 || u + v > 1.0) {
                    continue;
                }
                let tt = dot(e2, q) * id;
                if (tt > 0.0 && tt < t_max) {
                    return true;
                }
            }
        } else if (sp + 2u <= 64u) {
            let axis = count & 3u;
            var near = ni + 1u;
            var far = index;
            if (d[axis] < 0.0) {
                near = index;
                far = ni + 1u;
            }
            stack[sp] = far;
            stack[sp + 1u] = near;
            sp += 2u;
        }
    }
    return false;
}

// Spot or ball light at a point (`DoLightSpot`): falloff 1 - d²/r², N·L, cone; `l` points to the light.
fn light_at(l: vec3<f32>, d2: f32, r: f32, n: vec3<f32>, ldir: vec3<f32>, co: f32, ci: f32) -> f32 {
    let ndl = dot(n, l);
    if (ndl <= 0.0) {
        return 0.0;
    }
    var cone = 1.0;
    if (co > -1.5) {
        cone = clamp((-dot(l, ldir) - co) / max(ci - co, 1e-4), 0.0, 1.0);
    }
    return max((1.0 - d2 / (r * r)) * ndl * cone, 0.0);
}

// Where the mask of a ray origin's cell and the entries of its coarse cell start in `lgt` (`sight::SightGrid`), 0: it
// has none.
fn sight_cell(o: vec3<f32>) -> vec2<u32> {
    if (lp.h.x == 0u || abs(o.y - lp.g.w) > SIGHT_LAYER) {
        return vec2<u32>(0u);
    }
    let f = floor((o.xz - lp.g.xy) / lp.g.z);
    if (any(f < vec2<f32>(0.0)) || any(f >= vec2<f32>(lp.h.xy))) {
        return vec2<u32>(0u);
    }
    let c = vec2<u32>(f);
    let k = c / lp.h.w;
    return vec2<u32>(
        lp.f.z + (c.y * lp.h.x + c.x) * ((lp.h.z + 31u) / 32u),
        lp.f.w + (k.y * ((lp.h.x + lp.h.w - 1u) / lp.h.w) + k.x) * lp.h.z,
    );
}

// BVH node a ray to target `q` of the lamp with this slot (its first target + 1, 0: none) starts at, or SIGHT_CLEAR.
fn entry_to(cell: vec2<u32>, slot: u32, q: u32) -> u32 {
    if (cell.x == 0u || slot == 0u) {
        return 0u;
    }
    let t = slot - 1u + q;
    if (((lgt[cell.x + t / 32u] >> (t % 32u)) & 1u) != 0u) {
        return SIGHT_CLEAR;
    }
    return lgt[cell.y + t];
}

@compute @workgroup_size(8, 8)
fn cs_lights(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) ng: vec3<u32>) {
    let w = lp.a.x;
    var x = gid.x + lp.e.z;
    var y = gid.y + lp.a.z;
    var i = 0u;
    // lmp.w of a parked texel: see `park`
    var sum = vec3<f32>(0.0);
    var done = 0u;
    var probe0 = 0u;
    var mask0 = 0u;
    if (lp.e.x == 0u) {
        if (x >= min(w, lp.e.w) || y >= min(lp.a.y, lp.d.z)) {
            return;
        }
        i = y * w + x;
    } else {
        let e = lp.e.z + gid.y * ng.x * 8u + gid.x;
        if (e >= lp.e.w) {
            return;
        }
        i = list_in[e];
        x = i % w;
        y = i / w;
        let prev = lmp[i];
        sum = prev.xyz;
        let st = u32(prev.w);
        done = st / 8192u;
        probe0 = st / 512u % 16u;
        mask0 = st % 512u;
    }
    let c = vec2<i32>(i32(x), i32(y));
    let pk = textureLoad(postex, c, 0);
    if (pk.w < 0.5 || (lp.f.y != 0u && lgt[lp.f.x + min(textureLoad(idtex, c, 0).x, lp.f.y - 1u)] == 0u)) {
        lmp[i] = vec4<f32>(0.0);
        return;
    }
    rays = 0u;
    let pos = pk.xyz;
    let n = textureLoad(nrmtex, c, 0).xyz;
    let o = pos + n * 0.03;
    let sight = sight_cell(o);
    let g = floor((pos - lp.b.xyz) / lp.b.w);
    let dims = vec3<f32>(lp.c.xyz);
    if (all(g >= vec3<f32>(0.0)) && all(g < dims)) {
        let cell = (u32(g.z) * lp.c.y + u32(g.y)) * lp.c.x + u32(g.x);
        let first = lgt[lp.c.w + cell];
        let last = lgt[lp.c.w + cell + 1u];
        for (var k = first + done; k < last; k++) {
            // a parked soft source goes on at its probe
            var probe = 0u;
            var mask = 0u;
            if (k == first + done) {
                probe = probe0;
                mask = mask0;
            }
            // light index, above it its first target in the sight grid + 1
            let item = lgt[lp.d.x + k];
            let li = (item & 0xffffffu) * 16u;
            let slot = item >> 24u;
            let lpos0 = vec3<f32>(lf(li), lf(li + 1u), lf(li + 2u));
            let r = lf(li + 3u);
            let ldir = vec3<f32>(lf(li + 4u), lf(li + 5u), lf(li + 6u));
            let co = lf(li + 7u);
            let col = vec3<f32>(lf(li + 8u), lf(li + 9u), lf(li + 10u));
            let ci = lf(li + 11u);
            // source half extent, tangent; grid of SPOT_GRID² positions (1 without a source)
            let src = lf(li + 12u);
            let t = vec3<f32>(lf(li + 13u), lf(li + 14u), lf(li + 15u));
            let b = cross(ldir, t);
            if (src <= 0.01 || co <= -1.5) {
                let to = lpos0 - pos;
                let d2 = dot(to, to);
                if (d2 >= r * r || d2 < 1e-8) {
                    continue;
                }
                let dist = sqrt(d2);
                let l = to / dist;
                let a = light_at(l, d2, r, n, ldir, co, ci);
                if (a <= 0.0) {
                    continue;
                }
                let entry = entry_to(sight, slot, 0u);
                if (entry == SIGHT_CLEAR) {
                    sum += col * a;
                    continue;
                }
                if (rays >= lp.e.y) {
                    park(i, sum, k - first, 0u, 0u);
                    return;
                }
                if (!occluded(entry, o, (lpos0 - o) / dist, max(dist - 0.05, 0.0))) {
                    sum += col * a;
                }
                continue;
            }
            // Soft source: SPOT_GRID² positions. Shadow rays go to a 3x3 subset of them (corners, edge centres,
            // centre); every other position takes the bilinear mix of its four neighbours in that subset. So the
            // light is sum over q of vis[q] * wq[q], wq[q] = sum over positions of light * bilinear weight of q.
            let ng = SPOT_GRID;
            let step = 2.0 * src / f32(ng - 1u);
            let h = f32(ng / 2u);
            let m = f32(ng - 1u) * 0.5;
            var wq: array<f32, 9>;
            var tot = 0.0;
            for (var s = 0u; s < ng * ng; s++) {
                let gx = f32(s % ng);
                let gy = f32(s / ng);
                let to = lpos0 + t * ((gx - h) * step) + b * ((gy - h) * step) - pos;
                let d2 = dot(to, to);
                if (d2 >= r * r || d2 < 1e-8) {
                    continue;
                }
                let a = light_at(to * inverseSqrt(d2), d2, r, n, ldir, co, ci);
                if (a <= 0.0) {
                    continue;
                }
                let fx = gx / m;
                let fy = gy / m;
                let cx = min(u32(fx), 1u);
                let cy = min(u32(fy), 1u);
                let ux = fx - f32(cx);
                let uy = fy - f32(cy);
                let kq = cy * 3u + cx;
                wq[kq] += a * (1.0 - ux) * (1.0 - uy);
                wq[kq + 1u] += a * ux * (1.0 - uy);
                wq[kq + 3u] += a * (1.0 - ux) * uy;
                wq[kq + 4u] += a * ux * uy;
                tot += a;
            }
            if (tot <= 0.0) {
                continue;
            }
            // Corners and centre first; when they agree the whole source counts as (un)occluded. `mask` holds the
            // free probes, so a texel parked between two probes goes on where it stopped.
            var lit = 0.0;
            for (var j = probe; j <= 9u; j++) {
                if (j == 5u) {
                    let free = countOneBits(mask);
                    if (free == 0u || free == 5u) {
                        lit = f32(free) / 5.0 * tot;
                        break;
                    }
                }
                if (j == 9u) {
                    for (var q = 0u; q < 9u; q++) {
                        if ((mask & (1u << q)) != 0u) {
                            lit += wq[q];
                        }
                    }
                    break;
                }
                let q = (array<u32, 9>(0u, 2u, 6u, 8u, 4u, 1u, 3u, 5u, 7u))[j];
                let entry = entry_to(sight, slot, q);
                if (entry == SIGHT_CLEAR) {
                    mask |= 1u << q;
                    continue;
                }
                if (rays >= lp.e.y) {
                    park(i, sum, k - first, j, mask);
                    return;
                }
                let qp = lpos0 + t * ((f32(q % 3u) - 1.0) * m * step) + b * ((f32(q / 3u) - 1.0) * m * step);
                let qd = length(qp - o);
                if (qd > 1e-4 && !occluded(entry, o, (qp - o) / qd, max(qd - 0.05, 0.0))) {
                    mask |= 1u << q;
                }
            }
            sum += col * (lit / f32(ng * ng));
        }
    }
    lmp[i] = vec4<f32>(sum, 0.0);
    atomicAdd(&counters[1], rays);
}
"#;

const DILATE: &str = r#"
struct DP {
    // width, rows, first atlas row of the window, atlas size
    a: vec4<u32>,
    // cell columns, packed colour of cells nothing was baked into
    b: vec4<u32>,
};
@group(0) @binding(0) var<uniform> dp: DP;
@group(0) @binding(1) var<storage, read> cin: array<u32>;
@group(0) @binding(2) var<storage, read_write> cout: array<u32>;
@group(0) @binding(3) var<storage, read> col_of: array<u32>;
@group(0) @binding(4) var<storage, read> row_of: array<u32>;

fn cell_at(x: i32, y: i32) -> u32 {
    return row_of[u32(i32(dp.a.z) + y)] * dp.b.x + col_of[u32(x)];
}

@compute @workgroup_size(8, 8)
fn cs_dilate(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = dp.a.x;
    let h = dp.a.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let x = i32(gid.x);
    let y = i32(gid.y);
    let i = gid.y * w + gid.x;
    let c = cin[i];
    if ((c >> 24u) != 0u) {
        cout[i] = c;
        return;
    }
    let mine = cell_at(x, y);
    var near = false;
    var sum = vec3<u32>(0u);
    var n = 0u;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            if (dx == 0 && dy == 0) {
                continue;
            }
            let xx = x + dx;
            let yy = y + dy;
            let gy = i32(dp.a.z) + yy;
            if (xx < 0 || yy < 0 || xx >= i32(w) || yy >= i32(h) || gy < 0 || gy >= i32(dp.a.w)) {
                continue;
            }
            let v = cin[u32(yy) * w + u32(xx)];
            if ((v >> 24u) == 0u || cell_at(xx, yy) != mine) {
                continue;
            }
            if (dx == 0 || dy == 0) {
                near = true;
            }
            sum += vec3<u32>(v & 255u, (v >> 8u) & 255u, (v >> 16u) & 255u);
            n += 1u;
        }
    }
    if (near) {
        let a = sum / n;
        cout[i] = a.x | (a.y << 8u) | (a.z << 16u) | (255u << 24u);
    } else {
        cout[i] = 0u;
    }
}

@compute @workgroup_size(8, 8)
fn cs_finalize(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= dp.a.x || gid.y >= dp.a.y) {
        return;
    }
    let i = gid.y * dp.a.x + gid.x;
    let c = cin[i];
    cout[i] = select(dp.b.y, c, (c >> 24u) != 0u);
}

@compute @workgroup_size(8, 8)
fn cs_mip(@builtin(global_invocation_id) gid: vec3<u32>) {
    let hw = dp.a.x / 2u;
    let hh = dp.a.y / 2u;
    if (gid.x >= hw || gid.y >= hh) {
        return;
    }
    var s = vec4<u32>(0u);
    for (var k = 0u; k < 4u; k++) {
        let v = cin[(gid.y * 2u + (k >> 1u)) * dp.a.x + gid.x * 2u + (k & 1u)];
        s += vec4<u32>(v & 255u, (v >> 8u) & 255u, (v >> 16u) & 255u, v >> 24u);
    }
    let a = (s + vec4<u32>(2u)) / 4u;
    cout[gid.y * hw + gid.x] = a.x | (a.y << 8u) | (a.z << 16u) | (a.w << 24u);
}
"#;

const DUMP: &str = r#"
@group(0) @binding(0) var<uniform> du: vec4<u32>;
@group(0) @binding(1) var postex: texture_2d<f32>;
@group(0) @binding(2) var nrmtex: texture_2d<f32>;
@group(0) @binding(3) var idtex: texture_2d<u32>;
@group(0) @binding(4) var<storage, read_write> dpos: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> dnrm: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> dids: array<vec2<u32>>;

@compute @workgroup_size(8, 8)
fn cs_dump(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= du.x || gid.y >= du.y) {
        return;
    }
    let c = vec2<i32>(gid.xy);
    let i = gid.y * du.x + gid.x;
    dpos[i] = textureLoad(postex, c, 0);
    dnrm[i] = textureLoad(nrmtex, c, 0);
    dids[i] = textureLoad(idtex, c, 0).xy;
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct InstData {
    m: [[f32; 4]; 3],
    mi: [u32; 4],
    n: [[f32; 4]; 3],
    cell: [f32; 4],
    px: [f32; 4],
    ids: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FinishParams {
    a: [u32; 4],
    b: [f32; 4],
    c: [u32; 4],
    e: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DilateParams {
    a: [u32; 4],
    b: [u32; 4],
}

pub(crate) struct AtlasPipes {
    expand: wgpu::ComputePipeline,
    bgl_expand: wgpu::BindGroupLayout,
    reduce: wgpu::ComputePipeline,
    bgl_reduce: wgpu::BindGroupLayout,
    raster: wgpu::RenderPipeline,
    raster_ids: wgpu::RenderPipeline,
    bgl_raster: wgpu::BindGroupLayout,
    vis: wgpu::ComputePipeline,
    bgl_vis: wgpu::BindGroupLayout,
    finish: wgpu::ComputePipeline,
    bgl_finish: wgpu::BindGroupLayout,
    lights: wgpu::ComputePipeline,
    bgl_lights: wgpu::BindGroupLayout,
    dilate: wgpu::ComputePipeline,
    finalize: wgpu::ComputePipeline,
    mip: wgpu::ComputePipeline,
    bgl_dilate: wgpu::BindGroupLayout,
    dump: wgpu::ComputePipeline,
    bgl_dump: wgpu::BindGroupLayout,
    boxes: wgpu::ComputePipeline,
    bgl_boxes: wgpu::BindGroupLayout,
    cull: wgpu::ComputePipeline,
    bgl_cull: wgpu::BindGroupLayout,
    shadow_culled: wgpu::RenderPipeline,
    shadow_culled_far: wgpu::RenderPipeline,
    shadow_culled_front: wgpu::RenderPipeline,
    shadow_culled_front_far: wgpu::RenderPipeline,
    bgl_list: wgpu::BindGroupLayout,
}

fn buf_entry(binding: u32, vis: wgpu::ShaderStages, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uni_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn tex_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}

const FLOAT: wgpu::TextureSampleType = wgpu::TextureSampleType::Float { filterable: false };

impl AtlasPipes {
    pub(crate) fn new(g: &GpuBaker) -> Result<AtlasPipes, String> {
        let dev = &g.device;
        let cs = wgpu::ShaderStages::COMPUTE;
        let bgl = |label: &str, entries: &[wgpu::BindGroupLayoutEntry]| {
            dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let module = |label: &str, src: String| {
            dev.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(src.into()) })
        };
        let compute = |label: &str, m: &wgpu::ShaderModule, entry: &str, layouts: &[&wgpu::BindGroupLayout]| {
            let layouts: Vec<Option<&wgpu::BindGroupLayout>> = layouts.iter().map(|l| Some(*l)).collect();
            let layout = dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &layouts,
                immediate_size: 0,
            });
            dev.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                module: m,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        let bgl_expand = bgl(
            "lm-expand",
            &[
                uni_entry(0, cs),
                buf_entry(1, cs, true),
                buf_entry(2, cs, true),
                buf_entry(3, cs, true),
                buf_entry(4, cs, false),
                buf_entry(5, cs, false),
            ],
        );
        let m = module("lm-expand", format!("{TYPES}{INST_FNS}{EXPAND}"));
        let expand = compute("lm-expand", &m, "cs_expand", &[&bgl_expand]);

        let bgl_reduce = bgl("lm-reduce", &[uni_entry(0, cs), tex_entry(1, FLOAT), buf_entry(2, cs, false)]);
        let m = module("lm-reduce", format!("{REDUCE_FNS}{REDUCE}"));
        let reduce = compute("lm-reduce", &m, "cs_reduce", &[&bgl_reduce]);

        let vs = wgpu::ShaderStages::VERTEX;
        let bgl_raster = bgl(
            "lm-raster",
            &[
                uni_entry(0, vs | wgpu::ShaderStages::FRAGMENT),
                buf_entry(1, vs, true),
                buf_entry(2, vs, true),
                buf_entry(3, vs, true),
                uni_entry(4, vs),
            ],
        );
        let m = module("lm-raster", format!("{TYPES}{INST_FNS}{RASTER}"));
        let raster_layout = dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lm-raster"),
            bind_group_layouts: &[Some(&bgl_raster)],
            immediate_size: 0,
        });
        let target = |format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL });
        // The fragment stage reads the instance cell from a flat varying, so no buffers are needed there.
        let raster_pipe = |fs: &str, targets: &[Option<wgpu::ColorTargetState>]| {
            dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("lm-raster"),
                layout: Some(&raster_layout),
                vertex: wgpu::VertexState { module: &m, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &m,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets,
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let raster = raster_pipe("fs", &[target(wgpu::TextureFormat::Rgba32Float), target(wgpu::TextureFormat::Rgba16Float)]);
        let raster_ids = raster_pipe("fs_ids", &[target(wgpu::TextureFormat::Rg32Uint)]);

        let bgl_vis = bgl(
            "lm-vis",
            &[
                tex_entry(0, FLOAT),
                buf_entry(1, cs, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: cs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                tex_entry(3, FLOAT),
                buf_entry(4, cs, true),
            ],
        );
        let m = module("lm-vis", format!("{}{VIS_TAIL}", crate::gpu::COMMON));
        let vis = compute("lm-vis", &m, "cs_atlas", &[&g.bgl0, &bgl_vis]);

        let bgl_finish = bgl(
            "lm-finish",
            &[
                uni_entry(0, cs),
                tex_entry(1, FLOAT),
                tex_entry(2, FLOAT),
                tex_entry(3, wgpu::TextureSampleType::Uint),
                buf_entry(4, cs, true),
                buf_entry(5, cs, true),
                buf_entry(6, cs, false),
                buf_entry(7, cs, false),
                buf_entry(8, cs, true),
            ],
        );
        let m = module("lm-finish", FINISH.to_string());
        let finish = compute("lm-finish", &m, "cs_finish", &[&bgl_finish]);
        let bgl_lights = bgl(
            "lm-lights",
            &[
                uni_entry(0, cs),
                tex_entry(1, FLOAT),
                tex_entry(2, FLOAT),
                buf_entry(3, cs, true),
                buf_entry(4, cs, true),
                buf_entry(5, cs, false),
                buf_entry(6, cs, false),
                buf_entry(7, cs, true),
                buf_entry(8, cs, false),
                tex_entry(9, wgpu::TextureSampleType::Uint),
            ],
        );
        let consts = format!("const SPOT_GRID: u32 = {}u;\nconst SIGHT_LAYER: f32 = {:?};\nconst SIGHT_CLEAR: u32 = {}u;\n", crate::bake::SPOT_GRID, crate::sight::LAYER, crate::sight::CLEAR);
        let m = module("lm-lights", consts + LIGHTS);
        let lights = compute("lm-lights", &m, "cs_lights", &[&bgl_lights]);

        let bgl_dilate = bgl(
            "lm-dilate",
            &[uni_entry(0, cs), buf_entry(1, cs, true), buf_entry(2, cs, false), buf_entry(3, cs, true), buf_entry(4, cs, true)],
        );
        let m = module("lm-dilate", DILATE.to_string());
        let dilate = compute("lm-dilate", &m, "cs_dilate", &[&bgl_dilate]);
        let finalize = compute("lm-finalize", &m, "cs_finalize", &[&bgl_dilate]);
        let mip = compute("lm-mip", &m, "cs_mip", &[&bgl_dilate]);

        let bgl_dump = bgl(
            "lm-dump",
            &[
                uni_entry(0, cs),
                tex_entry(1, FLOAT),
                tex_entry(2, FLOAT),
                tex_entry(3, wgpu::TextureSampleType::Uint),
                buf_entry(4, cs, false),
                buf_entry(5, cs, false),
                buf_entry(6, cs, false),
            ],
        );
        let m = module("lm-dump", DUMP.to_string());
        let dump = compute("lm-dump", &m, "cs_dump", &[&bgl_dump]);

        let bgl_boxes = bgl("lm-boxes", &[uni_entry(0, cs), buf_entry(1, cs, true), buf_entry(2, cs, false)]);
        let m = module("lm-boxes", BOXES.to_string());
        let boxes = compute("lm-boxes", &m, "cs_boxes", &[&bgl_boxes]);

        let bgl_cull = bgl(
            "lm-cull",
            &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: cs,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                    count: None,
                },
                buf_entry(1, cs, true),
                buf_entry(2, cs, true),
                buf_entry(3, cs, false),
                buf_entry(4, cs, false),
            ],
        );
        let m = module("lm-cull", format!("{DIR_STRUCT}{CULL}"));
        let cull = compute("lm-cull", &m, "cs_cull", &[&bgl_cull]);

        let bgl_list = bgl(
            "lm-list",
            &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: vs,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: true,
                    min_binding_size: None,
                },
                count: None,
            }],
        );
        let m = module("lm-shadow-culled", format!("{}{CULL_VS}", crate::gpu::COMMON));
        let layout = dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lm-shadow-culled"),
            bind_group_layouts: &[Some(&g.bgl0), Some(&bgl_list)],
            immediate_size: 0,
        });
        let culled = |compare, cull| {
            dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("lm-shadow-culled"),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &m, entry_point: Some("vs_cull"), compilation_options: Default::default(), buffers: &[] },
                fragment: None,
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode: cull, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(compare),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let shadow_culled = culled(wgpu::CompareFunction::Less, None);
        let shadow_culled_far = culled(wgpu::CompareFunction::Greater, None);
        let shadow_culled_front = culled(wgpu::CompareFunction::Less, Some(wgpu::Face::Front));
        let shadow_culled_front_far = culled(wgpu::CompareFunction::Greater, Some(wgpu::Face::Front));

        Ok(AtlasPipes {
            boxes,
            bgl_boxes,
            cull,
            bgl_cull,
            shadow_culled,
            shadow_culled_far,
            shadow_culled_front,
            shadow_culled_front_far,
            bgl_list,
            expand,
            bgl_expand,
            reduce,
            bgl_reduce,
            raster,
            raster_ids,
            bgl_raster,
            vis,
            bgl_vis,
            finish,
            bgl_finish,
            lights,
            bgl_lights,
            dilate,
            finalize,
            mip,
            bgl_dilate,
            dump,
            bgl_dump,
        })
    }
}

pub(crate) struct Receiver {
    pub inst: usize,
    pub rect: [f32; 4],
    pub tiles: u32,
    /// The UV set maps several surfaces to the same texels; these receivers come first.
    pub shared: bool,
}

pub(crate) struct AtlasJob<'a> {
    pub scene: &'a RenderScene,
    /// Lightmap UV set per scene mesh (empty for meshes that are no receivers).
    pub mesh_uv: &'a [Vec<[f32; 2]>],
    pub occluders: &'a [usize],
    /// The first this many occluders also hide sky; the rest cast sun shadows only.
    pub sky_occluders: usize,
    pub receivers: &'a [Receiver],
    pub size: u32,
    pub grid: (u32, u32),
    pub req: &'a GpuRequest,
    /// Smoothing radius over sun and sky visibility.
    pub filters: (u32, u32),
    /// Encoding per scene material (index = material), then `default`.
    pub encodings: &'a [Encoding],
    pub default: &'a Encoding,
    pub want_features: bool,
    pub profile: bool,
    /// Texture and buffer memory a strip may use.
    pub budget: u64,
    /// Block lights (deduplicated) and the BVH of their shadow casters; empty = no light pass.
    pub lights: &'a [crate::bake::BakeLight],
    pub light_bvh: Option<&'a crate::bvh::Bvh>,
    /// Where rays from the flat ground to the large lamps start, if they are needed at all.
    pub sight: Option<&'a crate::sight::SightGrid>,
    /// Leave out the lamps for materials whose encoding reads none.
    pub lamp_shortcuts: bool,
}

/// Per-texel terms for the diagnostics of the CLI (`Features`).
pub(crate) struct AtlasFeatures {
    pub lights: Vec<[f32; 3]>,
    pub index: Vec<u32>,
    pub samples: Vec<[f32; 3]>,
    pub material: Vec<u32>,
    pub mesh: Vec<u32>,
    pub points: Vec<([f32; 3], [f32; 3])>,
}

pub(crate) struct AtlasResult {
    pub pixels: Vec<u8>,
    pub mip: Vec<u8>,
    pub texels: usize,
    pub features: Option<AtlasFeatures>,
    pub stages: Vec<(&'static str, Duration)>,
    pub strips: u32,
    /// GPU submissions of the block light pass.
    pub light_tiles: u32,
}

struct Stages<'a> {
    dev: &'a wgpu::Device,
    list: Vec<(&'static str, Duration)>,
    t: Instant,
    profile: bool,
}

impl Stages<'_> {
    fn mark(&mut self, name: &'static str) {
        if self.profile {
            let _ = self.dev.poll(wgpu::PollType::wait_indefinitely());
        }
        let d = self.t.elapsed();
        self.t = Instant::now();
        match self.list.iter_mut().find(|(n, _)| *n == name) {
            Some(e) => e.1 += d,
            None => self.list.push((name, d)),
        }
    }
}

/// Slab maps of a sky direction: windows of one range length along the light direction, starting
/// one window before the nearest receiver (map `i` covers receiver slab `i - 1`; the last entry
/// belongs to the farthest receivers). A receiver is occluded within the range exactly when the
/// nearest hit of its own slab lies above it or the farthest hit of the slab before is less than
/// one range above it. `range <= 0`: one window for the whole scene.
fn sky_slabs(base: &DirUniform, range: f32, rec_lo: [f32; 3], rec_hi: [f32; 3], occ_lo: [f32; 3], occ_hi: [f32; 3]) -> Vec<DirUniform> {
    let d = [base.d[0], base.d[1], base.d[2]];
    let top = base.lo[2];
    let (d0r, d1r) = box_range(rec_lo, rec_hi, d);
    let (t_min, t_max) = (top - d1r, top - d0r);
    let range = if range > 0.0 {
        range
    } else {
        let (d0, d1) = box_range(occ_lo, occ_hi, d);
        (d1.max(d1r) - d0.min(d0r)).max(1.0) + 1.0
    };
    let n = (((t_max - t_min) / range).ceil() as u32).clamp(1, MAX_SLABS as u32 - 6);
    (0..=n)
        .map(|i| {
            let t0 = t_min + (i as f32 - 1.0) * range;
            let mut u = *base;
            u.lo[2] = top - t0;
            u.inv[2] = 1.0 / range;
            u.slab = [top - t_min, range, 0.0, 1.0];
            u.misc[3] = n - 1;
            u
        })
        .collect()
}

fn dec(u: u32) -> f32 {
    if u & 0x8000_0000 != 0 { f32::from_bits(u & 0x7fff_ffff) } else { f32::from_bits(!u) }
}

fn pack_encoding(e: &Encoding) -> [[f32; 4]; 4] {
    match e {
        Encoding::AmbDirOcc { r, g } => [[0.0, r[0], r[1], g[0]], [g[1], r[2], g[2], 0.0], [0.0; 4], [0.0; 4]],
        Encoding::Rgb { bias, sun, sky, light } => [
            [1.0, bias[0], bias[1], bias[2]],
            [0.0, sun[0], sun[1], sun[2]],
            [0.0, sky[0], sky[1], sky[2]],
            [0.0, light[0], light[1], light[2]],
        ],
    }
}

fn to_u8(v: f32) -> u32 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32
}

/// Colour of atlas cells nothing was baked into: open sky, not black.
fn open_colour(e: &Encoding) -> u32 {
    let open = match e {
        Encoding::AmbDirOcc { r, g } => [r[0] + r[1], g[0] + g[1], 0.0],
        Encoding::Rgb { bias, sun, sky, .. } => [0, 1, 2].map(|c| bias[c] + 0.5 * sun[c] + sky[c]),
    };
    to_u8(open[0]) | (to_u8(open[1]) << 8) | (to_u8(open[2]) << 16) | (255 << 24)
}

fn rows_of(m: &[[f32; 4]; 4]) -> [[f32; 4]; 3] {
    [0, 1, 2].map(|r| [m[0][r], m[1][r], m[2][r], m[3][r]])
}

fn mirrored(m: &[[f32; 4]; 4]) -> bool {
    use crate::bvh::{cross, dot};
    let col = |k: usize| [m[k][0], m[k][1], m[k][2]];
    dot(col(0), cross(col(1), col(2))) < 0.0
}

impl GpuBaker {
    fn read_back(&self, src: &wgpu::Buffer, offset: u64, bytes: u64) -> Result<Vec<u8>, String> {
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lm-small-readback"),
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(src, offset, &staging, 0, bytes);
        self.queue.submit(Some(enc.finish()));
        map_all(&self.device, &[&staging])?;
        let v = staging.slice(..).get_mapped_range().map_err(|e| format!("Readback: {e}"))?.to_vec();
        staging.unmap();
        Ok(v)
    }

    pub(crate) fn bake_atlas(&self, job: &AtlasJob) -> Result<AtlasResult, String> {
        let pipes = self.atlas.get_or_init(|| AtlasPipes::new(self)).as_ref().map_err(|e| e.clone())?;
        let dev = &self.device;
        let size = job.size;
        let mut stages = Stages { dev, list: Vec::new(), t: Instant::now(), profile: job.profile };
        // Longest light tile and the number of tiles.
        let mut light_tiles = (Duration::ZERO, 0u32);
        let scene = job.scene;

        // Scene -> flat buffers: one vertex/index pool for every mesh that is drawn or receives light.
        let mut used = vec![false; scene.meshes.len()];
        for &i in job.occluders {
            used[scene.instances[i].mesh as usize] = true;
        }
        for r in job.receivers {
            used[scene.instances[r.inst].mesh as usize] = true;
        }
        let list: Vec<usize> = (0..used.len()).filter(|&m| used[m]).collect();
        let (mut vbase, mut ibase) = (vec![0u32; used.len()], vec![0u32; used.len()]);
        let (mut nv, mut ni) = (0usize, 0usize);
        for &m in &list {
            vbase[m] = nv as u32;
            ibase[m] = ni as u32;
            nv += scene.meshes[m].vertices.len();
            ni += scene.meshes[m].indices.len();
        }
        if (nv * 32).max(ni * 4) as u64 > self.max_storage {
            return Err("scene does not fit in a storage buffer".into());
        }
        let mut verts = vec![0f32; nv * 8];
        let mut idx = vec![0u32; ni];
        {
            let mut vrest = verts.as_mut_slice();
            let mut irest = idx.as_mut_slice();
            let mut parts = Vec::with_capacity(list.len());
            for &m in &list {
                let (a, b) = vrest.split_at_mut(scene.meshes[m].vertices.len() * 8);
                let (c, d) = irest.split_at_mut(scene.meshes[m].indices.len());
                parts.push((m, a, c));
                vrest = b;
                irest = d;
            }
            parts.par_iter_mut().for_each(|(m, vout, iout)| {
                let mesh = &scene.meshes[*m];
                let uv = &job.mesh_uv[*m];
                for (k, v) in mesh.vertices.iter().enumerate() {
                    let o = &mut vout[k * 8..k * 8 + 8];
                    o[..3].copy_from_slice(&v.position);
                    o[3..6].copy_from_slice(&v.normal);
                    if let Some(u) = uv.get(k) {
                        o[6..8].copy_from_slice(u);
                    }
                }
                iout.copy_from_slice(&mesh.indices);
            });
        }

        let mut occ_data = Vec::with_capacity(job.occluders.len());
        let mut occ_tris = 0u32;
        let mut sky_tris = 0u32;
        for (k, &i) in job.occluders.iter().enumerate() {
            if k == job.sky_occluders {
                // Sun-only casters start in a cluster of their own; the gap stays degenerate.
                occ_tris = occ_tris.next_multiple_of(CLUSTER);
                sky_tris = occ_tris;
            }
            let inst = &scene.instances[i];
            let mesh = &scene.meshes[inst.mesh as usize];
            let nt = (mesh.indices.len() / 3) as u32;
            if nt == 0 {
                continue;
            }
            occ_data.push(InstData {
                m: rows_of(&inst.transform),
                mi: [vbase[inst.mesh as usize], ibase[inst.mesh as usize], mesh.vertices.len() as u32, mirrored(&inst.transform) as u32],
                n: [[0.0; 4]; 3],
                cell: [0.0; 4],
                px: [0.0; 4],
                ids: [inst.material, inst.mesh, occ_tris, nt],
            });
            occ_tris += nt;
        }
        if job.sky_occluders >= job.occluders.len() {
            sky_tris = occ_tris;
        }
        let s = size as f32;
        let mut rec_data = Vec::with_capacity(job.receivers.len());
        let mut rec_tris = 0u32;
        let mut shared_tris = 0u32;
        for r in job.receivers {
            let inst = &scene.instances[r.inst];
            let mesh = &scene.meshes[inst.mesh as usize];
            let nt = (mesh.indices.len() / 3) as u32;
            if nt == 0 {
                continue;
            }
            let rect = r.rect;
            let x0 = (rect[2] * s - 1.0).max(0.0) as usize;
            let y0 = (rect[3] * s - 1.0).max(0.0) as usize;
            let x1 = (((rect[2] + rect[0] * r.tiles as f32) * s + 1.0).ceil() as usize).min(size as usize);
            let y1 = (((rect[3] + rect[1]) * s + 1.0).ceil() as usize).min(size as usize);
            let nm = normal_matrix(&inst.transform);
            rec_data.push(InstData {
                m: rows_of(&inst.transform),
                mi: [vbase[inst.mesh as usize], ibase[inst.mesh as usize], mesh.vertices.len() as u32, 0],
                n: nm.map(|v| [v[0], v[1], v[2], 0.0]),
                cell: [x0 as f32, y0 as f32, x1 as f32, y1 as f32],
                px: [rect[0] * s, rect[2] * s, rect[1] * s, rect[3] * s],
                ids: [inst.material, inst.mesh, rec_tris, nt],
            });
            rec_tris += nt;
            if r.shared {
                shared_tris = rec_tris;
            }
        }
        stages.mark("Data");
        if rec_tris == 0 {
            return Err("no receivers".into());
        }

        let init = |label: &str, data: &[u8], usage: wgpu::BufferUsages| {
            let data = if data.is_empty() { &[0u8; 16][..] } else { data };
            dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: data, usage })
        };
        let st = wgpu::BufferUsages::STORAGE;
        let verts_buf = init("lm-verts", bytemuck::cast_slice(&verts), st);
        let idx_buf = init("lm-idx", bytemuck::cast_slice(&idx), st);
        drop((verts, idx));
        let occ_buf = init("lm-occ-inst", bytemuck::cast_slice(&occ_data), st);
        let rec_buf = init("lm-rec-inst", bytemuck::cast_slice(&rec_data), st);
        let n_clusters = occ_tris.div_ceil(CLUSTER);
        let sky_clusters = sky_tris.div_ceil(CLUSTER);
        let tri_bytes = (n_clusters as u64 * CLUSTER as u64 * 36).max(36);
        if tri_bytes > self.max_storage {
            return Err(format!("{occ_tris} triangles do not fit in a storage buffer"));
        }
        let tri_buf = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lm-occ-tris"),
            size: tri_bytes,
            usage: st,
            mapped_at_creation: false,
        });
        let boxes_buf = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lm-boxes"),
            size: (n_clusters as u64 * 32).max(32),
            usage: st,
            mapped_at_creation: false,
        });
        let region_words = (n_clusters as u64).next_multiple_of(64).max(64);
        let region_bytes = region_words * 4;
        let list_buf = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lm-cluster-lists"),
            size: region_bytes * MAX_SLABS,
            usage: st,
            mapped_at_creation: false,
        });
        let args_template: Vec<u32> = (0..MAX_SLABS).flat_map(|_| [CLUSTER * 3, 0, 0, 0]).collect();
        let args_template = init("lm-args-template", bytemuck::cast_slice(&args_template), wgpu::BufferUsages::COPY_SRC);
        let args_buf = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lm-draw-args"),
            size: MAX_SLABS * 16,
            usage: st | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bb_init: [u32; 8] = [u32::MAX, u32::MAX, u32::MAX, 0, 0, 0, 0, 0];
        let bb_usage = st | wgpu::BufferUsages::COPY_SRC;
        let occ_bb = init("lm-occ-bb", bytemuck::cast_slice(&bb_init), bb_usage);
        stages.mark("Upload");

        // Strips.
        let row_bytes = size as u64 * BYTES_PER_TEXEL;
        let max_rows_buf = (self.max_storage / (size as u64 * 16)).max(8) as u32;
        let fit = ((job.budget / row_bytes) as u32).min(max_rows_buf).max(2 * HALO + 64);
        let (core_h, multi) = if fit >= size { (size, false) } else { (((fit - 2 * HALO) & !1).max(64), true) };
        let halo = if multi { HALO } else { 0 };
        let mut cores = Vec::new();
        let mut c0 = 0;
        while c0 < size {
            cores.push((c0, (c0 + core_h).min(size)));
            c0 += core_h;
        }

        let (col_of, row_of) = {
            let (cols, rows) = (job.grid.0.max(1), job.grid.1.max(1));
            let (xs, _) = crate::alloc::cell_edges(cols, size);
            let (ys, _) = crate::alloc::cell_edges(rows, size);
            let col: Vec<u32> = (0..size).map(|x| xs.partition_point(|&e| e <= x).saturating_sub(1) as u32).collect();
            let row: Vec<u32> = (0..size).map(|y| ys.partition_point(|&e| e <= y).saturating_sub(1) as u32).collect();
            (col, row)
        };
        let col_buf = init("lm-col-of", bytemuck::cast_slice(&col_of), st);
        let row_buf = init("lm-row-of", bytemuck::cast_slice(&row_of), st);
        let mut enc_table: Vec<[f32; 4]> = Vec::new();
        for e in job.encodings.iter().chain(std::iter::once(job.default)) {
            enc_table.extend(pack_encoding(e));
        }
        let enc_buf = init("lm-encs", bytemuck::cast_slice(&enc_table), st);
        let n_enc = (job.encodings.len() + 1) as u32;
        let open = open_colour(job.default);
        let light_data = (!job.lights.is_empty()).then(|| {
            let grid = crate::bake::LightGrid::new(job.lights);
            let mut words: Vec<u32> = Vec::new();
            for l in job.lights {
                let (t, _) = crate::bake::onb(l.dir);
                let v = [
                    l.pos[0], l.pos[1], l.pos[2], l.radius, l.dir[0], l.dir[1], l.dir[2], l.cos_outer, l.color[0], l.color[1], l.color[2], l.cos_inner,
                    l.source_size, t[0], t[1], t[2],
                ];
                words.extend(v.map(f32::to_bits));
            }
            let starts = words.len() as u32;
            words.extend(&grid.start);
            let items = words.len() as u32;
            let slot = |i: u32| job.sight.and_then(|s| s.slot[i as usize]).map_or(0, |s| u32::from(s) + 1);
            words.extend(grid.items.iter().map(|&i| i | slot(i) << 24));
            words.push(0);
            let reads = words.len() as u32;
            // The features hold the lamp term of every texel.
            let skip = job.lamp_shortcuts && !job.want_features;
            if skip {
                let lamps = |e: &Encoding| matches!(e, Encoding::Rgb { light, .. } if *light != [0.0; 3]);
                words.extend(job.encodings.iter().chain(std::iter::once(job.default)).map(|e| u32::from(lamps(e))));
            }
            let masks = words.len() as u32;
            words.extend(job.sight.iter().flat_map(|s| &s.masks));
            let entries = words.len() as u32;
            let (sight_at, sight_dims) = job.sight.map_or(([0; 4], [0; 4]), |s| {
                words.extend(&s.entries);
                ([s.lo[0], s.lo[1], s.cell, s.y].map(f32::to_bits), [s.dims[0] as u32, s.dims[1] as u32, s.targets as u32, s.coarse as u32])
            });
            let (bvh_words, nodes) = job.light_bvh.map(|b| b.flat()).unwrap_or_default();
            let bvh_words = if bvh_words.is_empty() { vec![0u32; 4] } else { bvh_words };
            let params = [
                [0u32, 0, 0, job.lights.len() as u32],
                [grid.lo[0].to_bits(), grid.lo[1].to_bits(), grid.lo[2].to_bits(), grid.cell.to_bits()],
                [grid.dims[0] as u32, grid.dims[1] as u32, grid.dims[2] as u32, starts],
                [items, nodes, 0, 0],
                [0, 0, 0, 0],
                [reads, if skip { n_enc } else { 0 }, masks, entries],
                sight_at,
                sight_dims,
            ];
            (init("lm-lights", bytemuck::cast_slice(&words), st), init("lm-light-bvh", bytemuck::cast_slice(&bvh_words), st), params)
        });
        let no_lights = init("lm-no-lights", &[0u8; 16], st);

        let mut pixels = vec![0u8; size as usize * size as usize * 4];
        let mut mip = vec![0u8; (size as usize / 2) * (size as usize / 2) * 4];
        // Strips without any receiver texel stay "open sky" (filled in below).
        let mut empty_strips: Vec<(u32, u32)> = Vec::new();
        let mut features = job.want_features.then(|| AtlasFeatures {
            lights: Vec::new(),
            index: vec![u32::MAX; size as usize * size as usize],
            samples: Vec::new(),
            material: Vec::new(),
            mesh: Vec::new(),
            points: Vec::new(),
        });
        let mut texels = 0usize;
        let n_sun = job.req.sun_dirs.len().max(1) as f32;
        let mut occ_box: Option<([f32; 3], [f32; 3])> = None;
        let uniform = |data: &[u8]| init("lm-uniform", data, wgpu::BufferUsages::UNIFORM);

        for (si, &(core0, core1)) in cores.iter().enumerate() {
            let win0 = core0.saturating_sub(halo);
            let win1 = (core1 + halo).min(size);
            let wh = win1 - win0;
            let mk = |format| {
                dev.create_texture(&wgpu::TextureDescriptor {
                    label: Some("lm-atlas-tex"),
                    size: wgpu::Extent3d { width: size, height: wh, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
            };
            let pos_tex = mk(wgpu::TextureFormat::Rgba32Float);
            let nrm_tex = mk(wgpu::TextureFormat::Rgba16Float);
            let id_tex = mk(wgpu::TextureFormat::Rg32Uint);
            let (pos_v, nrm_v, id_v) =
                (pos_tex.create_view(&Default::default()), nrm_tex.create_view(&Default::default()), id_tex.create_view(&Default::default()));
            let rec_bb = init("lm-rec-bb", bytemuck::cast_slice(&bb_init), bb_usage);

            let mut enc = dev.create_command_encoder(&Default::default());
            if si == 0 {
                let total_x = 65535u32 * 64;
                let ex = uniform(bytemuck::cast_slice(&[occ_tris, occ_data.len() as u32, total_x, 0u32]));
                let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lm-expand"),
                    layout: &pipes.bgl_expand,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: ex.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: occ_buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: verts_buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 3, resource: idx_buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 4, resource: tri_buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 5, resource: occ_bb.as_entire_binding() },
                    ],
                });
                if occ_tris > 0 {
                    let groups = occ_tris.div_ceil(64);
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&pipes.expand);
                    pass.set_bind_group(0, &bg, &[]);
                    pass.dispatch_workgroups(groups.min(65535), groups.div_ceil(65535), 1);
                }
                let bp = uniform(bytemuck::cast_slice(&[occ_tris, n_clusters, 0u32, 0u32]));
                let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lm-boxes"),
                    layout: &pipes.bgl_boxes,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: bp.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: tri_buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: boxes_buf.as_entire_binding() },
                    ],
                });
                if n_clusters > 0 {
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&pipes.boxes);
                    pass.set_bind_group(0, &bg, &[]);
                    pass.dispatch_workgroups(n_clusters.div_ceil(64), 1, 1);
                }
            }
            {
                let rp = uniform(bytemuck::cast_slice(&[size, win0, wh, rec_data.len() as u32]));
                let bind = |reverse: u32| {
                    let rf = uniform(bytemuck::cast_slice(&[reverse, rec_tris, shared_tris, 0u32]));
                    dev.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("lm-raster"),
                        layout: &pipes.bgl_raster,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: rp.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 1, resource: rec_buf.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 2, resource: verts_buf.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 3, resource: idx_buf.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 4, resource: rf.as_entire_binding() },
                        ],
                    })
                };
                let att = |view| {
                    Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    })
                };
                for (pipe, views, reverse) in [(&pipes.raster, vec![&pos_v, &nrm_v], 0), (&pipes.raster_ids, vec![&id_v], 1)] {
                    let atts: Vec<_> = views.into_iter().map(att).collect();
                    let bg = bind(reverse);
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("lm-raster"),
                        color_attachments: &atts,
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    pass.set_pipeline(pipe);
                    pass.set_bind_group(0, &bg, &[]);
                    pass.draw(0..rec_tris * 3, 0..1);
                }
            }
            {
                let rd = uniform(bytemuck::cast_slice(&[size, wh, core0 - win0, core1 - win0]));
                let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lm-reduce"),
                    layout: &pipes.bgl_reduce,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: rd.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&pos_v) },
                        wgpu::BindGroupEntry { binding: 2, resource: rec_bb.as_entire_binding() },
                    ],
                });
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipes.reduce);
                pass.set_bind_group(0, &bg, &[]);
                pass.dispatch_workgroups(size.div_ceil(8), wh.div_ceil(8), 1);
            }
            self.queue.submit(Some(enc.finish()));
            stages.mark("Raster");
            let rb = self.read_back(&rec_bb, 0, 32)?;
            let rb: &[u32] = bytemuck::cast_slice(&rb);
            texels += rb[6] as usize;
            if occ_box.is_none() {
                let ob = self.read_back(&occ_bb, 0, 32)?;
                let ob: &[u32] = bytemuck::cast_slice(&ob);
                occ_box = Some(if occ_tris > 0 {
                    ([dec(ob[0]), dec(ob[1]), dec(ob[2])], [dec(ob[3]), dec(ob[4]), dec(ob[5])])
                } else {
                    ([0.0; 3], [0.0; 3])
                });
            }
            stages.mark("Bounds");
            if rb[3] < rb[0] {
                empty_strips.push((core0, core1));
                continue;
            }
            // The halo texels count for the fit of the shadow maps, only the core rows for the statistics.
            let rec_lo = [dec(rb[0]), dec(rb[1]), dec(rb[2])];
            let rec_hi = [dec(rb[3]), dec(rb[4]), dec(rb[5])];
            let (occ_lo, occ_hi) = match occ_box {
                Some(b) if occ_tris > 0 => b,
                _ => (rec_lo, rec_hi),
            };

            // Shadow passes: same directions and slabs as `GpuBaker::visibility`, but one compute
            // dispatch per direction instead of one per slab (the slab maps are layers of one array).
            let req = job.req;
            struct Group {
                first: usize,
                n: usize,
                sky: bool,
            }
            let mut passes: Vec<DirUniform> = Vec::new();
            let mut groups: Vec<Group> = Vec::new();
            for (dirs, kind, res) in [(&req.sun_dirs, 0.0, req.sun_res), (&req.sky_dirs, 1.0, req.sky_res)] {
                for &d in dirs {
                    let mut u = dir_uniform(d, kind, res, rec_lo, rec_hi, occ_lo, occ_hi);
                    u.bias = [req.bias_depth, req.bias_normal, 1.0e9, 0.0];
                    if kind < 0.5 && req.sun_backfacing {
                        u.slab[2] = 1.0;
                    }
                    if kind < 0.5 && req.sun_cosine {
                        u.d[3] = 1.0;
                    }
                    let first = passes.len();
                    if kind > 0.5 {
                        passes.extend(sky_slabs(&u, req.sky_range, rec_lo, rec_hi, occ_lo, occ_hi));
                    } else {
                        passes.push(u);
                    }
                    groups.push(Group { first, n: passes.len() - first, sky: kind > 0.5 });
                }
            }
            for u in &mut passes {
                u.misc[1] = size;
                u.misc[2] = wh;
            }
            let sky_layers = groups
                .iter()
                .filter(|g| g.sky)
                .map(|g| 2 * (g.n.min(CHUNK_SLABS + 1)))
                .max()
                .unwrap_or(2)
                .clamp(2, SLAB_LAYERS);
            // Compute entries follow the draw entries in the uniform buffer.
            let mut chunks: Vec<(usize, usize, usize)> = Vec::new(); // group, first receiver slab, receiver slabs
            for (gi, g) in groups.iter().enumerate() {
                if !g.sky {
                    chunks.push((gi, 0, 1));
                    continue;
                }
                let mut c0 = 0;
                while c0 + 1 < g.n {
                    let m = CHUNK_SLABS.min(g.n - 1 - c0);
                    chunks.push((gi, c0, m));
                    c0 += m;
                }
            }
            if job.profile {
                eprintln!(
                    "  strip {si}: {} shadow maps in {} directions, {} evaluations, receiver box {rec_lo:?} .. {rec_hi:?}",
                    passes.len(),
                    groups.len(),
                    chunks.len()
                );
            }
            let n_entries = passes.len() + chunks.len();
            let ubuf = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lm-dirs"),
                size: n_entries as u64 * STRIDE,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut bytes = vec![0u8; n_entries * STRIDE as usize];
            let mut put = |k: usize, u: &DirUniform| {
                bytes[k * STRIDE as usize..k * STRIDE as usize + size_of::<DirUniform>()].copy_from_slice(bytemuck::bytes_of(u));
            };
            for (k, u) in passes.iter().enumerate() {
                put(k, u);
            }
            for (j, &(gi, c0, count)) in chunks.iter().enumerate() {
                let g = &groups[gi];
                let mut u = passes[g.first];
                u.r[3] = count as f32;
                u.u[3] = c0 as f32;
                u.bias[3] = g.first as f32;
                put(passes.len() + j, &u);
            }
            self.queue.write_buffer(&ubuf, 0, &bytes);
            let slabs_buf = init("lm-slabs", bytemuck::cast_slice(&passes), st);
            let depth_arr = |res: u32, layers: u32| {
                dev.create_texture(&wgpu::TextureDescriptor {
                    label: Some("lm-depth"),
                    size: wgpu::Extent3d { width: res, height: res, depth_or_array_layers: layers },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Depth32Float,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
            };
            let layer_views = |t: &wgpu::Texture, layers: u32| -> Vec<wgpu::TextureView> {
                (0..layers)
                    .map(|l| {
                        t.create_view(&wgpu::TextureViewDescriptor {
                            dimension: Some(wgpu::TextureViewDimension::D2),
                            base_array_layer: l,
                            array_layer_count: Some(1),
                            ..Default::default()
                        })
                    })
                    .collect()
            };
            let (sun_tex, sky_tex) = (depth_arr(req.sun_res, 1), depth_arr(req.sky_res, sky_layers as u32));
            let (sun_layers, sky_layer_views) = (layer_views(&sun_tex, 1), layer_views(&sky_tex, sky_layers as u32));
            let array_view = |t: &wgpu::Texture| {
                t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() })
            };
            let (sun_view, sky_view) = (array_view(&sun_tex), array_view(&sky_tex));
            let bg0 = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lm-bg0"),
                layout: &self.bgl0,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &ubuf,
                            offset: 0,
                            size: wgpu::BufferSize::new(size_of::<DirUniform>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry { binding: 1, resource: tri_buf.as_entire_binding() },
                ],
            });
            let acc_size = size as u64 * wh as u64 * 16;
            let acc = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lm-acc"),
                size: acc_size,
                usage: st,
                mapped_at_creation: false,
            });
            let vis_bg = |view: &wgpu::TextureView| {
                dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lm-vis"),
                    layout: &pipes.bgl_vis,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&pos_v) },
                        wgpu::BindGroupEntry { binding: 1, resource: acc.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(view) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&nrm_v) },
                        wgpu::BindGroupEntry { binding: 4, resource: slabs_buf.as_entire_binding() },
                    ],
                })
            };
            let (bg_sun, bg_sky) = (vis_bg(&sun_view), vis_bg(&sky_view));
            let mut cp_bytes = vec![0u8; groups.len() * STRIDE as usize];
            for (gi, g) in groups.iter().enumerate() {
                let d = passes[g.first].d;
                let cp: [u32; 8] = [d[0].to_bits(), d[1].to_bits(), d[2].to_bits(), 0, g.first as u32, g.n as u32, region_words as u32, sky_clusters];
                cp_bytes[gi * STRIDE as usize..gi * STRIDE as usize + 32].copy_from_slice(bytemuck::cast_slice(&cp));
            }
            let cp_buf = init("lm-cull-params", &cp_bytes, wgpu::BufferUsages::UNIFORM);
            let cull_bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lm-cull"),
                layout: &pipes.bgl_cull,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &cp_buf,
                            offset: 0,
                            size: wgpu::BufferSize::new(32),
                        }),
                    },
                    wgpu::BindGroupEntry { binding: 1, resource: boxes_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: slabs_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: list_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: args_buf.as_entire_binding() },
                ],
            });
            let list_bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lm-list"),
                layout: &pipes.bgl_list,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &list_buf,
                        offset: 0,
                        size: wgpu::BufferSize::new(region_bytes),
                    }),
                }],
            });
            stages.mark("Prepare");
            let draw_count = occ_tris * 3;
            let mut enc = dev.create_command_encoder(&Default::default());
            let mut queued = 0;
            for (j, &(gi, c0, count)) in chunks.iter().enumerate() {
                let g = &groups[gi];
                let (views, bg) = if g.sky { (&sky_layer_views, &bg_sky) } else { (&sun_layers, &bg_sun) };
                if g.sky && c0 == 0 {
                    enc.copy_buffer_to_buffer(&args_template, 0, &args_buf, 0, g.n as u64 * 16);
                    let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("lm-cull"), timestamp_writes: None });
                    pass.set_pipeline(&pipes.cull);
                    pass.set_bind_group(0, &cull_bg, &[(gi as u64 * STRIDE) as u32]);
                    pass.dispatch_workgroups(n_clusters.div_ceil(64), 1, 1);
                }
                // Sky: the maps of the slabs c0 ..= c0 + count, each as nearest and farthest hit.
                let n_maps = if g.sky { 2 * (count + 1) } else { 1 };
                #[allow(clippy::needless_range_loop)]
                for k in 0..n_maps {
                    let (slab, far) = if g.sky { (c0 + k / 2, k % 2 == 1) } else { (0, false) };
                    let (pipe, clear) = match (g.sky, far) {
                        (false, _) => (&self.shadow_cull_front, 1.0),
                        (true, false) if req.sky_cull => (&pipes.shadow_culled_front, 1.0),
                        (true, true) if req.sky_cull => (&pipes.shadow_culled_front_far, 0.0),
                        (true, false) => (&pipes.shadow_culled, 1.0),
                        (true, true) => (&pipes.shadow_culled_far, 0.0),
                    };
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("lm-shadow"),
                        color_attachments: &[],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &views[k],
                            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    pass.set_pipeline(pipe);
                    pass.set_bind_group(0, &bg0, &[((g.first + slab) as u64 * STRIDE) as u32]);
                    if g.sky {
                        pass.set_bind_group(1, &list_bg, &[(slab as u64 * region_bytes) as u32]);
                        pass.draw_indirect(&args_buf, slab as u64 * 16);
                    } else {
                        pass.draw(0..draw_count, 0..1);
                    }
                }
                {
                    let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("lm-accum"), timestamp_writes: None });
                    pass.set_pipeline(&pipes.vis);
                    pass.set_bind_group(0, &bg0, &[((passes.len() + j) as u64 * STRIDE) as u32]);
                    pass.set_bind_group(1, bg, &[]);
                    pass.dispatch_workgroups(size.div_ceil(8), wh.div_ceil(8), 1);
                }
                queued += n_maps + 1;
                if queued >= 48 {
                    // Short submissions keep each one well below the driver's watchdog.
                    self.queue.submit(Some(enc.finish()));
                    let _ = dev.poll(wgpu::PollType::Poll);
                    enc = dev.create_command_encoder(&Default::default());
                    queued = 0;
                }
            }
            self.queue.submit(Some(enc.finish()));
            stages.mark("Shadows");

            // Smooth + encode, dilate, mip.
            let n = size as u64 * wh as u64;
            let color_a = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lm-colour-a"),
                size: n * 4,
                usage: st | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let color_b = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lm-colour-b"),
                size: n * 4,
                usage: st | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let smp = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lm-samples"),
                size: n * 16,
                usage: st | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let mip_buf = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lm-mip"),
                size: (n / 4).max(4) * 4,
                usage: st | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let lmp = light_data.as_ref().map(|_| {
                dev.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("lm-light-terms"),
                    size: n * 16,
                    usage: st | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                })
            });
            if let (Some((lbuf, bbuf, params)), Some(lmp)) = (&light_data, &lmp) {
                // The pass runs as many short GPU jobs (driver watchdogs, phones, frames of a running game). In a
                // job each texel visits at most about LIGHT_JOB_VISITS BVH nodes, then keeps its progress and appends
                // itself to a list. Tiles of the strip come first, then rounds over the list until it is empty, each
                // cut into jobs whose size follows the measured time of the last finished job towards LIGHT_JOB_TARGET.
                let counters = dev.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("lm-light-counters"),
                    size: 8,
                    usage: st | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                // Job time on the GPU from timestamps where the device has them and they are sound (see `job_time`).
                let stamps = dev.features().contains(wgpu::Features::TIMESTAMP_QUERY).then(|| {
                    let set = dev.create_query_set(&wgpu::QuerySetDescriptor { label: Some("lm-light-time"), ty: wgpu::QueryType::Timestamp, count: 2 });
                    let resolve = dev.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("lm-light-time"),
                        size: 16,
                        usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                        mapped_at_creation: false,
                    });
                    (set, resolve)
                });
                let tick = f64::from(self.queue.get_timestamp_period()) * 1e-9;
                let _ = dev.poll(wgpu::PollType::wait_indefinitely());
                let staging: Vec<wgpu::Buffer> = (0..LIGHT_JOBS_AHEAD)
                    .map(|_| {
                        dev.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("lm-light-counters-read"),
                            size: 24,
                            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        })
                    })
                    .collect();
                let list = |label| {
                    dev.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: n * 4, usage: st, mapped_at_creation: false })
                };
                let mut lists = (list("lm-light-list-a"), list("lm-light-list-b"));
                let log = std::env::var_os("LM_LIGHT_LOG").is_some();
                let target = LIGHT_JOB_TARGET.as_secs_f64();
                // Submits one job over columns or list entries a..b (rows y0..y1 for tiles) without waiting for it.
                let submit = |list_mode: bool, a: u32, b: u32, y0: u32, y1: u32, lists: &(wgpu::Buffer, wgpu::Buffer), restart: bool, slot: usize| -> LightJob {
                    let mut p = *params;
                    p[0] = [size, wh, y0, params[0][3]];
                    p[3][2] = y1;
                    p[4] = [u32::from(list_mode), LIGHT_JOB_VISITS, a, b];
                    let lpu = uniform(bytemuck::cast_slice(&p));
                    let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("lm-lights"),
                        layout: &pipes.bgl_lights,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: lpu.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&pos_v) },
                            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&nrm_v) },
                            wgpu::BindGroupEntry { binding: 3, resource: lbuf.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 4, resource: bbuf.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 5, resource: lmp.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 6, resource: counters.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 7, resource: lists.0.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 8, resource: lists.1.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(&id_v) },
                        ],
                    });
                    let mut enc = dev.create_command_encoder(&Default::default());
                    // the list length only when a new list starts, the visit count every job
                    enc.clear_buffer(&counters, if restart { 0 } else { 4 }, None);
                    {
                        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("lm-lights"),
                            timestamp_writes: stamps.as_ref().map(|(set, _)| wgpu::ComputePassTimestampWrites {
                                query_set: set,
                                beginning_of_pass_write_index: Some(0),
                                end_of_pass_write_index: Some(1),
                            }),
                        });
                        pass.set_pipeline(&pipes.lights);
                        pass.set_bind_group(0, &bg, &[]);
                        if list_mode {
                            let groups = (b - a).div_ceil(64);
                            let gx = groups.min(4096);
                            pass.dispatch_workgroups(gx, groups.div_ceil(gx), 1);
                        } else {
                            pass.dispatch_workgroups((b - a).div_ceil(8), (y1 - y0).div_ceil(8), 1);
                        }
                    }
                    enc.copy_buffer_to_buffer(&counters, 0, &staging[slot], 0, 8);
                    if let Some((set, resolve)) = &stamps {
                        enc.resolve_query_set(set, 0..2, resolve, 0);
                        enc.copy_buffer_to_buffer(resolve, 0, &staging[slot], 8, 16);
                    }
                    let submitted = Instant::now();
                    let index = self.queue.submit(Some(enc.finish()));
                    LightJob { slot, index, submitted, first: restart, list_mode, range: [a, b, y0, y1] }
                };
                let mut last_end = Instant::now();
                // Waits for a job; returns the list length after it and sets the size of the next jobs.
                let mut finish = |job: LightJob, texels: &mut u32| -> Result<u32, String> {
                    let buf = &staging[job.slot];
                    let (tx, rx) = std::sync::mpsc::channel();
                    buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                        let _ = tx.send(r);
                    });
                    dev.poll(wgpu::PollType::Wait { submission_index: job.index, timeout: None }).map_err(|e| format!("GPU: {e}"))?;
                    rx.recv().map_err(|e| e.to_string())?.map_err(|e| format!("Readback: {e}"))?;
                    let (c, ts): ([u32; 2], [u64; 2]) = {
                        let v = buf.slice(..).get_mapped_range().map_err(|e| format!("Readback: {e}"))?;
                        (bytemuck::pod_read_unaligned(&v[..8]), bytemuck::pod_read_unaligned(&v[8..24]))
                    };
                    buf.unmap();
                    // It started when it was submitted or when the job before it ended.
                    let end = Instant::now();
                    let busy = end.duration_since(job.submitted.max(last_end)).as_secs_f64();
                    last_end = end;
                    let stamped = if stamps.is_some() && ts[1] > ts[0] { (ts[1] - ts[0]) as f64 * tick } else { 0.0 };
                    let took = job_time(stamped, busy);
                    light_tiles.0 = light_tiles.0.max(Duration::from_secs_f64(took));
                    light_tiles.1 += 1;
                    let [a, b, y0, y1] = job.range;
                    if log {
                        eprintln!("LJOB {} {a} {b} {y0} {y1} {} {} {:.2} {:.2}", u32::from(job.list_mode), c[0], c[1], stamped * 1e3, busy * 1e3);
                    }
                    // Scale by the visits the job really made (at least a quarter of its budget: the time also holds
                    // fixed costs); jobs cut short at the end of a round say nothing.
                    let job_texels = if job.list_mode { b - a } else { (b - a) * (y1 - y0) };
                    if job_texels * 2 >= *texels {
                        let fill = (c[1] as f64 / (job_texels as f64 * LIGHT_JOB_VISITS as f64)).clamp(0.25, 1.0);
                        let next = (job_texels as f64 * (target * fill / took.max(1e-5)).clamp(0.5, 1.5)) as u32;
                        let floor = if took < 3.0 * target { LIGHT_JOB_TEXELS.min(*texels) } else { 4096 };
                        *texels = next.clamp(floor, 1 << 22);
                    }
                    Ok(c[0])
                };
                // Tiles: whole rows while they fit, else row pieces; the list runs on over all tiles. Every round
                // starts again at the first texels of the strip, about which the cheap end of the previous round
                // says nothing: it starts with the size measured after the previous round's first job.
                let mut texels = LIGHT_JOB_TEXELS;
                let mut round_start = texels;
                let mut ahead: std::collections::VecDeque<LightJob> = Default::default();
                let mut pending = 0u32;
                // The tiles are round 0, their list the input of round 1 and so on.
                let mut round = 0u32;
                loop {
                    let count = pending;
                    let (mut y0, mut a) = (0u32, 0u32);
                    let mut slot = 0;
                    let mut more = if round == 0 { wh > 0 } else { count > 0 };
                    if !more {
                        break;
                    }
                    if round > 0 {
                        // The list written so far becomes the input; the other one collects the next round.
                        lists = (lists.1, lists.0);
                        texels = texels.min(round_start);
                    }
                    while more || !ahead.is_empty() {
                        // The first job of a round goes alone: it sets the size for the others.
                        let limit = if ahead.front().is_some_and(|j| j.first) { 1 } else { LIGHT_JOBS_AHEAD };
                        if more && ahead.len() < limit {
                            let first = y0 == 0 && a == 0;
                            if round == 0 {
                                let (y1, b) = if texels >= size { ((y0 + texels / size).min(wh), size) } else { (y0 + 1, (a + texels.next_multiple_of(64)).min(size)) };
                                ahead.push_back(submit(false, a, b, y0, y1, &lists, first, slot));
                                (y0, a) = if b >= size { (y1, 0) } else { (y0, b) };
                                more = y0 < wh;
                            } else {
                                let b = (a + texels).min(count);
                                ahead.push_back(submit(true, a, b, 0, wh, &lists, first, slot));
                                a = b;
                                more = a < count;
                            }
                            slot = (slot + 1) % LIGHT_JOBS_AHEAD;
                        } else if let Some(j) = ahead.pop_front() {
                            let first = j.first;
                            pending = finish(j, &mut texels)?;
                            if first {
                                round_start = texels;
                            }
                        }
                    }
                    round += 1;
                }
                stages.mark("Lights");
            }
            let ld = job.req.light_dir;
            let fp = uniform(bytemuck::bytes_of(&FinishParams {
                a: [size, wh, win0, size],
                b: [ld[0], ld[1], ld[2], n_sun],
                c: [job.filters.0, job.filters.1, n_enc, u32::from(lmp.is_some())],
                e: [u32::from(job.req.sun_cosine), 0, 0, 0],
            }));
            let fbg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lm-finish"),
                layout: &pipes.bgl_finish,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: fp.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&pos_v) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&nrm_v) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&id_v) },
                    wgpu::BindGroupEntry { binding: 4, resource: acc.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 5, resource: enc_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 6, resource: color_a.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 7, resource: smp.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 8, resource: lmp.as_ref().unwrap_or(&no_lights).as_entire_binding() },
                ],
            });
            let dp = uniform(bytemuck::bytes_of(&DilateParams { a: [size, wh, win0, size], b: [job.grid.0.max(1), open, 0, 0] }));
            let dbg = |from: &wgpu::Buffer, to: &wgpu::Buffer| {
                dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lm-dilate"),
                    layout: &pipes.bgl_dilate,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: dp.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: from.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: to.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 3, resource: col_buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 4, resource: row_buf.as_entire_binding() },
                    ],
                })
            };
            let (a_to_b, b_to_a) = (dbg(&color_a, &color_b), dbg(&color_b, &color_a));
            let mut enc = dev.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipes.finish);
                pass.set_bind_group(0, &fbg, &[]);
                pass.dispatch_workgroups(size.div_ceil(8), wh.div_ceil(8), 1);
            }
            for k in 0..DILATE_PASSES {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipes.dilate);
                pass.set_bind_group(0, if k % 2 == 0 { &a_to_b } else { &b_to_a }, &[]);
                pass.dispatch_workgroups(size.div_ceil(8), wh.div_ceil(8), 1);
            }
            // After an even number of passes the result is in `color_a`; `finalize` works in place via the other buffer.
            let (dst, fin_bg) = if DILATE_PASSES.is_multiple_of(2) { (&color_b, &a_to_b) } else { (&color_a, &b_to_a) };
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipes.finalize);
                pass.set_bind_group(0, fin_bg, &[]);
                pass.dispatch_workgroups(size.div_ceil(8), wh.div_ceil(8), 1);
            }
            let mip_from = dbg(dst, &mip_buf);
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipes.mip);
                pass.set_bind_group(0, &mip_from, &[]);
                pass.dispatch_workgroups((size / 2).div_ceil(8), (wh / 2).div_ceil(8), 1);
            }
            let core_rows = (core1 - core0) as u64;
            let skip = (core0 - win0) as u64;
            let px_bytes = core_rows * size as u64 * 4;
            let mip_bytes = core_rows / 2 * (size as u64 / 2) * 4;
            let stage = |bytes: u64| {
                dev.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("lm-readback"),
                    size: bytes,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            };
            let (px_stage, mip_stage) = (stage(px_bytes), stage(mip_bytes));
            enc.copy_buffer_to_buffer(dst, skip * size as u64 * 4, &px_stage, 0, px_bytes);
            enc.copy_buffer_to_buffer(&mip_buf, skip / 2 * (size as u64 / 2) * 4, &mip_stage, 0, mip_bytes);
            let feat = if job.want_features {
                let du = uniform(bytemuck::cast_slice(&[size, wh, 0u32, 0u32]));
                let (dpos, dnrm, dids) = (
                    dev.create_buffer(&wgpu::BufferDescriptor { label: Some("lm-dpos"), size: n * 16, usage: st | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false }),
                    dev.create_buffer(&wgpu::BufferDescriptor { label: Some("lm-dnrm"), size: n * 16, usage: st | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false }),
                    dev.create_buffer(&wgpu::BufferDescriptor { label: Some("lm-dids"), size: n * 8, usage: st | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false }),
                );
                let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lm-dump"),
                    layout: &pipes.bgl_dump,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: du.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&pos_v) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&nrm_v) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&id_v) },
                        wgpu::BindGroupEntry { binding: 4, resource: dpos.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 5, resource: dnrm.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 6, resource: dids.as_entire_binding() },
                    ],
                });
                {
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&pipes.dump);
                    pass.set_bind_group(0, &bg, &[]);
                    pass.dispatch_workgroups(size.div_ceil(8), wh.div_ceil(8), 1);
                }
                let rows = |per: u64| (skip * size as u64 * per, core_rows * size as u64 * per);
                let (s16, s8) = (rows(16), rows(8));
                let st_pos = stage(s16.1);
                let st_nrm = stage(s16.1);
                let st_ids = stage(s8.1);
                let st_smp = stage(s16.1);
                enc.copy_buffer_to_buffer(&dpos, s16.0, &st_pos, 0, s16.1);
                enc.copy_buffer_to_buffer(&dnrm, s16.0, &st_nrm, 0, s16.1);
                enc.copy_buffer_to_buffer(&dids, s8.0, &st_ids, 0, s8.1);
                enc.copy_buffer_to_buffer(&smp, s16.0, &st_smp, 0, s16.1);
                let st_lmp = lmp.as_ref().map(|l| {
                    let b = stage(s16.1);
                    enc.copy_buffer_to_buffer(l, s16.0, &b, 0, s16.1);
                    b
                });
                Some((st_pos, st_nrm, st_ids, st_smp, st_lmp))
            } else {
                None
            };
            self.queue.submit(Some(enc.finish()));
            stages.mark("Smooth+Encode");
            map_all(dev, &[&px_stage, &mip_stage])?;
            {
                let a = px_stage.slice(..).get_mapped_range().map_err(|e| format!("Readback: {e}"))?;
                let o = core0 as usize * size as usize * 4;
                pixels[o..o + a.len()].copy_from_slice(&a);
                let b = mip_stage.slice(..).get_mapped_range().map_err(|e| format!("Readback: {e}"))?;
                let o = core0 as usize / 2 * (size as usize / 2) * 4;
                mip[o..o + b.len()].copy_from_slice(&b);
            }
            px_stage.unmap();
            mip_stage.unmap();
            if let (Some((st_pos, st_nrm, st_ids, st_smp, st_lmp)), Some(f)) = (&feat, features.as_mut()) {
                map_all(dev, &[st_pos, st_nrm, st_ids, st_smp])?;
                let lv = match st_lmp {
                    Some(b) => {
                        map_all(dev, &[b])?;
                        let v: Vec<[f32; 4]> = bytemuck::cast_slice(&b.slice(..).get_mapped_range().map_err(|e| format!("Readback: {e}"))?).to_vec();
                        b.unmap();
                        v
                    }
                    None => Vec::new(),
                };
                let g = |b: &wgpu::Buffer| b.slice(..).get_mapped_range().map_err(|e| format!("Readback: {e}"));
                let (pp, nn, ii, ss) = (g(st_pos)?, g(st_nrm)?, g(st_ids)?, g(st_smp)?);
                let pp: &[[f32; 4]] = bytemuck::cast_slice(&pp);
                let nn: &[[f32; 4]] = bytemuck::cast_slice(&nn);
                let ii: &[[u32; 2]] = bytemuck::cast_slice(&ii);
                let ss: &[[f32; 4]] = bytemuck::cast_slice(&ss);
                for k in 0..pp.len() {
                    if pp[k][3] < 0.5 {
                        continue;
                    }
                    let t = core0 as usize * size as usize + k;
                    f.index[t] = f.samples.len() as u32;
                    f.samples.push([ss[k][0], ss[k][1], ss[k][2]]);
                    f.material.push(ii[k][0]);
                    f.mesh.push(ii[k][1]);
                    f.points.push(([pp[k][0], pp[k][1], pp[k][2]], [nn[k][0], nn[k][1], nn[k][2]]));
                    if let Some(l) = lv.get(k) {
                        f.lights.push([l[0], l[1], l[2]]);
                    }
                }
            }
            if let Some((a, b, c, d, _)) = &feat {
                for x in [a, b, c, d] {
                    x.unmap();
                }
            }
            stages.mark("Readback");
        }
        for (c0, c1) in empty_strips {
            let (a, b) = (c0 as usize * size as usize * 4, c1 as usize * size as usize * 4);
            pixels[a..b].as_chunks_mut::<4>().0.iter_mut().for_each(|c| *c = open.to_le_bytes());
            let (a, b) = (c0 as usize / 2 * (size as usize / 2) * 4, c1 as usize / 2 * (size as usize / 2) * 4);
            mip[a..b].as_chunks_mut::<4>().0.iter_mut().for_each(|c| *c = open.to_le_bytes());
        }
        let mut stages = stages.list;
        if light_tiles.0 > Duration::ZERO {
            stages.push(("Lights longest tile", light_tiles.0));
        }
        Ok(AtlasResult { pixels, mip, texels, features, stages, strips: cores.len() as u32, light_tiles: light_tiles.1 })
    }
}

/// A job of the block light pass on its way through the queue.
struct LightJob {
    /// Its buffer for the counters and timestamps.
    slot: usize,
    index: Option<wgpu::SubmissionIndex>,
    submitted: Instant,
    /// First of its round.
    first: bool,
    list_mode: bool,
    range: [u32; 4],
}

/// Seconds a job ran: its timestamps, unless they are far below the time the queue was busy with it (Arc 140V: next to
/// nothing for most jobs) - then that time, which can also hold other programs' work.
fn job_time(stamped: f64, busy: f64) -> f64 {
    if stamped < 0.25 * busy { busy } else { stamped }
}

fn map_all(dev: &wgpu::Device, bufs: &[&wgpu::Buffer]) -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel();
    for b in bufs {
        let tx = tx.clone();
        b.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
    }
    drop(tx);
    dev.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("GPU: {e}"))?;
    for _ in bufs {
        rx.recv().map_err(|e| e.to_string())?.map_err(|e| format!("Readback: {e}"))?;
    }
    Ok(())
}
