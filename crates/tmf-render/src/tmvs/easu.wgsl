// tmvs.hlsl:1720 (FSR 1 EASU, from AMD's ffx_fsr1.h, MIT, Copyright (c) 2021 Advanced Micro Devices, Inc.;
// licence text: docs/release/public/LICENSES/FidelityFX-FSR1-MIT.txt)
fn easuSet(dir: ptr<function, vec2<f32>>, len: ptr<function, f32>, w: f32, lA: f32, lB: f32, lC: f32, lD: f32, lE: f32) {
    let dc = lD - lC;
    let cb = lC - lB;
    var lenX = max(abs(dc), abs(cb));
    lenX = select(0.0, 1.0 / lenX, lenX > 0.0);
    let dirX = lD - lB;
    (*dir).x += dirX * w;
    lenX = saturate(abs(dirX) * lenX);
    *len += lenX * lenX * w;
    let ec = lE - lC;
    let ca = lC - lA;
    var lenY = max(abs(ec), abs(ca));
    lenY = select(0.0, 1.0 / lenY, lenY > 0.0);
    let dirY = lE - lA;
    (*dir).y += dirY * w;
    lenY = saturate(abs(dirY) * lenY);
    *len += lenY * lenY * w;
}

// tmvs.hlsl:1737
fn easuTap(aC: ptr<function, vec3<f32>>, aW: ptr<function, f32>, off: vec2<f32>, dir: vec2<f32>, len2: vec2<f32>, lob: f32, clp: f32, c: vec3<f32>) {
    let v = vec2<f32>(off.x * dir.x + off.y * dir.y, off.x * -dir.y + off.y * dir.x) * len2;
    let d2 = min(dot(v, v), clp);
    var wB = 0.4 * d2 - 1.0;
    var wA = lob * d2 - 1.0;
    wB *= wB;
    wA *= wA;
    wB = 1.5625 * wB - 0.5625;
    let w = wB * wA;
    *aC += c * w;
    *aW += w;
}

// tmvs.hlsl:1749
fn easuLuma(c: vec3<f32>) -> f32 { return c.g + 0.5 * (c.r + c.b); }

// tmvs.hlsl:1751 (the sampler parameter `tex` is `src`: `tex` is common.wgsl's sample helper; EASU_TAP inlined)
fn easuSample(src: texture_2d<f32>, uv: vec2<f32>, size: vec4<f32>) -> vec3<f32> {
    let pp = uv * size.xy - 0.5;
    let fp = floor(pp);
    let f = pp - fp;
    let base = (fp + 0.5) * size.zw;
    let b = tex(src, base + vec2<f32>(0.0, -1.0) * size.zw).rgb;
    let c = tex(src, base + vec2<f32>(1.0, -1.0) * size.zw).rgb;
    let e = tex(src, base + vec2<f32>(-1.0, 0.0) * size.zw).rgb;
    let F = tex(src, base + vec2<f32>(0.0, 0.0) * size.zw).rgb;
    let g = tex(src, base + vec2<f32>(1.0, 0.0) * size.zw).rgb;
    let h = tex(src, base + vec2<f32>(2.0, 0.0) * size.zw).rgb;
    let i = tex(src, base + vec2<f32>(-1.0, 1.0) * size.zw).rgb;
    let j = tex(src, base + vec2<f32>(0.0, 1.0) * size.zw).rgb;
    let k = tex(src, base + vec2<f32>(1.0, 1.0) * size.zw).rgb;
    let l = tex(src, base + vec2<f32>(2.0, 1.0) * size.zw).rgb;
    let n = tex(src, base + vec2<f32>(0.0, 2.0) * size.zw).rgb;
    let o = tex(src, base + vec2<f32>(1.0, 2.0) * size.zw).rgb;
    let bL = easuLuma(b);
    let cL = easuLuma(c);
    let eL = easuLuma(e);
    let fL = easuLuma(F);
    let gL = easuLuma(g);
    let hL = easuLuma(h);
    let iL = easuLuma(i);
    let jL = easuLuma(j);
    let kL = easuLuma(k);
    let lL = easuLuma(l);
    let nL = easuLuma(n);
    let oL = easuLuma(o);
    var dir = vec2<f32>(0.0);
    var len = 0.0;
    easuSet(&dir, &len, (1.0 - f.x) * (1.0 - f.y), bL, eL, fL, gL, jL);
    easuSet(&dir, &len, f.x * (1.0 - f.y), cL, fL, gL, hL, kL);
    easuSet(&dir, &len, (1.0 - f.x) * f.y, fL, iL, jL, kL, nL);
    easuSet(&dir, &len, f.x * f.y, gL, jL, kL, lL, oL);
    let dirR = dot(dir, dir);
    let zero = dirR < 1.0 / 32768.0;
    dir = select(dir * inverseSqrt(dirR), vec2<f32>(1.0, 0.0), zero);
    len = len * 0.5;
    len *= len;
    let stretch = dot(dir, dir) / max(abs(dir.x), abs(dir.y));
    let len2 = vec2<f32>(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
    let lob = 0.5 + (0.21 - 0.5) * len;
    let clp = 1.0 / lob;
    var aC = vec3<f32>(0.0);
    var aW = 0.0;
    easuTap(&aC, &aW, vec2<f32>(0.0, -1.0) - f, dir, len2, lob, clp, b);
    easuTap(&aC, &aW, vec2<f32>(1.0, -1.0) - f, dir, len2, lob, clp, c);
    easuTap(&aC, &aW, vec2<f32>(-1.0, 1.0) - f, dir, len2, lob, clp, i);
    easuTap(&aC, &aW, vec2<f32>(0.0, 1.0) - f, dir, len2, lob, clp, j);
    easuTap(&aC, &aW, vec2<f32>(0.0, 0.0) - f, dir, len2, lob, clp, F);
    easuTap(&aC, &aW, vec2<f32>(-1.0, 0.0) - f, dir, len2, lob, clp, e);
    easuTap(&aC, &aW, vec2<f32>(1.0, 1.0) - f, dir, len2, lob, clp, k);
    easuTap(&aC, &aW, vec2<f32>(2.0, 1.0) - f, dir, len2, lob, clp, l);
    easuTap(&aC, &aW, vec2<f32>(2.0, 0.0) - f, dir, len2, lob, clp, h);
    easuTap(&aC, &aW, vec2<f32>(1.0, 0.0) - f, dir, len2, lob, clp, g);
    easuTap(&aC, &aW, vec2<f32>(1.0, 2.0) - f, dir, len2, lob, clp, o);
    easuTap(&aC, &aW, vec2<f32>(0.0, 2.0) - f, dir, len2, lob, clp, n);
    let lo = min(min(F, g), min(j, k));
    let hi = max(max(F, g), max(j, k));
    return clamp(aC / max(aW, 1e-5), lo, hi);
}
