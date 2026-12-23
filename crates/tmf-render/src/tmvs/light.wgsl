// TMVS lighting: surface pass A (MRT into m_lit), lighting composite pass B, neon spill, neon glow, headlights.
// Literal port of tmvs.hlsl:3240-4261 and 4485-4617 (MIT). Builds on common.wgsl.

// tmvs.hlsl:3240
struct SurfaceOut {
    @location(0) o0: vec4<f32>,
    @location(1) o1: vec4<f32>,
    @location(2) o2: vec4<f32>,
    @location(3) o3: vec4<f32>,
}

// tmvs.hlsl:3247
fn surfaceOut(a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>) -> SurfaceOut {
    var o: SurfaceOut;
    o.o0 = a;
    o.o1 = b;
    o.o2 = c;
    o.o3 = d;
    return o;
}

// tmvs.hlsl:3256
fn lightingSurface(uv: vec2<f32>, vpos: vec2<f32>, engine: bool, gameLight: bool) -> SurfaceOut {
    let cGame = tex(s0, uv).rgb;
    var c = toLinear(cGame);
    var added = vec3<f32>(0.0);
    if (engine && u.Engine.x > 0.5) {
        let surface = toLinear(max(cGame - tex(s14, uv).rgb, vec3<f32>(0.0)));
        added = max(c - surface, vec3<f32>(0.0));
        c = surface;
    }
    var albedo = c;
    let nd = tex(s1, uv);
    let rdView = normalize(viewPosition(uv, 1.0));
    let rd = viewToWorldDir(rdView);
    let daylight = u.SunWorld.w;
    let skyAvg = tex(s4, vec2<f32>(0.5, 0.5));
    let sceneDist = select(length(viewPosition(uv, nd.w)), SKY_Z, nd.w >= SKY_Z);
    var streaks = 0.0;
    if (WEATHER && u.Weather.y > 0.0) { streaks = rainStreaks(rd, sceneDist); }
    var veil = 0.0;
    if (WEATHER && u.Snow.x > 0.0) { veil = snowVeil(rd, sceneDist); }
    let volume = volumetricLight(uv, rd, daylight);

    if (nd.w >= SKY_Z) { return surfaceOut(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0)); }

    let n = nd.xyz;
    let p = viewPosition(uv, nd.w);
    let occ = upsampleOcclusion(uv, nd.w, n);
    let dist = sceneDist;

    var nLight = n;
    let o = u.Screen.zw * 3.0;
    for (var k = 0; k < 4; k++) {
        let dir = select(select(select(vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), k == 2), vec2<f32>(-1.0, 1.0), k == 1), vec2<f32>(1.0, 1.0), k == 0);
        let s4 = tex(s3, uv + dir * o);
        nLight += s4.xyz * select(0.0, 1.0, abs(s4.w - nd.w) < 0.02 * nd.w);
    }
    nLight = normalize(nLight);
    var nWorld = viewToWorldDir(nLight);
    let world = worldPosition(p);
    let flatness = smoothstep(0.8, 0.97, nWorld.y);

    var emissive = 0.0;
    if (!engine) { emissive = emissiveAmount(uv, min(c, vec3<f32>(1.0)), nWorld, rd, dist, nd.w); }
    var mat = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    if (u.Mat.x > 0.5) { mat = tex(s13, uv); }
    if (u.ShadowFilter.x > 0.5 && abs(mat.g - 0.251) < 0.03) {
        nWorld = vec3<f32>(0.0, 1.0, 0.0);
        nLight = worldToViewDir(nWorld);
    }
    let peakC = max(c.r, max(c.g, c.b));
    emissive = max(emissive * saturate(6.0 - mat.g * u.Clean.x),
                   mat.r * saturate(peakC * u.Clean.z + u.Clean.w));
    var glow = min(c, vec3<f32>(1.0)) * u.Rays.w * emissive;
    if (engine) {
        let neon = neonStripAt(uv, c, dist, mat) * 0.75;
        glow = min(c, vec3<f32>(1.0)) * u.Rays.w * max(emissive, neon * u.Engine.w);
        emissive = max(emissive, neon);
    }
    let sat = (peakC - min(c.r, min(c.g, c.b))) / max(peakC, 1e-3);
    glow *= mix(0.6, 1.0, smoothstep(0.25, 0.6, sat));

    var glare = 0.0;
    var flatAround = luma(c);
    if (engine) {
        var around = luma(c);
        // Host: the reads below only reach the image through these factors and removeGameSun's `around`.
        let glareOn = smoothstep(0.6, 0.9, nWorld.y) * (1.0 - emissive) * (1.0 - smoothstep(0.25, 0.5, sat)) * (1.0 - saturate(mat.g * 2.0 - 1.0)) > 0.0 &&
                      u.Light2.y >= -0.5;
        if (u.Clean.x > 0.5 && (glareOn || (u.Sky.y > 0.0 && u.Light2.y >= 0.5))) {
            let centre = luma(cGame);
            var sum = vec2<f32>(centre, 1.0);
            var wide = sum;
            let step = vec2<f32>(u.Screen.y * u.Screen.z, 1.0) * 0.022;
            var dir = vec2<f32>(0.92387953, 0.38268343);
            if (u.Neon.z > 0.5) {
                for (var k = 0; k < 8; k++) {
                    let tuv = uv + dir * step;
                    let t = luma(tex(s0, tuv).rgb);
                    let tr = viewPosition(tuv, 1.0);
                    let tz = tex(s1, tuv).w;
                    let pz = dot(p, nLight) / min(dot(tr, nLight), -1e-4);
                    let onPlane = saturate(2.0 - abs(tz - pz) / (0.03 * tz));
                    sum += vec2<f32>(t, 1.0) * saturate((centre * 0.5 - abs(t - centre)) / (centre * 0.35 + 1e-4)) * onPlane;
                    wide += vec2<f32>(t, 1.0) * onPlane;
                    dir = vec2<f32>(dir.x - dir.y, dir.x + dir.y) * 0.70710678;
                }
                flatAround = toLinear(vec3<f32>(wide.x / wide.y)).x * (luma(c) / max(toLinear(vec3<f32>(centre)).x, 1e-4));
            } else {
                for (var k = 0; k < 8; k++) {
                    let t = luma(tex(s0, uv + dir * step).rgb);
                    sum += vec2<f32>(t, 1.0) * saturate((centre * 0.5 - abs(t - centre)) / (centre * 0.35 + 1e-4));
                    dir = vec2<f32>(dir.x - dir.y, dir.x + dir.y) * 0.70710678;
                }
            }
            around = toLinear(vec3<f32>(sum.x / sum.y)).x;
        }
        glare = smoothstep(0.6, 0.9, nWorld.y) * (1.0 - emissive) * smoothstep(0.18, 0.55, around) * (1.0 - smoothstep(0.25, 0.5, sat)) *
                (1.0 - saturate(mat.g * 2.0 - 1.0));
    } else {
        glare = select(smoothstep(0.6, 0.9, nWorld.y) * (1.0 - emissive) * smoothstep(0.18, 0.55, luma(c)) * (1.0 - smoothstep(0.25, 0.5, sat)), 0.0, u.Neon.z > 0.5);
    }
    if (u.Clean.x > 0.5 && u.Light2.y < -0.5) { glare = 0.0; }
    c *= mix(1.0, 0.6, glare);
    c *= removeGameSun(c, nWorld, rd, sat, u.Sky.y, flatAround);

    // --- Grass ---
    let grass = grassMask(c, nWorld, emissive);
    let grassMat = select(0.0, 1.0, abs(mat.g - 0.25) < 0.1);
    if (u.Nature.x + u.Nature.y > 0.0 && grass > 0.0) { c = grassDetail(c, world, rd, dist, grass); }

    // --- Wet surfaces, puddles, water ---
    var wet = u.Weather.x * (1.0 - grass * 0.5) * (1.0 - emissive);
    var puddle = puddleMask(world, flatness, select(grass, max(grass, select(0.0, grassMat, mat.g < 0.275)), engine)) * (1.0 - emissive);
    var water = waterMask(c, nWorld, world, nd.w, emissive);
    let offPlane = min(abs(world.y - u.Water.x), abs(world.y - u.Water.y));
    var depthStep = 0.0;
    if (!gameLight) { depthStep = depthStepHeight(uv, nd.w); }
    water = max(water, mat.b * select(smoothstep(0.9, 0.98, nWorld.y), max(step(offPlane, 1.0 + depthStep * 2.0), step(600.0, nd.w)), !gameLight && u.Water.z > 0.5) * u.Weather.w);
    if (engine) { water *= 1.0 - grassMat; }
    if (u.Water.z > 2.5) {
        water = min(water, mat.b);
    } else if (u.Water.z > 1.5) {
        water *= 1.0 - smoothstep(1.05, 1.2, albedo.r / max(albedo.b, 1e-4)) * (1.0 - smoothstep(0.06, 0.15, luma(albedo)));
    }
    let seaFar = select(0.0, step(abs(world.y - u.Water.x), 1.0 + nd.w * 0.003), u.Water.z > 0.5 && u.Water.z < 1.5);
    if (nd.w > 400.0) { water = max(water, seaFar * u.Weather.w); }
    water *= waterNear(dist);
    // --- Snow on the ground ---
    var snowColour: vec3<f32>;
    var snow = snowCover(c, world, nWorld, dist, grass, emissive, water, &snowColour);
    if (snow > 0.0) { snow *= 1.0 - max(carBody(world), smallObject(world, dist)); }
    if (snow > 0.0) {
        c = mix(c, snowColour, snow);
        albedo = mix(albedo, snowColour, snow);
        wet *= 1.0 - snow;
        puddle *= 1.0 - snow;
    }
    if (!gameLight) { wet *= 1.0 - select(0.0, grassMat, mat.g < 0.275) * u.Neon.y; }
    var reflectivity = max(max(wet * mix(0.12, 0.55, flatness), puddle), water);
    var polish = saturate(u.Nature.w - 1.0);
    var dry = flatness * (1.0 - grass) * (1.0 - emissive) * (1.0 - snow);
    let dirt = smoothstep(0.3, 0.45, sat) * (1.0 - smoothstep(0.75, 0.9, sat)) * saturate((c.r - c.g) / max(c.r, 1e-3) * 8.0) *
               saturate((c.g - c.b) / max(c.r, 1e-3) * 8.0);
    dry *= saturate(1.0 - 0.85 * dirt - water * u.Water2.x) * (1.0 - grassMat);
    if (u.Wave.z > 2.5) { dry *= 1.0 - mat.b; }
    reflectivity = max(reflectivity, min(u.Nature.w, 1.0) * dry * mix(0.35, 1.0, polish));
    polish *= dry;
    var slope = vec2<f32>(0.0);
    if (reflectivity > 0.0) {
        let t = u.Proj2.z;
        var xz = world.xz;
        if (water > 0.0 && u.Water.z > 0.5) {
            var waterY: f32;
            _ = waterLevelMatch(world, &waterY);
            xz = waterSurface(rd, waterY, world).xz;
        }
        if (WEATHER && u.Weather.y > 0.0) { slope = rippleSlope(xz, t) * u.Weather.y * (puddle + water + wet * 0.25); }
        if (water > 0.0) { slope += waveSlope(xz, t, rd, dist) * water; }
        if (wet > 0.0) {
            let q = world.xz * 6.0;
            slope += (vec2<f32>(noise2(q), noise2(q + 9.7)) - 0.5) * 0.12 * wet * (1.0 - puddle);
        }
    }
    let nRefl = normalize(mix(nWorld, vec3<f32>(0.0, 1.0, 0.0), saturate(water * 2.0)) + vec3<f32>(-slope.x, 0.0, -slope.y) * (1.0 - water * u.Water2.x * 0.75));
    if (water > 0.0 && u.Wave.z < 0.5) {
        let refr = worldToViewDir(vec3<f32>(slope.x, 0.0, slope.y)).xy * vec2<f32>(1.0, -1.0) * 0.03;
        let below = toLinear(tex(s0, uv + refr).rgb) * (luma(c) / max(luma(albedo), 1e-3));
        c = mix(c, below * vec3<f32>(0.82, 0.95, 1.0), water * 0.85);
    }
    c *= mix(1.0, 0.62, wet * mix(0.4, 1.0, flatness)) * mix(1.0, 0.6, puddle) * mix(1.0, 0.55, water);
    if (u.Mat.z > 0.5) {
        var sea = mat.b;
        sea = max(sea, seaFar * saturate(nd.w / 200.0 - 1.0));
        sea = max(sea, smoothstep(1000.0, 1600.0, nd.w));
        c = mix(c, luma(c) * vec3<f32>(0.7, 0.85, 1.0), sea * 0.85);
    }

    // --- Sun and sky light ---
    let ao = mix(1.0, occ.r, u.Light.x);
    let sunVis = select(occ.g, mix(occ.g, occ.b, saturate(mat.g * 2.0 - 1.0)), engine && !gameLight);
    var shadow = 1.0;
    let skyTint = u.SkyColor.rgb / max(luma(u.SkyColor.rgb), 1e-3);
    if (u.SunView.w > 0.5) {
        let ndlRaw = dot(nLight, u.SunView.xyz);
        let ndl = saturate(ndlRaw);
        let floorUp = smoothstep(0.75, 0.92, nWorld.y);
        shadow = mix(1.0, sunVis, u.Light.z * select(mix(smoothstep(-0.1, 0.3, ndlRaw), saturate(u.SunWorld.y * 4.0), floorUp), 1.0, u.ShadowFilter.x > 0.5));
        let shadowed = (1.0 - shadow);
        c *= mix(1.0, 0.32, shadowed);
        c *= mix(vec3<f32>(1.0, 1.0, 1.0), skyTint, u.SkyColor.w * saturate(shadowed + (1.0 - ndl) * 0.35));
        let lit = ndl * shadow * daylight;
        let sunTint = u.SunColor.rgb / max(luma(u.SunColor.rgb), 1e-3);
        c *= mix(vec3<f32>(1.0, 1.0, 1.0), sunTint * 1.15, u.SunColor.w * lit);
        if (grass > 0.0) { c += c * sunTint * pow(saturate(dot(rd, u.SunWorld.xyz)), 4.0) * grass * lit * 0.6; }
        if (snow > 0.0) { c += snowSparkle(world, rd, dist, lit * u.SunColor.w) * snow; }
    }
    c *= ao;
    c *= mix(skyTint, vec3<f32>(1.0, 1.0, 1.0), mix(1.0, ao, 0.5 * u.SkyColor.w));

    if (u.Light2.x > 0.0) {
        let spill = upsampleSpill(uv, nd.w);
        let dayCut = saturate(daylight);
        c += spill * u.Light2.x * 4.0 * mix(1.0, 2.0, saturate(dist / 120.0) * (1.0 - dayCut)) * mix(1.0, 0.25, dayCut) *
             mix(0.15, 1.0, saturate(luma(c) * 5.0)) * ao * (1.0 - emissive);
    }

    var bounce = vec3<f32>(0.0);
    if (u.Volume.z > 0.0) { bounce = albedo * upsampleGI(uv, nd.w, n) * u.Volume.z * 2.5 * mix(0.5, 1.0, occ.r); }
    if (abs(mat.a - 0.625) < 0.2) {
        c = albedo;
        wet = 0.0;
        slope = vec2<f32>(0.0);
        water = 0.0;
        puddle = 0.0;
        dry = 0.0;
        bounce = vec3<f32>(0.0);
        shadow = -1.0;
    }
    return surfaceOut(vec4<f32>(c, wet), vec4<f32>(slope, water, puddle), vec4<f32>(glow, dry), vec4<f32>(bounce, shadow));
}

// tmvs.hlsl:3616 (pass B: s2/s9/s11/s13 = pass A's o0..o3)
fn lighting(uv: vec2<f32>, vpos: vec2<f32>, engine: bool, gameLight: bool) -> vec4<f32> {
    let nd = tex(s1, uv);
    let cGame = tex(s0, uv).rgb;
    var c = toLinear(cGame);
    var added = vec3<f32>(0.0);
    if (engine && u.Engine.x > 0.5) {
        let surface = toLinear(max(cGame - tex(s14, uv).rgb, vec3<f32>(0.0)));
        added = max(c - surface, vec3<f32>(0.0));
        c = surface;
    }
    let rdView = normalize(viewPosition(uv, 1.0));
    let rd = viewToWorldDir(rdView);
    let daylight = u.SunWorld.w;
    let skyAvg = tex(s4, vec2<f32>(0.5, 0.5));
    let sceneDist = select(length(viewPosition(uv, nd.w)), SKY_Z, nd.w >= SKY_Z);
    var streaks = 0.0;
    if (WEATHER && u.Weather.y > 0.0) { streaks = rainStreaks(rd, sceneDist); }
    var veil = 0.0;
    if (WEATHER && u.Snow.x > 0.0) { veil = snowVeil(rd, sceneDist); }
    let volume = volumetricLight(uv, rd, daylight);
    if (nd.w >= SKY_Z) {
        if (u.Sky.x > 0.5) {
            c = tex(s5, uv).rgb;
        } else {
            let horizon = 1.0 - saturate(rd.y * 3.0);
            var graded = mix(c, c * c / max(luma(c), 1e-3), 0.35);
            graded *= 1.0 + horizon * 0.25;
            c = mix(c, graded, u.Atmo.w);
            if (u.SunView.w > 0.5) {
                let mu = dot(rd, u.SunWorld.xyz);
                c += sunScatter(rd, u.Rays.z * 0.5) * daylight;
                let sunMu = saturate(mu);
                c += u.SunColor.rgb * (pow(sunMu, 1500.0) * 16.0 + pow(sunMu, 250.0) * 2.5) * u.Rays.z * daylight;
            }
        }
        if (u.Sky.x < 0.5) { c = mix(c, luma(c) * vec3<f32>(0.85, 0.9, 1.0), saturate(u.Sky.y * 1.6)) * mix(1.0, 0.3, u.Sky.y); }
        if (!gameLight && u.Sky.y > 0.0) {
            let haze = nightHaze(rd, daylight, skyAvg);
            c = mix(c, haze.rgb, haze.a);
        }
        if (u.Clouds.x > 0.0) {
            var cloud = tex(s6, uv);
            if (realClouds()) {
                // A tent of a texel: the march's jitter shows as a pattern along thin edges.
                let o = 0.75 / vec2<f32>(textureDimensions(s6));
                cloud = (tex(s6, uv - o) + tex(s6, uv + o) + tex(s6, uv + vec2<f32>(o.x, -o.y)) + tex(s6, uv + vec2<f32>(-o.x, o.y))) * 0.25;
            }
            let inner = vec3<f32>(0.75, 0.8, 1.0) * u.Light2.z * (1.0 - cloud.a) * 1.4;
            c = c * mix(1.0, cloud.a, u.Clouds.x) + (cloud.rgb * mix(1.0, 0.45, u.Sky.y) + inner) * u.Clouds.x;
        }
        c += vec3<f32>(0.6, 0.65, 0.85) * u.Light2.z * 0.3 * saturate(rd.y * 3.0 + 0.3);
        if (!gameLight) { c += lightningBolt(rd); }
        if (u.SunView.w > 0.5) { c += volume.rgb; }
        if (WEATHER && u.Weather.y > 0.0) { c += (skyAvg.rgb * 0.8 + 0.03) * streaks; }
        if (WEATHER && u.Snow.x > 0.0) {
            c = mix(c, snowHaze(skyAvg.rgb), saturate(u.Snow.x * 0.35) * (1.0 - saturate(rd.y * 1.5)));
            c = mix(c, snowHaze(skyAvg.rgb), veil * 0.7);
        }
        if (engine && (u.Water2.z > 0.0 || u.Sky.x < 0.5)) {
            let glareTaken = select(0.0, 1.0 - (1.0 - u.Water2.y) / u.Water2.w, u.Water2.w > 0.0);
            c += added * (1.0 + u.Rays.w * u.Engine.y) * u.Water2.w * (1.0 - glareTaken * lampCore(added));
        }
        return vec4<f32>(c, 1.0);
    }
    let l0 = tex(s2, uv);
    let l1 = tex(s9, uv);
    let l2 = tex(s11, uv);
    let l3 = tex(s13, uv);
    var nLight = nd.xyz;
    let o = u.Screen.zw * 3.0;
    for (var k = 0; k < 4; k++) {
        let dir = select(select(select(vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), k == 2), vec2<f32>(-1.0, 1.0), k == 1), vec2<f32>(1.0, 1.0), k == 0);
        let s4 = tex(s3, uv + dir * o);
        nLight += s4.xyz * select(0.0, 1.0, abs(s4.w - nd.w) < 0.02 * nd.w);
    }
    nLight = normalize(nLight);
    let nWorld = viewToWorldDir(nLight);
    let world = worldPosition(viewPosition(uv, nd.w));
    let flatness = smoothstep(0.8, 0.97, nWorld.y);
    let dist = sceneDist;
    c = l0.rgb;
    let wet = l0.a;
    let slope = l1.xy;
    let water = l1.z;
    let puddle = l1.w;
    let glow = l2.rgb;
    let dry = l2.a;
    let shadow = saturate(l3.a);
    let selfLit = select(0.0, 1.0, l3.a < -0.5);
    var polish = saturate(u.Nature.w - 1.0);
    var reflectivity = max(max(wet * mix(0.12, 0.55, flatness), puddle), water);
    let dryOnly = dry * (1.0 - max(max(wet, puddle), water)) * (1.0 - polish);
    let dryCut = dryOnly * select(0.5, 0.75, u.Nature.w < 1.0);
    reflectivity = max(reflectivity, min(u.Nature.w, 1.0) * dry * mix(0.35, 1.0, polish) * (1.0 - dryCut));
    polish *= dry;
    let nRefl = normalize(mix(nWorld, vec3<f32>(0.0, 1.0, 0.0), saturate(water * 2.0)) + vec3<f32>(-slope.x, 0.0, -slope.y) * (1.0 - water * u.Water2.x * mix(0.25, 0.95, u.Sky.y)));

    // --- Reflections ---
    if (reflectivity > 0.0) {
        let r = reflect(rd, nRefl);
        let NdotV = saturate(dot(nRefl, -rd));
        let smoothness = max(max(max(puddle, water), wet * 0.35), polish);
        let distort = worldToViewDir(vec3<f32>(slope.x, 0.0, slope.y)).xy * vec2<f32>(1.0, -1.0) * (0.04 - water * u.Water2.x * 0.03);
        var ssr = tex(s8, uv + distort);
        var soften = max(polish, wet * (1.0 - max(puddle, water)));
        if (u.Wave.z > 1.5) { soften = max(soften, water * 0.5); }
        let blurDry = max(u.Sky3.z, 0.75 * dryOnly) * dry;
        soften = max(soften, blurDry);
        if (soften > 0.0) {
            let radius = 3.0 + 22.0 * blurDry * blurDry;
            let turn = ign(vpos) * 6.2831853;
            var soft = ssr * 2.0;
            for (var k = 0; k < 8; k++) {
                let a = turn + f32(k) * 2.3999632;
                let rr = radius * sqrt((f32(k) + 0.5) / 8.0);
                soft += tex(s8, uv + vec2<f32>(cos(a), sin(a)) * rr * u.Screen.zw);
            }
            ssr = mix(ssr, soft / 10.0, soften);
        }
        ssr.a *= 1.0 - select(0.75, 0.9, u.Nature.w < 1.0) * dryOnly;
        let waterF = select(select(mix(mix(0.15, 0.02, saturate(NdotV * 1.5)), 0.4, ssr.a),
                                   max(0.02 + 0.98 * pow(1.0 - NdotV, 5.0), mix(0.04, 0.3, ssr.a)), u.Wave.z > 0.5),
                            mix(0.8, 0.12, smoothstep(0.87, 0.985, -rd.y)), u.Wave.z > 1.5);
        var F = max(0.02 + 0.98 * pow(1.0 - NdotV, 5.0), max(puddle * mix(0.1, 0.4, ssr.a), water * waterF));
        F = max(F, polish * mix(0.05, 0.55, ssr.a));
        var skyR = skyReflection(r, skyAvg, daylight);
        if (u.Sky.x > 0.5) {
            let env = tex(s7e, skyEnvUV(r));
            skyR = mix(env.rgb, skyR, env.a);
            let rv = worldToViewDir(r);
            if (rv.z > 0.01) {
                let suv = projectToUV(rv * 100.0) + distort * 2.0;
                let edge = saturate(min(min(suv.x, 1.0 - suv.x), min(suv.y, 1.0 - suv.y)) * 8.0);
                if (edge > 0.0) {
                    var sky = vec4<f32>(0.0);
                    for (var k = 0; k < 3; k++) { sky += tex(s5, suv + vec2<f32>(0.0, (f32(k) - 1.0) * 0.011)); }
                    sky /= 3.0;
                    skyR = mix(skyR, sky.rgb, saturate(sky.a) * edge * 0.7 * (1.0 - water));
                }
            }
            if (!gameLight && u.Sky.y > 0.0) {
                let haze = nightHaze(r, daylight, skyAvg);
                skyR = mix(skyR, haze.rgb, min(haze.a, saturate(1.0 - horizonGlow(r.y) * 1.3)));
            }
            skyR /= mix(1.0, 0.16, u.Sky.y);
        }
        var gameWater = water * select(1.0, 0.5 * (1.0 - u.Sky.y), u.Sky.x > 0.5);
        if (u.Wave.z > 0.5 && u.Sky.x < 0.5 && water > 0.0) {
            let rv = worldToViewDir(r);
            let suv = projectToUV(rv * 100.0);
            var edge = saturate(rv.z * 6.0) * saturate(min(min(suv.x, 1.0 - suv.x), min(suv.y, 1.0 - suv.y)) * 16.0);
            edge *= select(0.0, 1.0, tex(s1, suv).w >= SKY_Z);
            var skyS = toLinear(tex(s0, suv).rgb);
            if (realClouds()) { skyS = overSky(skyS, tex(s6, suv)); }
            if (u.Wave.z > 1.5) {
                let tuv = vec2<f32>(clamp(select(uv.x, suv.x, rv.z > 0.01), 0.05, 0.95), 0.01);
                var top = vec3<f32>(0.0);
                var n = 0.0;
                for (var k = -1; k <= 1; k++) {
                    let q = tuv + vec2<f32>(f32(k) * 0.04, 0.0);
                    let onSky = select(0.0, 1.0, tex(s1, q).w >= SKY_Z);
                    top += toLinear(tex(s0, q).rgb) * onSky;
                    n += onSky;
                }
                skyR = mix(select(skyR, top / n, n > 0.0), skyS, edge);
                gameWater = 0.35 * (1.0 - edge);
            } else {
                skyR = mix(skyR, skyS, edge);
                gameWater *= 1.0 - edge;
            }
        }
        let refl = mix(mix(skyR, toLinear(cGame), gameWater), ssr.rgb, ssr.a);
        c = mix(c, refl, saturate(F * reflectivity * mix(0.6, 1.0, smoothness)));
        if (u.SunView.w > 0.5) {
            let rough = mix(0.35, 0.05, smoothness);
            let a2 = rough * rough * rough * rough;
            let h = normalize(u.SunWorld.xyz - rd);
            let nh = saturate(dot(nRefl, h));
            let dd = nh * nh * (a2 - 1.0) + 1.0;
            let spec = min(a2 / (PI * dd * dd) * F * 0.25, 30.0) * saturate(dot(nRefl, u.SunWorld.xyz));
            c += u.SunColor.rgb * spec * reflectivity * shadow * daylight * 0.5;
        }
    }

    c = rainOnSurfaces(c, world, nWorld, dist, skyAvg.rgb * 0.8 + 0.04, puddle);

    c += l3.rgb;

    let density = (u.Atmo.x * 0.0009 + u.Snow.x * 0.005) * u.Sky3.w;
    let falloff = max(u.Atmo.y * 0.012, 1e-4);
    let camY = u.UpView.w;
    let rdy = rd.y;
    var fogAmount = density * exp(-camY * falloff) * (1.0 - exp(-dist * rdy * falloff)) / select(1e-4 * falloff, rdy * falloff, abs(rdy) > 1e-4);
    if (abs(rdy) <= 1e-4) { fogAmount = density * exp(-camY * falloff) * dist; }
    fogAmount = 1.0 - exp(-max(fogAmount, 0.0));
    var fogColor = mix(u.SkyColor.rgb * 0.7 * (0.3 + 0.7 * daylight), skyAvg.rgb, skyAvg.a * 0.75);
    fogColor = mix(fogColor, snowHaze(skyAvg.rgb), saturate(u.Snow.x * 0.6));
    if (u.SunView.w > 0.5) { fogColor += sunScatter(rd, u.Atmo.z * 0.6) * daylight * volume.a; }
    if (!gameLight && u.Sky.y > 0.0 && u.Sky.x > 0.5) {
        let haze = nightHaze(vec3<f32>(rd.x, 0.0, rd.z), daylight, skyAvg);
        fogColor = mix(fogColor, haze.rgb / mix(mix(1.0, 0.16, u.Sky.y), 1.0, selfLit), u.Sky.y);
        fogAmount = max(fogAmount, 0.6 * horizonGlow(rd.y) * smoothstep(300.0, 1500.0, dist) * u.Sky.y);
    }
    c = mix(c, fogColor, saturate(fogAmount));
    if (u.SunView.w > 0.5) { c += volume.rgb; }

    let night = u.Sky.y;
    let unlit = c;
    let moonlit = c * vec3<f32>(0.035, 0.045, 0.07) * night * (0.5 + 0.5 * saturate(nWorld.y)) * (1.0 - saturate(fogAmount));
    var lamp = 0.0;
    if (gameLight && night > 0.0 && u.Light2.y < -0.5) { lamp = lampLight(uv, dist); }
    lamp = max(lamp, selfLit);
    if (gameLight) {
        c = mix(c, luma(c) * vec3<f32>(0.55, 0.72, 1.0), night * 0.55 * (1.0 - lamp)) * mix(mix(1.0, 0.16, night), 1.0, lamp);
    } else {
        if (night > 0.0 && u.Light2.y < -0.5) { lamp = max(smoothstep(0.1, 0.45, luma(toLinear(cGame))) * 0.8, selfLit); }
        c = mix(c, luma(c) * vec3<f32>(0.55, 0.72, 1.0), night * 0.55 * (1.0 - lamp)) * mix(mix(1.0, 0.16, night), 1.0, lamp);
    }
    if (!gameLight) { c += moonlit; }
    let bh = blackHoleLight();
    if (bh.w > 0.0) {
        let bhColor = vec3<f32>(1.0, 0.8, 0.6) * bh.w;
        c += unlit * bhColor * saturate(dot(nWorld, bh.xyz) * 0.8 + 0.2) * 0.35;
        c += bhColor * pow(saturate(dot(rd, bh.xyz)), 6.0) * saturate(fogAmount * 2.0 + 0.05) * 0.4;
    }
    c += glow * (1.0 - 0.6 * saturate(fogAmount));
    if (engine) { c += added * (1.0 + u.Rays.w * u.Engine.y) * (1.0 - 0.6 * saturate(fogAmount)); }
    if (engine && u.Water2.y != 0.0) {
        let glareTaken = select(0.0, 1.0 - (1.0 - u.Water2.y) / u.Water2.w, u.Water2.w > 0.0);
        let taken = saturate(1.0 - u.Water2.w) + u.Water2.w * glareTaken * lampCore(added);
        c -= added * (1.0 + u.Rays.w * u.Engine.y) * (1.0 - 0.6 * saturate(fogAmount)) * taken;
    }
    if (u.Light2.z > 0.0) { c += (c * 2.5 + fogColor * 0.4 * fogAmount + 0.01) * vec3<f32>(0.8, 0.85, 1.0) * u.Light2.z * (0.6 + 0.4 * saturate(nWorld.y)); }

    if (WEATHER && u.Weather.y > 0.0) { c += (skyAvg.rgb * 0.8 + u.SunColor.rgb * daylight * 0.15 + 0.03) * streaks; }
    if (WEATHER && u.Snow.x > 0.0) { c = mix(c, snowHaze(skyAvg.rgb), veil * 0.7); }
    if (u.Sky.x > 0.5) {
        let edgeSky = tex(s5, uv);
        if (edgeSky.a < -0.5) { c = c * (-1.0 - edgeSky.a) + edgeSky.rgb; }
    }
    return vec4<f32>(c, 1.0);
}

// tmvs.hlsl:3980-3985
@fragment fn PS_Lighting(i: VOut) -> @location(0) vec4<f32> { return lighting(i.uv, vpos_of(i.pos), false, false); }
@fragment fn PS_LightingEngine(i: VOut) -> @location(0) vec4<f32> { return lighting(i.uv, vpos_of(i.pos), true, false); }
@fragment fn PS_LightingGameLight(i: VOut) -> @location(0) vec4<f32> { return lighting(i.uv, vpos_of(i.pos), true, true); }
@fragment fn PS_LightSurface(i: VOut) -> SurfaceOut { return lightingSurface(i.uv, vpos_of(i.pos), false, false); }
@fragment fn PS_LightSurfaceEngine(i: VOut) -> SurfaceOut { return lightingSurface(i.uv, vpos_of(i.pos), true, false); }
@fragment fn PS_LightSurfaceGameLight(i: VOut) -> SurfaceOut { return lightingSurface(i.uv, vpos_of(i.pos), true, true); }

// tmvs.hlsl:3992
@fragment fn PS_SpillDown(i_: VOut) -> @location(0) vec4<f32> {
    let uv = i_.uv;
    var sum = vec3<f32>(0.0);
    var strongest = vec3<f32>(0.0);
    var zmin = SKY_Z;
    for (var j = 0; j < 2; j++) {
        for (var i = 0; i < 2; i++) {
            let suv = uv + (vec2<f32>(f32(i), f32(j)) * 2.0 - 1.0) * u.Screen.zw;
            let c = toLinear(tex(s0, suv).rgb);
            let nd = tex(s1, suv);
            let peak = max(c.r, max(c.g, c.b));
            let sat = (peak - min(c.r, min(c.g, c.b))) / max(peak, 1e-3);
            let low = mix(0.45, 0.28, saturate((nd.w - 20.0) / 150.0));
            var e = smoothstep(0.45, 0.8, sat) * smoothstep(low, low + 0.4, peak) * select(0.0, 1.0, nd.w < SKY_Z);
            if (e > 0.0) { e *= 1.0 - onCar(worldPosition(viewPosition(suv, nd.w))); }
            sum += c * e;
            strongest = max(strongest, c * e);
            zmin = min(zmin, nd.w);
        }
    }
    return vec4<f32>(mix(sum * 0.25, strongest, 0.5), zmin);
}

// tmvs.hlsl:4024
@fragment fn PS_SpillDownEngine(i_: VOut) -> @location(0) vec4<f32> {
    let uv = i_.uv;
    var sum = vec3<f32>(0.0);
    var strongest = vec3<f32>(0.0);
    var zmin = SKY_Z;
    for (var j = 0; j < 2; j++) {
        for (var i = 0; i < 2; i++) {
            let suv = uv + (vec2<f32>(f32(i), f32(j)) * 2.0 - 1.0) * u.Screen.zw;
            let cGame = tex(s0, suv).rgb;
            var c = toLinear(cGame);
            var added = vec3<f32>(0.0);
            if (u.Engine.x > 0.5) {
                let surface = toLinear(max(cGame - tex(s14, suv).rgb, vec3<f32>(0.0)));
                added = max(c - surface, vec3<f32>(0.0));
                c = surface;
            }
            let nd = tex(s1, suv);
            var mat = vec4<f32>(0.0, 0.0, 0.0, 0.0);
            if (u.Mat.x > 0.5) { mat = tex(s13, suv); }
            let peak = max(c.r, max(c.g, c.b));
            let lamp = mat.r * saturate(peak * u.Clean.z + u.Clean.w);
            let neon = neonStripAt(suv, c, length(viewPosition(suv, nd.w)), mat) * u.Engine.w;
            var light = max(min(added * u.Water2.w, vec3<f32>(1.0)), min(c, vec3<f32>(1.0)) * max(lamp, neon)) * select(0.0, 1.0, nd.w < SKY_Z);
            let lp = max(light.r, max(light.g, light.b));
            light *= mix(0.6, 1.0, smoothstep(0.25, 0.6, (lp - min(light.r, min(light.g, light.b))) / max(lp, 1e-3)));
            sum += light;
            strongest = max(strongest, light);
            zmin = min(zmin, nd.w);
        }
    }
    return vec4<f32>(mix(sum * 0.25, strongest, 0.5), zmin);
}

// tmvs.hlsl:4064
@fragment fn PS_SpillSource(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let z = tex(s1, uv).w;
    let c = toLinear(tex(s0, uv).rgb);
    let peak = max(c.r, max(c.g, c.b));
    let sat = (peak - min(c.r, min(c.g, c.b))) / max(peak, 1e-3);
    let low = mix(0.45, 0.28, saturate((z - 20.0) / 150.0));
    var e = smoothstep(0.45, 0.8, sat) * smoothstep(low, low + 0.4, peak) * select(0.0, 1.0, z < SKY_Z);
    if (e > 0.0) { e *= 1.0 - onCar(worldPosition(viewPosition(uv, z))); }
    return vec4<f32>(c * e, 0.0);
}

// tmvs.hlsl:4078
fn spillSourceEngine(uv: vec2<f32>, neonPass: bool) -> vec4<f32> {
    let z = tex(s1, uv).w;
    let cGame = tex(s0, uv).rgb;
    var c = toLinear(cGame);
    var added = vec3<f32>(0.0);
    if (u.Engine.x > 0.5) {
        let surface = toLinear(max(cGame - tex(s14, uv).rgb, vec3<f32>(0.0)));
        added = max(c - surface, vec3<f32>(0.0));
        c = surface;
    }
    var mat = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    if (u.Mat.x > 0.5) { mat = tex(s13, uv); }
    let peak = max(c.r, max(c.g, c.b));
    let lamp = mat.r * saturate(peak * u.Clean.z + u.Clean.w);
    var neon = 0.0;
    if (!neonPass) { neon = neonStripAt(uv, c, length(viewPosition(uv, z)), mat) * u.Engine.w; }
    var light = max(min(added * u.Water2.w, vec3<f32>(1.0)), min(c, vec3<f32>(1.0)) * max(lamp, neon));
    let strips = tex(s2, uv).rgb;
    if (neonPass) { light = max(light, strips * strips * pc.Pass0.x); }
    light *= select(0.0, 1.0, z < SKY_Z);
    let lp = max(light.r, max(light.g, light.b));
    light *= mix(0.6, 1.0, smoothstep(0.25, 0.6, (lp - min(light.r, min(light.g, light.b))) / max(lp, 1e-3)));
    return vec4<f32>(light, 0.0);
}
@fragment fn PS_SpillSourceEngine(i: VOut) -> @location(0) vec4<f32> { return spillSourceEngine(i.uv, false); }
@fragment fn PS_SpillSourceNeon(i: VOut) -> @location(0) vec4<f32> { return spillSourceEngine(i.uv, true); }

// tmvs.hlsl:4112
fn neonSurface(uv: vec2<f32>) -> vec3<f32> {
    var g = tex(s0, uv).rgb;
    if (u.Engine.x > 0.5) { g = max(g - tex(s14, uv).rgb, vec3<f32>(0.0)); }
    return g;
}
fn neonStep(k: i32) -> vec2<f32> { return select(select(select(vec2<f32>(-1.0, 0.0), vec2<f32>(1.0, 0.0), k == 2), vec2<f32>(0.0, -1.0), k == 1), vec2<f32>(0.0, 1.0), k == 0); }
fn neonExcess(g: vec3<f32>) -> f32 { return max(g.b - max(g.r, g.g), 0.0); }

// tmvs.hlsl:4124
fn neonMaterialAt(uv: vec2<f32>) -> f32 { return select(0.0, 1.0, tex(s13, uv).g < 0.1); }

// tmvs.hlsl:4136
@fragment fn PS_NeonGlow(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    if (neonExcess(tex(s0, uv).rgb) <= 0.01) { return vec4<f32>(0.0); }
    var mat = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    if (u.Mat.x > 0.5) { mat = tex(s13, uv); }
    if (mat.g >= 0.1) { return vec4<f32>(0.0); }
    let z = tex(s1, uv).w;
    let dist = length(viewPosition(uv, z));
    let gp = neonSurface(uv);
    let cp = toLinear(gp);
    var glow = min(cp, vec3<f32>(1.0)) * neonStrip(cp, dist, mat);
    let exP = neonExcess(gp);
    if (exP > 0.01 && z < SKY_Z) {
        var gn: array<vec3<f32>, 4>;
        var exN: array<f32, 4>;
        var own: array<f32, 4>;
        for (var k = 0; k < 4; k++) {
            let nuv = uv + neonStep(k) * u.Screen.zw;
            gn[k] = neonSurface(nuv);
            own[k] = neonMaterialAt(nuv);
            exN[k] = neonExcess(gn[k]) * own[k];
        }
        for (var j = 0; j < 4; j++) {
            let cn = toLinear(gn[j]);
            glow = max(glow, min(cn, vec3<f32>(1.0)) * neonStrip(cn, dist, mat) * saturate(exP / max(exN[j], 1e-3)) * own[j]);
            let outside = max(exN[select(j - 1, j + 1, j % 2 == 0)], neonExcess(neonSurface(uv + neonStep(j) * 2.0 * u.Screen.zw)));
            let alone = saturate(2.0 - 3.0 * outside / max(exP + exN[j], 1e-3));
            let cs = toLinear(gp + gn[j] - min(gn[j].r, min(gn[j].g, gn[j].b)));
            glow = max(glow, min(cs, vec3<f32>(1.0)) * neonStrip(cs, dist, mat) * saturate(exP / max(exP + exN[j], 1e-3)) * alone * own[j]);
        }
        let inside = smoothstep(0.3, 0.6, min(min(exN[0], exN[1]), min(exN[2], exN[3])) / exP);
        if (inside > 0.0) { glow = max(glow, min(cp - min(cp.r, min(cp.g, cp.b)), vec3<f32>(1.0)) * neonBand(cp, dist, mat) * inside); }
    }
    return vec4<f32>(select(vec3<f32>(0.0), sqrt(glow), z < SKY_Z), 0.0);
}

// tmvs.hlsl:4186
@fragment fn PS_SpillDownSource(i_: VOut) -> @location(0) vec4<f32> {
    let uv = i_.uv;
    var sum = vec3<f32>(0.0);
    var strongest = vec3<f32>(0.0);
    var zmin = SKY_Z;
    for (var k = 0; k < 4; k++) {
        let suv = uv + (vec2<f32>(f32(k % 2), f32(k / 2)) * 2.0 - 1.0) * u.Screen.zw;
        let light = tex(s0, suv).rgb;
        sum += light;
        strongest = max(strongest, light);
        zmin = min(zmin, tex(s1, suv).w);
    }
    for (var j = 0; j < 4; j++) {
        for (var i = 0; i < 4; i++) {
            let d = vec2<f32>(f32(i), f32(j)) * 2.0 - 3.0;
            if (abs(d.x) < 2.0 && abs(d.y) < 2.0) { continue; }
            let suv = uv + d * u.Screen.zw;
            let w = select(vec2<f32>(0.5), vec2<f32>(1.0), abs(d) < vec2<f32>(2.0));
            let z = tex(s1, suv).w;
            let light = tex(s0, suv).rgb;
            strongest = max(strongest, light * (w.x * w.y * exp(-abs(z - zmin) / (0.25 * zmin + 0.5))));
        }
    }
    return vec4<f32>(mix(sum * 0.25, strongest, 0.5) * 0.93, zmin);
}

// tmvs.hlsl:4213
@fragment fn PS_SpillBlur(i_: VOut) -> @location(0) vec4<f32> {
    let uv = i_.uv;
    let center = tex(s0, uv);
    let z = min(center.a, 2000.0);
    let pxPerMetre = abs(u.Proj.y) * u.Screen.y * 0.25 * 0.5 / z;
    let stepPx = clamp(3.0 * pxPerMetre / 6.0, 1.6, 12.0);
    var sum = vec3<f32>(0.0);
    var wsum = 0.0;
    for (var i = -6; i <= 6; i++) {
        let s = tex(s0, uv + pc.Pass0.xy * f32(i) * stepPx);
        let w = exp(f32(-i * i) / 18.0) * exp(-abs(s.a - center.a) / (0.25 * z + 0.5));
        sum += s.rgb * w;
        wsum += w;
    }
    return vec4<f32>(sum / 6.4, center.a);
}

// tmvs.hlsl:4239
@fragment fn PS_SpillTemporal(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let current = tex(s0, uv);
    let z = current.a;
    if (pc.Pass0.x < 0.5 || z >= SKY_Z) { return current; }
    var prevZ: f32;
    let prevUV = reproject(worldPosition(viewPosition(uv, z)), &prevZ);
    if (any(prevUV < vec2<f32>(0.0)) || any(prevUV > vec2<f32>(1.0))) { return current; }
    var history = tex(s1, prevUV);
    let error = abs(history.a - prevZ) / max(prevZ, 0.1);
    let weight = mix(0.3, 1.0, smoothstep(0.04, 0.12, error));
    let t = u.Screen.zw * 4.0 * 1.5;
    var lo = current.rgb;
    var hi = current.rgb;
    for (var k = 0; k < 4; k++) {
        let o = select(select(select(vec2<f32>(0.0, -t.y), vec2<f32>(0.0, t.y), k == 2), vec2<f32>(-t.x, 0.0), k == 1), vec2<f32>(t.x, 0.0), k == 0);
        let n = tex(s0, uv + o).rgb;
        lo = min(lo, n);
        hi = max(hi, n);
    }
    let margin = (hi - lo) * 0.25 + current.rgb * 0.33 + 0.002;
    history = vec4<f32>(clamp(history.rgb, lo - margin, hi + margin), history.a);
    return vec4<f32>(mix(history.rgb, current.rgb, weight), z);
}

// tmvs.hlsl:4485
fn hazeAmount(rd: vec3<f32>, dist: f32) -> f32 {
    let density = (u.Atmo.x * 0.0009 + u.Snow.x * 0.005) * u.Sky3.w;
    let falloff = max(u.Atmo.y * 0.012, 1e-4);
    let base = density * exp(-u.UpView.w * falloff);
    let f = select(base * dist, base * (1.0 - exp(-dist * rd.y * falloff)) / (rd.y * falloff), abs(rd.y) > 1e-4);
    return saturate(1.0 - exp(-max(f, 0.0)));
}

// tmvs.hlsl:4495
@fragment fn PS_NeonAdd(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    var glow = tex(s0, uv).rgb;
    glow *= glow * (0.75 * pc.Pass0.x * u.Rays.w);
    let z = tex(s1, uv).w;
    let pk = max(glow.r, max(glow.g, glow.b));
    glow *= mix(0.6, 1.0, smoothstep(0.25, 0.6, (pk - min(glow.r, min(glow.g, glow.b))) / max(pk, 1e-3)));
    let v = viewPosition(uv, 1.0);
    var fog = 1.0;
    if (z < SKY_Z) { fog = hazeAmount(viewToWorldDir(normalize(v)), length(v) * z); }
    return vec4<f32>(glow * (1.0 - 0.6 * fog), 0.0);
}

// tmvs.hlsl:4515
const HEAD_SURFACE: f32 = 1.2;
const HEAD_BEAM: f32 = 90.0;
fn headSpot(q: vec3<f32>, lamp: vec3<f32>) -> f32 {
    let v = q - lamp;
    let d2 = dot(v, v);
    let cone = smoothstep(u.Head0.y, u.Head0.z, dot(v, u.Head3.xyz) * inverseSqrt(max(d2, 1e-4)));
    let r2 = d2 / (u.Head0.w * u.Head0.w);
    let reach = saturate(1.0 - r2 * r2);
    return cone * reach * reach / (1.0 + r2 * 24.0);
}
// tmvs.hlsl:4527
fn headGlare(rd: vec3<f32>, cam: vec3<f32>, lamp: vec3<f32>) -> f32 {
    let w = lamp - cam;
    let dl = length(w);
    let wd = w / dl;
    let lv = worldToViewDir(w);
    let luv = projectToUV(lv);
    var seen = 0.0;
    if (lv.z > 0.1 && all(luv > vec2<f32>(0.0)) && all(luv < vec2<f32>(1.0))) {
        seen = saturate(tex(s1, luv).w - lv.z + 1.0);
    } else {
        seen = select(0.0, 1.0, lv.z > 0.1);
    }
    let onAxis = saturate(dot(u.Head3.xyz, -wd));
    var facing = smoothstep(u.Head0.y, 1.0, onAxis);
    facing *= facing;
    let k = max(dl * 0.1, 1.0);
    let x = 1.0 - saturate(dot(rd, wd));
    let fade = mix(1.0, 0.08, smoothstep(40.0, 100.0, dl)) / (1.0 + dl * dl * 0.0004);
    let glare = exp(-x * 12000.0 * k * k) * 4.0 + 2.0 / pow(1.0 + x * 800.0 * k * k, 1.5);
    return min(glare, 8.0) * facing * seen * fade;
}
// tmvs.hlsl:4546
@fragment fn PS_Headlights(i_: VOut) -> @location(0) vec4<f32> {
    let uv = i_.uv;
    let vpos = vpos_of(i_.pos);
    let nd = tex(s1, uv);
    let rdView = normalize(viewPosition(uv, 1.0));
    let rd = viewToWorldDir(rdView);
    let cam = cameraWorld();
    let sky = nd.w >= SKY_Z;
    let dist = select(nd.w / max(rdView.z, 1e-3), 1e5, sky);
    let lampL = u.Head1.xyz;
    let lampR = u.Head2.xyz;
    var add = vec3<f32>(0.0);
    if (!sky) {
        let world = cam + rd * dist;
        let n = viewToWorldDir(nd.xyz);
        let colour = min(toLinear(tex(s0, uv).rgb), vec3<f32>(1.0));
        let albedo = sqrt(colour) * 0.65 + 0.04;
        let raise = vec3<f32>(0.0, 3.0, 0.0);
        let toL = normalize(lampL + raise - world);
        let toR = normalize(lampR + raise - world);
        let lit = headSpot(world, lampL) * (saturate(dot(n, toL)) * 0.7 + 0.3) + headSpot(world, lampR) * (saturate(dot(n, toR)) * 0.7 + 0.3);
        add = albedo * lit * HEAD_SURFACE * vec3<f32>(1.0, 0.93, 0.8) * u.Head0.x * (1.0 - 0.6 * hazeAmount(rd, dist));
    }
    let reach = min(dist, u.Head0.w * 1.2);
    let noise = ign(vpos);
    var scatter = 0.0;
    for (var i = 0; i < 16; i++) {
        let f = (f32(i) + noise) / 16.0;
        let t = f * f * reach;
        let q = cam + rd * t;
        scatter += (headSpot(q, lampL) + headSpot(q, lampR)) * (f * 2.0 * reach / 16.0);
    }
    let density = (u.Atmo.x * 0.0009 + 0.0008) * u.Sky3.w;
    let phase = henyeyGreenstein(dot(u.Head3.xyz, -rd), 0.7) * 0.9 + 0.02;
    add += scatter * density * phase * HEAD_BEAM * vec3<f32>(1.0, 0.93, 0.8) * u.Head2.w * u.Head0.x;
    add += (headGlare(rd, cam, lampL) + headGlare(rd, cam, lampR)) * vec3<f32>(1.0, 0.92, 0.8) * u.Head1.w * u.Head0.x;
    return vec4<f32>(add, 0.0);
}

// tmvs.hlsl:4592
@fragment fn PS_NeonTemporal(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let current = tex(s0, uv).rgb;
    let z = tex(s2, uv).w;
    if (pc.Pass0.x < 0.5 || z >= SKY_Z) { return vec4<f32>(current, z); }
    var prevZ: f32;
    let prevUV = reproject(worldPosition(viewPosition(uv, z)), &prevZ);
    if (any(prevUV < vec2<f32>(0.0)) || any(prevUV > vec2<f32>(1.0))) { return vec4<f32>(current, z); }
    var history = tex(s1, prevUV);
    let error = abs(history.a - prevZ) / max(prevZ, 0.1);
    let speed = length((uv - prevUV) * u.Screen.xy);
    let weight = max(mix(0.28, 1.0, smoothstep(0.04, 0.12, error)), mix(0.28, 1.0, saturate((speed - 1.0) / 7.0)));
    var lo = current;
    var hi = current;
    for (var k = 0; k < 6; k++) {
        let o = select(neonStep(k - 4) * 2.0, neonStep(k), k < 4);
        let n = tex(s0, uv + o * u.Screen.zw).rgb;
        lo = min(lo, n);
        hi = max(hi, n);
    }
    let margin = (hi - lo) * 0.25 + current * 0.33 + 0.004;
    history = vec4<f32>(clamp(history.rgb, max(lo - margin, vec3<f32>(0.0)), hi + margin), history.a);
    return vec4<f32>(sqrt(mix(history.rgb * history.rgb, current * current, weight)), z);
}

// tmvs.hlsl:4622
@fragment fn PS_LampSource(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    var sum = vec3<f32>(0.0);
    for (var j = 0; j < 2; j++) {
        for (var k = 0; k < 2; k++) {
            let suv = uv + (vec2<f32>(f32(k), f32(j)) * 2.0 - 1.0) * u.Screen.zw;
            let cGame = tex(s0, suv).rgb;
            let a = max(toLinear(cGame) - toLinear(max(cGame - tex(s14, suv).rgb, vec3<f32>(0.0))), vec3<f32>(0.0));
            sum += a * lampCore(a);
        }
    }
    let added = sum * 0.25 * (1.0 + u.Rays.w * u.Engine.y);
    let z = tex(s1, uv).w;
    let v = viewPosition(uv, 1.0);
    var fog = 0.0;
    if (z < SKY_Z) { fog = hazeAmount(viewToWorldDir(normalize(v)), length(v) * z); }
    return vec4<f32>(added * (1.0 - 0.6 * fog), luma(added) * 0.6 * fog);
}

// tmvs.hlsl:4643
@fragment fn PS_LampDown(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let t = pc.Pass0.xy;
    var r = (tex(s0, uv + t * vec2<f32>(-1.0, -1.0)) + tex(s0, uv + t * vec2<f32>(1.0, -1.0)) + tex(s0, uv + t * vec2<f32>(-1.0, 1.0)) +
             tex(s0, uv + t * vec2<f32>(1.0, 1.0))) * 0.125;
    r += (tex(s0, uv + t * vec2<f32>(-2.0, -2.0)) + tex(s0, uv + t * vec2<f32>(2.0, -2.0)) + tex(s0, uv + t * vec2<f32>(-2.0, 2.0)) +
          tex(s0, uv + t * vec2<f32>(2.0, 2.0))) * 0.03125;
    r += (tex(s0, uv + t * vec2<f32>(0.0, -2.0)) + tex(s0, uv + t * vec2<f32>(-2.0, 0.0)) + tex(s0, uv + t * vec2<f32>(2.0, 0.0)) +
          tex(s0, uv + t * vec2<f32>(0.0, 2.0))) * 0.0625;
    return r + tex(s0, uv) * 0.125;
}

// tmvs.hlsl:4657
@fragment fn PS_LampUp(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let t = pc.Pass0.xy;
    var s = tex(s0, uv + t * vec2<f32>(-1.0, -1.0)) + tex(s0, uv + t * vec2<f32>(1.0, -1.0)) + tex(s0, uv + t * vec2<f32>(-1.0, 1.0)) +
            tex(s0, uv + t * vec2<f32>(1.0, 1.0));
    s += (tex(s0, uv + t * vec2<f32>(0.0, -1.0)) + tex(s0, uv + t * vec2<f32>(-1.0, 0.0)) + tex(s0, uv + t * vec2<f32>(1.0, 0.0)) +
          tex(s0, uv + t * vec2<f32>(0.0, 1.0))) * 2.0;
    s += tex(s0, uv) * 4.0;
    return tex(s1, uv) + s / 16.0 * pc.Pass0.zzzw;
}

// ---------------------------------------------------------------------------------------------------------------
// Volumetric light shafts (half res): occluder mask then radial blur toward the sun (tmvs.hlsl:4393-4421).

// tmvs.hlsl:4396 (s0 = HDR, s1 = full normal/depth)
@fragment
fn PS_RayMask(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let z = tex(s1, uv).w;
    if (z < SKY_Z) { return vec4<f32>(0.0); }
    let rd = viewToWorldDir(normalize(viewPosition(uv, 1.0)));
    let mu = saturate(dot(rd, u.SunWorld.xyz));
    let c = tex(s0, uv).rgb;
    let window = pow(mu, 12.0) * 0.6 + pow(mu, 120.0) * 0.45;
    return vec4<f32>(min(c, vec3<f32>(1.5)) * window + u.SunColor.rgb * pow(mu, 40.0) * 0.25, 1.0);
}

// tmvs.hlsl:4407 (s0 = mask/previous blur, u_Pass0.x = step scale, u_Pass0.y = decay)
@fragment
fn PS_RayBlur(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let vpos = vpos_of(i.pos);
    let delta = (uv - u.SunScreen.xy) * pc.Pass0.x / 28.0;
    var suv = uv - delta * ign(vpos);
    var sum = vec3<f32>(0.0);
    var weight = 1.0;
    var wsum = 0.0;
    for (var k = 0; k < 28; k++) {
        sum += tex(s0, suv).rgb * weight;
        wsum += weight;
        weight *= pc.Pass0.y;
        suv -= delta;
    }
    return vec4<f32>(sum / max(wsum, 1e-3), 1.0);
}

// tmvs.hlsl:4803-4810 as a host step: PS_Final's light shafts added (blend one, one) to the lit frame before the
// packs, whose final pass leaves them to the host (s0 = shafts, s1 = full normal/depth).
@fragment
fn PS_RayAdd(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let rays = tex(s0, uv).rgb;
    let viewZ = tex(s1, uv).w;
    let reach = select(1.0 - exp(-viewZ / 150.0), 1.0, viewZ >= SKY_Z);
    return vec4<f32>(rays * u.Rays.x * u.SunScreen.z * 0.3 * reach, 0.0);
}
