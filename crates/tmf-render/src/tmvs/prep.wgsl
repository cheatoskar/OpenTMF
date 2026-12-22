// Geometry reconstruction (tmvs.hlsl:176-283). The hardware depth is `raw_z` (our reversed depth), the linear
// depth of PS_LinearDepth is `lin_z`; both read with point loads.

// tmvs.hlsl:180
fn rawZ(uv: vec2<f32>) -> f32 { return linearDepth(texp(raw_z, uv).r); }

// tmvs.hlsl:182
@fragment
fn PS_LinearDepth(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let px = u.Screen.zw;
    let c = rawZ(uv);
    var z = c;
    let tolerance = 0.006 * c;
    var carried: array<f32, 4>;
    for (var k = 0; k < 4; k++) {
        var o: vec2<f32>;
        if (k < 2) { o = vec2<f32>(f32(k * 2 - 1), 0.0) * px; } else { o = vec2<f32>(0.0, f32(k * 2 - 5)) * px; }
        let inv = 2.0 / rawZ(uv + o) - 1.0 / rawZ(uv + 2.0 * o);
        carried[k] = select(SKY_Z, 1.0 / inv, inv > 0.0);
    }
    for (var k = 0; k < 4; k++) {
        let n = carried[k];
        let ahead = c - n;
        let other = carried[select(5 - k, 1 - k, k < 2)];
        let smoothOther = abs(other - c) <= 0.0003 * c;
        if (ahead > 0.0003 * c && ahead < tolerance && !smoothOther) { z = min(z, n); }
    }
    return vec4<f32>(z, 0.0, 0.0, 1.0);
}

// tmvs.hlsl:224
fn sampleZ(uv: vec2<f32>) -> f32 { return texp(lin_z, uv).r; }

// tmvs.hlsl:226 (without the game's G-buffer: gameNormals false)
fn prepare(uv: vec2<f32>) -> vec4<f32> {
    var px = u.Screen.zw;
    let zc = sampleZ(uv);
    if (zc >= SKY_Z) { return vec4<f32>(0.0, 0.0, 0.0, SKY_Z); }
    px *= select(1.0, clamp(floor(zc / 80.0), 1.0, 3.0), u.ShadowFilter.x > 0.5);
    let zl = sampleZ(uv - vec2<f32>(px.x, 0.0));
    let zr = sampleZ(uv + vec2<f32>(px.x, 0.0));
    let zu = sampleZ(uv - vec2<f32>(0.0, px.y));
    let zd = sampleZ(uv + vec2<f32>(0.0, px.y));
    let zl2 = sampleZ(uv - vec2<f32>(2.0 * px.x, 0.0));
    let zr2 = sampleZ(uv + vec2<f32>(2.0 * px.x, 0.0));
    let zu2 = sampleZ(uv - vec2<f32>(0.0, 2.0 * px.y));
    let zd2 = sampleZ(uv + vec2<f32>(0.0, 2.0 * px.y));
    let pc = viewPosition(uv, zc);
    let useLeft = abs(2.0 * zl - zl2 - zc) < abs(2.0 * zr - zr2 - zc);
    let useUp = abs(2.0 * zu - zu2 - zc) < abs(2.0 * zd - zd2 - zc);
    var dx: vec3<f32>;
    if (useLeft) { dx = pc - viewPosition(uv - vec2<f32>(px.x, 0.0), zl); } else { dx = viewPosition(uv + vec2<f32>(px.x, 0.0), zr) - pc; }
    var dy: vec3<f32>;
    if (useUp) { dy = pc - viewPosition(uv - vec2<f32>(0.0, px.y), zu); } else { dy = viewPosition(uv + vec2<f32>(0.0, px.y), zd) - pc; }
    var n = normalize(cross(dx, dy));
    if (dot(n, pc) > 0.0) { n = -n; }
    return vec4<f32>(n, zc);
}

@fragment
fn PS_Prepare(i: VOut) -> @location(0) vec4<f32> { return prepare(i.uv); }

// tmvs.hlsl:270
@fragment
fn PS_DownsampleND(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let o = pc.Pass0.xy * 0.5;
    let a = tex(s0, uv + vec2<f32>(-o.x, -o.y));
    let b = tex(s0, uv + vec2<f32>(o.x, -o.y));
    let c = tex(s0, uv + vec2<f32>(-o.x, o.y));
    let d = tex(s0, uv + vec2<f32>(o.x, o.y));
    var r = a;
    if (b.w < r.w) { r = b; }
    if (c.w < r.w) { r = c; }
    if (d.w < r.w) { r = d; }
    return r;
}

// Host step (no TMVS pass): our linear HDR scene as the game's gamma image the lighting pass reads (s0) and
// linearises with toLinear. The exact inverse of toLinear (Newton from toSRGB), unclamped so light above 1 stays.
fn fromLinear(l: vec3<f32>) -> vec3<f32> {
    let c0 = max(l, vec3<f32>(0.0));
    let s1 = sqrt(c0);
    let s2 = sqrt(s1);
    let s3 = sqrt(s2);
    var c = max(0.585122381 * s1 + 0.783140355 * s2 - 0.368262736 * s3, vec3<f32>(0.0));
    for (var k = 0; k < 3; k++) {
        let f = toLinear(c) - c0;
        let df = c * (c * 0.915918033 + 1.364342222) + 0.012522878;
        c = max(c - f / max(df, vec3<f32>(1e-4)), vec3<f32>(0.0));
    }
    return c;
}

@fragment
fn PS_GameImage(i: VOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(i.pos.xy);
    return vec4<f32>(fromLinear(textureLoad(s0, px, 0).rgb), 1.0);
}

struct GameAdded {
    @location(0) game: vec4<f32>,
    @location(1) added: vec4<f32>,
}

// Capture input (render-bench --tmvs-capture): the capture's float image and added light as they are.
@fragment
fn PS_CaptureImage(i: VOut) -> GameAdded {
    let px = vec2<i32>(i.pos.xy);
    var o: GameAdded;
    o.game = vec4<f32>(textureLoad(s0, px, 0).rgb, 1.0);
    o.added = vec4<f32>(textureLoad(s1, px, 0).rgb, 1.0);
    return o;
}

// Host step for EngineLights: the game image with the scene's additive light (s1) above white again, and that light in
// the image's values (TMVS's float image and `in.added`, pipeline.h:15-24). s1 holds the target's values: linear light
// (Pass0.x 1) or display values. s0 comes from the float scene (renderer GAME_HDR_FORMAT): nothing is clipped at white.
@fragment
fn PS_GameImageAdded(i: VOut) -> GameAdded {
    let px = vec2<i32>(i.pos.xy);
    let hdr = textureLoad(s0, px, 0).rgb;
    let a = max(textureLoad(s1, px, 0).rgb, vec3<f32>(0.0));
    var o: GameAdded;
    if (pc.Pass0.x > 0.5) {
        let below = max(hdr - a, vec3<f32>(0.0));
        let g = fromLinear(below + a);
        o.game = vec4<f32>(g, 1.0);
        o.added = vec4<f32>(g - fromLinear(below), 1.0);
    } else {
        let below = max(fromLinear(hdr) - a, vec3<f32>(0.0));
        o.game = vec4<f32>(below + a, 1.0);
        o.added = vec4<f32>(a, 1.0);
    }
    return o;
}
