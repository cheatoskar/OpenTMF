// Video export on the GPU: sums the sub-frames of one video frame in f32 and converts the average to
// NV12 or P010 (BT.709, limited range), the same maths as tmf_video::Accumulator on the CPU.

struct Params {
    size: vec2<u32>,
    // 0: sum the target's values as they are; 1: decode 8-bit display values to light first.
    decode: u32,
    // 1: the first sub-frame of a video frame overwrites the sum.
    first: u32,
    inv_count: f32,
    // 1: the average is light and gets the display transfer after clamping.
    encode: u32,
    ten_bit: u32,
    dither: u32,
    frame: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

const GAMMA: f32 = 2.2;
const KR: f32 = 0.2126;
const KB: f32 = 0.0722;
const KG: f32 = 1.0 - KR - KB;

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> acc: array<f32>;
@group(0) @binding(3) var<storage, read_write> yuv: array<u32>;

@compute @workgroup_size(8, 8)
fn accumulate(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= p.size.x || id.y >= p.size.y) {
        return;
    }
    var c = textureLoad(src, vec2<i32>(id.xy), 0).rgb;
    // NaN and negative values from the float target count as black, infinities as the f16 maximum.
    c = clamp(select(c, vec3<f32>(0.0), c != c), vec3<f32>(0.0), vec3<f32>(65504.0));
    if (p.decode == 1u) {
        c = pow(max(c, vec3<f32>(1e-12)), vec3<f32>(GAMMA));
    }
    let i = (id.y * p.size.x + id.x) * 3u;
    if (p.first == 1u) {
        acc[i] = c.r;
        acc[i + 1u] = c.g;
        acc[i + 2u] = c.b;
    } else {
        acc[i] += c.r;
        acc[i + 1u] += c.g;
        acc[i + 2u] += c.b;
    }
}

fn pixel(x: u32, y: u32) -> vec3<f32> {
    let i = (y * p.size.x + x) * 3u;
    let c = clamp(vec3<f32>(acc[i], acc[i + 1u], acc[i + 2u]) * p.inv_count, vec3<f32>(0.0), vec3<f32>(1.0));
    if (p.encode == 1u) {
        return pow(max(c, vec3<f32>(1e-12)), vec3<f32>(1.0 / GAMMA));
    }
    return c;
}

fn hash(v: u32) -> u32 {
    // PCG output permutation
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

// Triangular noise in (-1, 1) levels, only for 8 bit (10-bit steps are below the visible threshold).
fn noise(idx: u32) -> f32 {
    if (p.dither == 0u || p.ten_bit == 1u) {
        return 0.0;
    }
    let h = hash(idx ^ hash(p.frame));
    return f32(h & 0xffffu) / 65536.0 - f32(h >> 16u) / 65536.0;
}

fn quant(v: f32, idx: u32) -> u32 {
    let top = select(255.0, 1023.0, p.ten_bit == 1u);
    let q = u32(clamp(floor(v + noise(idx) + 0.5), 0.0, top));
    return select(q, q << 6u, p.ten_bit == 1u);
}

// One invocation per 4 x 2 pixel block: two Y rows of four samples and two CbCr pairs.
@compute @workgroup_size(8, 8)
fn convert(@builtin(global_invocation_id) id: vec3<u32>) {
    let w = p.size.x;
    let h = p.size.y;
    let bx = id.x * 4u;
    let by = id.y * 2u;
    if (bx >= w || by >= h) {
        return;
    }
    let ten = p.ten_bit == 1u;
    let ymax = select(219.0, 876.0, ten);
    let cmax = select(224.0, 896.0, ten);
    let yoff = select(16.0, 64.0, ten);
    let coff = select(128.0, 512.0, ten);
    var ys: array<u32, 8>;
    var sums: array<vec3<f32>, 2>;
    sums[0] = vec3<f32>(0.0);
    sums[1] = vec3<f32>(0.0);
    for (var dy = 0u; dy < 2u; dy++) {
        for (var dx = 0u; dx < 4u; dx++) {
            let c = pixel(bx + dx, by + dy);
            let idx = (by + dy) * w + bx + dx;
            ys[dy * 4u + dx] = quant(dot(c, vec3<f32>(KR, KG, KB)) * ymax + yoff, idx);
            sums[dx / 2u] += c;
        }
    }
    var uv: array<u32, 4>;
    for (var k = 0u; k < 2u; k++) {
        let c = sums[k] * 0.25;
        let y = dot(c, vec3<f32>(KR, KG, KB));
        let cb = (c.b - y) / (2.0 * (1.0 - KB));
        let cr = (c.r - y) / (2.0 * (1.0 - KR));
        let idx = (by / 2u) * w + bx + k * 2u;
        uv[k * 2u] = quant(cb * cmax + coff, idx);
        uv[k * 2u + 1u] = quant(cr * cmax + coff, idx + 1u);
    }
    if (ten) {
        // 16-bit little-endian samples: two per word.
        for (var dy = 0u; dy < 2u; dy++) {
            let word = ((by + dy) * w + bx) / 2u;
            yuv[word] = ys[dy * 4u] | (ys[dy * 4u + 1u] << 16u);
            yuv[word + 1u] = ys[dy * 4u + 2u] | (ys[dy * 4u + 3u] << 16u);
        }
        let base = w * h / 2u;
        let word = base + ((by / 2u) * w + bx) / 2u;
        yuv[word] = uv[0] | (uv[1] << 16u);
        yuv[word + 1u] = uv[2] | (uv[3] << 16u);
    } else {
        for (var dy = 0u; dy < 2u; dy++) {
            let word = ((by + dy) * w + bx) / 4u;
            yuv[word] = ys[dy * 4u] | (ys[dy * 4u + 1u] << 8u) | (ys[dy * 4u + 2u] << 16u) | (ys[dy * 4u + 3u] << 24u);
        }
        let base = w * h / 4u;
        yuv[base + ((by / 2u) * w + bx) / 4u] = uv[0] | (uv[1] << 8u) | (uv[2] << 16u) | (uv[3] << 24u);
    }
}
