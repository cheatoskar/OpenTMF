//! The TMVS register file c0..c67 for a frame: port of `Pipeline::setFrameConstants` (TMVS src/pipeline.cpp:582-852)
//! and the per-frame blocks around it (3278-3355, 3516-3521), with the inputs TMVS's own previewer has (no material
//! mask, no G-buffer, no game float image, no engine lights).

use glam::{Mat4, Vec3};
use tmf_shaderpack::{TmvsValues, weather};

/// c0..c67 are TMVS's, c68..c71 the clouds' last picture (`CloudView`).
pub(crate) const REGS: usize = 72;
pub(crate) type Regs = [[f32; 4]; REGS];

/// What the renderer knows of the frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameIn {
    /// Our right-handed view (camera looks down -z) and the reversed-depth projection.
    pub view: Mat4,
    pub proj: Mat4,
    pub cam: Vec3,
    pub size: (u32, u32),
    /// Seconds (video clock in the export).
    pub time: f32,
    /// Towards the game's sun or moon (`None`: no light).
    pub sun_dir: Option<Vec3>,
    /// EngineMoon changed the game's moon (`in.moonReplaced`).
    pub moon_replaced: bool,
    /// The game's light colour.
    pub sun_color: [f32; 3],
    /// Water heights (world y): blocks, sea; kind 1 known, 0 none (`u_Water` xyz).
    pub water: [f32; 3],
    /// Photo mode (`in.photo`).
    pub photo: bool,
    /// A tile of a large photo (`in.freeze`): the haze colour keeps its value.
    pub freeze: bool,
    /// `in.focusPoint`: the point clicked in photo mode, in uv.
    pub focus_point: Option<[f32; 2]>,
    /// EngineLights with GameHdr: the scene's additive light comes apart (`crate::added`, TMVS `in.added`).
    pub engine: bool,
    /// The scene target stores linear light (sRGB or float); else display values.
    pub linear_target: bool,
    /// The material mask is bound (`crate::matmask`, TMVS `materials` with `neonMaterials`).
    pub materials: bool,
    /// A pack reads the lamp pyramid (`lamps`): TMVS's lamp targets exist.
    pub lamps: bool,
    /// The player's car (TMVS `carPoseKnown` and its pose); `None`: the spray finds the car in the depth buffer.
    pub car: Option<CarPose>,
    /// TAA jitter of this frame's projection in uv (TMVS `in.jitter`, `g_jitterUV`); zero without TAA.
    pub jitter: [f32; 2],
    /// A replay, the replay editor or the video export (TMVS `cinematic`, plugin.cpp:6017).
    pub cinematic: bool,
    /// TMVS's water splash test (`g_dev.waterSplashTest`, plugin.cpp:5997-6001): 0 off, 1 splash, 2 splash and
    /// wake, 3 drips; a car that is not there, on the water ahead of the camera.
    pub splash_test: u8,
    /// The video export renders several samples per frame (TMVS `samplesPerFrame > 1 || subFrames`): no TAA, no
    /// screen-space motion blur (plugin.cpp:6247, 6296).
    pub supersampled: bool,
    /// The sky is a painted panorama with its own clouds, hills and trees (all but Stadium): the realistic clouds would lie
    /// over the trees, nothing tells these from the sky.
    pub painted_sky: bool,
    /// The neon trail's view and its counters of maps, race starts and respawns.
    pub trail: super::trail::TrailIn,
}

/// pipeline.h:85-95: the car's axes (unit, world) and where its tyres touch the road.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CarPose {
    pub position: Vec3,
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    /// Front axle, rear axle along forward, half the track, contact height along up.
    pub wheels: [f32; 4],
}

/// What the registers keep from frame to frame (TMVS `Pipeline` members).
#[derive(Default)]
pub(crate) struct RegState {
    pub frame: u32,
    pub(super) prev: Option<(Mat4, Mat4, Vec3)>,
    /// `m_seaLevel` once measured (`m_seaKnown`, pipeline.cpp:4511-4517).
    pub sea: Option<f32>,
    bolt_slot: i32,
    bolt_azimuth: f32,
}

fn smoothstepf(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// config.cpp:527
pub(crate) fn mood_is_night(c: [f32; 3]) -> bool {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2] < 0.5
}

/// pipeline.h:217
pub(crate) fn black_hole_lights(s: &TmvsValues) -> bool {
    let m = s.get("SkyMode") as i32;
    (m == 3 || m == 5) && s.get("SkyEffectSize") > 0.0
}

/// pipeline.h:211
pub(crate) fn sky_replaces_sun(s: &TmvsValues) -> bool {
    let m = s.get("SkyMode") as i32;
    (m >= 2 && m != 5) || ((m == 3 || m == 5) && s.get("SkyEffectSize") > 0.0)
}

/// The look draws the whole sky itself. Its `skyCoverage` keeps thin dark lines of the game's sky (cables), and between
/// the improved look's stars it finds such lines: a dark frame around every star.
pub(crate) fn own_sky(s: &TmvsValues) -> bool {
    s.get("SkyMode") >= 1.0
}

/// The look draws a sky (SkyMode) or volumetric clouds of its own, and GameSkyClouds does not keep the game's.
pub(crate) fn own_clouds(s: &TmvsValues) -> bool {
    (s.get("SkyMode") >= 1.0 || s.get("VolumetricClouds") > 0.0) && s.get("GameSkyClouds") <= 0.5
}

/// The look has volumetric clouds in fair weather (of TMVS's own looks: Vibrant and Realistic); `PS_Clouds` stays for rain,
/// storm and snow. 0 is off, whoever sets it: the look, the player or TMVS's automatic quality (`realclouds.h`).
fn fair_weather(s: &TmvsValues) -> bool {
    s.get("SkyMode") < 1.0 && s.get("VolumetricClouds") > 0.0 && ["Rain", "Snow", "SnowCover", "Lightning"].iter().all(|k| s.get(k) <= 0.0)
}

/// They are the realistic ones; with `RealisticClouds` off the plain layer, for slower graphics cards.
pub(crate) fn real_clouds(s: &TmvsValues) -> bool {
    s.get("RealisticClouds") > 0.5 && fair_weather(s)
}

/// Strength of the realistic clouds: solid from the middle of the slider on, TMVS's 0.2 to 0.5 would leave a pale veil.
fn cloud_strength(v: f32) -> f32 {
    1.0 - (1.0 - v.clamp(0.0, 1.0)).powi(6)
}

/// The realistic clouds' layer and their wind time (`cloudShape`'s wind, in units of the improved look's).
pub(crate) fn cloud_layer(s: &TmvsValues, sun: Option<Vec3>, time: f32) -> (crate::skyclouds::Layer, f32) {
    let h = s.get("CloudHeight");
    let low = sun.map_or(0.0, |d| 1.0 - crate::skyclouds::smoothstep(0.25, 0.55, d.normalize_or_zero().y));
    let layer = crate::skyclouds::Layer { coverage: s.get("CloudCoverage") + 0.05, base: h, thick: (h * 0.75).clamp(500.0, 1800.0), gap: 0.3 * low };
    (layer, time * (1.0 + s.get("Wind") * 10.0))
}

/// pipeline.cpp:571
pub(crate) fn black_hole_direction(s: &TmvsValues) -> [f32; 3] {
    let az = s.get("BlackHoleAzimuth").to_radians();
    let el = s.get("BlackHoleElevation").to_radians();
    let rot = s.get("SkyRotation").to_radians();
    let d = [az.sin() * el.cos(), el.sin(), az.cos() * el.cos()];
    [rot.cos() * d[0] - rot.sin() * d[2], d[1], rot.sin() * d[0] + rot.cos() * d[2]]
}

/// The direction towards the sun TMVS lights with: the look's own (SunElevation) or the game's (plugin.cpp:896).
pub(crate) fn sun_direction(s: &TmvsValues, game: Option<Vec3>) -> Option<Vec3> {
    let el_deg = s.get("SunElevation");
    if el_deg >= 0.0 {
        let el = el_deg.to_radians();
        let mut az = s.get("SunAzimuth").to_radians();
        if s.get("SunAzimuth") < 0.0 {
            az = 0.0;
            if let Some(g) = game {
                let (x, z) = (g.x, g.z);
                if x * x + z * z > 1e-8 {
                    az = z.atan2(x);
                }
            }
        }
        return Some(Vec3::new(el.cos() * az.cos(), el.sin(), el.cos() * az.sin()));
    }
    game
}

/// TMVS's view basis from ours: x right, y up, z forward (left-handed, as the game's D3D view).
pub(crate) struct TmvsView {
    pub right: Vec3,
    pub up: Vec3,
    pub fwd: Vec3,
    /// P00, P11, P20, P21 of the game's row-vector projection.
    pub proj: [f32; 4],
}

pub(crate) fn tmvs_view(view: &Mat4, proj: &Mat4) -> TmvsView {
    let r = view.row(0).truncate();
    let u = view.row(1).truncate();
    let b = view.row(2).truncate();
    TmvsView { right: r, up: u, fwd: -b, proj: [proj.x_axis.x, proj.y_axis.y, -proj.z_axis.x, -proj.z_axis.y] }
}

/// The light the shadows follow (c7 xyz as `frame_regs` sets it); `None` where c6.w is 0 (no light known).
pub(crate) fn light_world(s: &TmvsValues, sun_dir: Option<Vec3>) -> Option<Vec3> {
    let black_hole = black_hole_lights(s);
    let game_sun = sun_direction(s, sun_dir);
    let sw = if black_hole { Vec3::from_array(black_hole_direction(s)) } else { game_sun.unwrap_or(Vec3::ZERO) };
    let len = sw.length();
    let sky_mode = s.get("SkyMode") as i32;
    let night_sky = sky_mode >= 2 && sky_mode != 5;
    let known = black_hole || (game_sun.is_some() && len > 1e-5 && !night_sky);
    known.then(|| if len > 1e-5 { sw / len } else { sw })
}

/// pipeline.cpp:582-852 (setFrameConstants) plus 3278-3355 and 3516-3521.
/// pipeline.cpp:3329: the lamp glare and haze run.
pub(crate) fn lamp_light(s: &TmvsValues, inp: &FrameIn) -> bool {
    inp.engine && inp.lamps && (s.get("LampGlare") > 0.0 || s.get("LampHaze") > 0.0)
}

/// pipeline.cpp:3310: the neon strips' glow by coverage (PS_NeonGlow), with the strips known by their material.
pub(crate) fn neon_pass(s: &TmvsValues, inp: &FrameIn) -> bool {
    inp.engine && inp.materials && s.get("BorderGlow") > 0.0 && s.get("Quality") as i32 >= 2
}

pub(crate) fn frame_regs(s: &TmvsValues, inp: &FrameIn, st: &mut RegState, ao_strength: f32, god_rays: f32, god_ray_decay: f32) -> Regs {
    let mut c: Regs = [[0.0; 4]; REGS];
    let tv = tmvs_view(&inp.view, &inp.proj);
    let axes = [tv.right, tv.up, tv.fwd];
    let p = tv.proj;
    let (w, h) = (inp.size.0.max(1) as f32, inp.size.1.max(1) as f32);
    c[0] = [w, h, 1.0 / w, 1.0 / h];
    c[1] = p;
    // Deviation (tmvs.hlsl:120): linearDepth of our reversed depth reads x = proj z_axis.z, y = proj w_axis.z.
    c[2] = [inp.proj.z_axis.z, inp.proj.w_axis.z, inp.time, (st.frame % 1024) as f32];
    let cam = inp.cam;
    // c3..c5: the view's axes in the world (viewToWorldDir = x c3 + y c4 + z c5), w the camera.
    for i in 0..3 {
        c[3 + i] = [axes[i].x, axes[i].y, axes[i].z, cam[i]];
    }

    let sky_mode = s.get("SkyMode") as i32;
    let black_hole = black_hole_lights(s);
    let hole = black_hole_direction(s);
    c[40] = [hole[0], hole[1], hole[2], if black_hole { s.get("SkyEffectSize") } else { 0.0 }];

    let game_sun = sun_direction(s, inp.sun_dir);
    let mut sw = game_sun.map_or([0.0; 3], |d| d.to_array());
    if black_hole {
        sw = hole;
    }
    let len = (sw[0] * sw[0] + sw[1] * sw[1] + sw[2] * sw[2]).sqrt();
    if len > 1e-5 {
        sw = sw.map(|v| v / len);
    }
    let swv = Vec3::from_array(sw);
    let sv = [swv.dot(axes[0]), swv.dot(axes[1]), swv.dot(axes[2])];
    let ring_world = sky_mode == 5;
    let night_sky = sky_mode >= 2 && !ring_world;
    let map_night = mood_is_night(inp.sun_color);
    let game_night = map_night && !black_hole;
    let sun_known = black_hole || (game_sun.is_some() && len > 1e-5 && !night_sky);
    let size = s.get("SkyEffectSize");
    let daylight = if black_hole {
        f32::min(0.3 + 0.12 * size, 1.0)
    } else {
        smoothstepf(-0.08, 0.18, sw[1]) * if game_night { 0.35 } else { 1.0 }
    };
    c[6] = [sv[0], sv[1], sv[2], f32::from(u8::from(sun_known))];
    c[7] = [sw[0], sw[1], sw[2], if sun_known { daylight } else { 1.0 }];

    let (mut sun_fade, mut in_front, mut su, mut sv2) = (0.0, 0.0, 0.5, -1.0);
    if sun_known && sv[2] > 0.05 {
        let ndc_x = sv[0] * p[0] / sv[2] + p[2];
        let ndc_y = sv[1] * p[1] / sv[2] + p[3];
        su = ndc_x * 0.5 + 0.5;
        sv2 = 0.5 - ndc_y * 0.5;
        let edge = f32::min(f32::min(su + 0.3, 1.3 - su), f32::min(sv2 + 0.3, 1.3 - sv2));
        sun_fade = smoothstepf(0.0, 0.3, edge) * smoothstepf(0.05, 0.3, sv[2]) * if game_night { 0.0 } else { daylight };
        in_front = 1.0;
    }
    c[8] = [su, sv2, sun_fade, in_front];

    let game_c = inp.sun_color;
    let preset = s.color("SunColor");
    let game_luma = 0.2126 * game_c[0] + 0.7152 * game_c[1] + 0.0722 * game_c[2];
    let preset_luma = 0.2126 * preset[0] + 0.7152 * preset[1] + 0.0722 * preset[2];
    let wgt = if game_luma > 1e-3 { s.get("GameSunColor") } else { 0.0 };
    for i in 0..3 {
        let game = if game_luma > 1e-3 { game_c[i] * preset_luma / game_luma } else { preset[i] };
        c[9][i] = preset[i] + (game - preset[i]) * wgt;
    }
    if black_hole {
        let disk = [1.0, 0.8, 0.6];
        for i in 0..3 {
            c[9][i] = disk[i] * preset_luma / 0.83;
        }
    }
    c[9][3] = s.get("SunLight");
    let sky = s.color("SkyColor");
    c[10] = [sky[0], sky[1], sky[2], s.get("AmbientTint")];

    c[11] = [ao_strength, s.get("AORadius"), s.get("ShadowStrength"), s.get("ShadowLength")];
    c[12] = [s.get("FogDensity"), s.get("FogHeightFalloff"), s.get("FogSunScatter"), s.get("SkyEnhance")];
    c[13] = [god_rays, god_ray_decay, s.get("SunGlow"), s.get("HighlightBoost")];
    // c14-c18 (bloom, grade, post) belong to the pack's screen passes; neutral here.
    c[15] = [1.0, 0.0, 1.0, 1.0];
    c[16] = [0.0, 0.0, 0.0, 0.0];
    c[17] = [0.0, 1.0, 1.0, 0.0];
    c[19] = [axes[0][1], axes[1][1], axes[2][1], cam.y];

    c[20][0] = sky_mode as f32;
    let depth = s.get("NightDepth").clamp(0.0, 1.0);
    let night_on_night = 0.15 + 0.8 * depth;
    let night_on_day = f32::min(0.9 + 0.2 * depth, 1.0);
    let sky_night = s.get("SkyNight");
    c[20][1] = if sky_night >= 0.0 {
        sky_night
    } else if night_sky {
        if black_hole {
            0.35
        } else if map_night {
            night_on_night
        } else {
            night_on_day
        }
    } else if ring_world && !map_night {
        0.35
    } else {
        0.0
    };
    c[20][2] = s.get("SkyRotation").to_radians();
    c[20][3] = s.get("SkyBrightness");
    c[21] = [s.get("CloudAmount"), s.get("StarAmount"), size, s.get("PlanetSize")];

    let q = (s.get("Quality") as i32).clamp(0, 2) as usize;
    c[22] = [[6.0, 10.0, 16.0][q], [10.0, 16.0, 24.0][q], [12.0, 16.0, 22.0][q], [12.0, 18.0, 24.0][q]];

    let water_look = s.get("WaterLook") as i32;
    c[23] = [s.get("Wetness"), s.get("Rain"), s.get("Puddles"), if water_look != 0 { 0.0 } else { s.get("WaterSurfaces") }];
    // Motion blur is for watching (plugin.cpp:6251-6254); the export's sub-frames are its own (6296).
    let watching = inp.cinematic || inp.photo || s.get("CinematicOnlyInReplays") <= 0.5;
    c[24] = [if watching && !inp.supersampled { s.get("MotionBlur") } else { 0.0 }, 0.0, s.get("FocusDistance"), 12.0];
    c[25] = [s.get("GrassDetail"), s.get("MowingStripes"), s.get("Wind"), s.get("Reflections")];
    let ch = s.get("CloudHeight");
    c[26] = [s.get("VolumetricClouds"), s.get("CloudCoverage"), ch, (ch * 0.6).clamp(400.0, 1500.0)];
    if fair_weather(s) && inp.painted_sky {
        c[26][0] = 0.0;
    } else if real_clouds(s) {
        let (l, wind) = cloud_layer(s, game_sun, inp.time);
        c[26] = [cloud_strength(s.get("VolumetricClouds")), l.coverage, l.base, l.thick];
        c[62] = [1.0, wind, l.gap, 0.0];
    }
    c[27] = [s.get("PlanetType"), s.get("PlanetView"), s.get("PlanetAzimuth").to_radians(), s.get("PlanetElevation").to_radians()];

    // Previous camera (world -> previous view columns, previous projection).
    let temporal_valid = st.prev.is_some();
    let (pv, pp, pc) = st.prev.unwrap_or((inp.view, inp.proj, cam));
    let ptv = tmvs_view(&pv, &pp);
    let paxes = [ptv.right, ptv.up, ptv.fwd];
    for j in 0..3 {
        c[28 + j] = [paxes[j].x, paxes[j].y, paxes[j].z, -paxes[j].dot(pc)];
    }
    c[31] = ptv.proj;
    st.prev = Some((inp.view, inp.proj, cam));

    // c35 (height map), c34.w, c37.x, c47-c57: height::Height::plan.
    c[35][3] = s.get("LongShadowRange");
    c[36][0] = s.get("NeonLight");
    c[36][1] = if map_night || inp.moon_replaced { -1.0 } else if game_sun.is_some() && len > 1e-5 { 1.0 } else { 0.0 };
    let lightning = s.get("Lightning");
    c[36][2] = weather::lightning_flash(inp.time, lightning);
    c[36][3] = -1.0;
    if let Some(strike) = weather::current_strike(inp.time, lightning) {
        if strike.slot != st.bolt_slot {
            st.bolt_slot = strike.slot;
            // View forward (world x, z): V[2], V[10].
            st.bolt_azimuth = tv.fwd.x.atan2(tv.fwd.z) + strike.side * 1.6;
            st.bolt_azimuth = (st.bolt_azimuth + std::f32::consts::TAU * 2.0) % std::f32::consts::TAU;
        }
        c[36][3] = st.bolt_azimuth + 7.0 * (strike.distance * 50.0 + 0.5).floor();
    }

    // pipeline.cpp:813-822: the measured sea when the game reports none; Stadium water blocks only on the water
    // material while the mask exists (3).
    let measured = inp.water[2] >= 0.0 && inp.water[2] < 0.5 && st.sea.is_some();
    let sea = st.sea.unwrap_or(0.0);
    let mut kind = if measured { 1.0 } else { inp.water[2] };
    if kind > 1.5 && inp.materials {
        kind = 3.0;
    }
    c[38] = [if measured { sea } else { inp.water[0] }, if measured { sea } else { inp.water[1] }, kind, if inp.photo { 3.0 } else { 1.0 }];
    let wind = s.get("Wind");
    let drift = [1.0 + wind * 7.0, 0.5 + wind * 3.0];
    let dl = (drift[0] * drift[0] + drift[1] * drift[1]).sqrt();
    c[39] = [s.get("Snow"), s.get("SnowCover"), drift[0] / dl, drift[1] / dl];
    let lens_drops = s.get("LensDrops") > 0.5;
    c[41] = [s.get("AuroraSpeed"), if lens_drops { f32::min(s.get("Snow"), 1.5) } else { 0.0 }, s.get("ReflectionBlur"), 1.0 / s.get("HazeDistance").max(0.1)];
    // c61 (pipeline.cpp:830-838): SkyColorDrop, the clear sky's colours as for a lower sun.
    if s.get("SkyColorDrop") > 0.0 && s.get("SkyMode") as i32 == 1 && sun_known {
        let sun_degrees = sw[1].clamp(-1.0, 1.0).asin().to_degrees();
        let sky_degrees = f32::max(sun_degrees - s.get("SkyColorDrop"), f32::min(sun_degrees, 8.0));
        c[61] = [sky_degrees.to_radians().sin() + 2.0, 0.0, 0.0, 0.0];
    }
    // c43: the last write of setFrameConstants (sunOut): u_Sky.y and the game's sun direction.
    let g = inp.sun_dir.map_or([0.0; 3], |d| d.normalize_or_zero().to_array());
    c[43] = [c[20][1], g[0], g[1], g[2]];

    // 3278-3337. Without `inp.engine` no float image and no engine lights (TMVS's previewer). With the mask the neon
    // strips are known by their material (neonMaterials: our materials' texture names are known).
    // EngineLights and CleanHighlights are on (settings.h:36-37, no host keys). Without a pack reading `lamps` the
    // lamps keep their core, as in TMVS when its lamp targets fail (3329).
    let engine = inp.engine;
    let game_sky_out = if sky_replaces_sun(s) && s.get("GameSkyClouds") <= 0.5 { 1.0 } else { 0.0 };
    let mat = if inp.materials { 1.0 } else { 0.0 };
    c[44] = [mat, 0.0, game_sky_out, 0.5];
    c[45] = [8.0, if engine { 1.0 } else { 0.0 }, if engine { 2.5 } else { 0.0 }, -1.0];
    c[58] = [mat, 0.0, 0.0, 0.0];
    let neon_pass = neon_pass(s, inp);
    c[46] = [if engine { 1.0 } else { 0.0 }, 0.5, if engine { 0.0 } else { 1.0 }, if neon_pass { 0.0 } else { s.get("BorderGlow") }];
    let water_known = inp.water[2] > 0.5 || (inp.water[2] >= 0.0 && st.sea.is_some());
    let floodlights = if engine { s.get("Floodlights").max(0.0) } else { 1.0 };
    let glare_taken = if lamp_light(s, inp) { s.get("LampGlare").clamp(0.0, 1.0) } else { 0.0 };
    let lamp_core = floodlights * (1.0 - glare_taken);
    let lamp_sky = if (s.get("LampSkyHalos") > 0.5 || s.get("SkyMode") > 0.0) && engine && (sky_replaces_sun(s) || map_night) { 1.0 } else { 0.0 };
    c[51] = [if s.get("CleanWater") > 0.5 && water_known { 1.0 } else { 0.0 }, 1.0 - lamp_core, lamp_sky, floodlights];
    let pools = inp.water[2] > 1.5;
    c[59] = [if pools { 0.3 } else { 0.9 }, if pools { 0.25 } else { 0.7 }, if water_look != 0 { 3.0 } else { 0.0 }, if pools { 0.4 } else { 1.0 }];
    c[60] = [if s.get("ShadowFilter") > 0.5 { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0];
    let taa = s.get("TAA") > 0.5;
    // 3509-3511.
    c[34] = [f32::from(u8::from(taa)), f32::from(u8::from(temporal_valid)), if taa { (st.frame % 64) as f32 } else { 0.0 }, 0.0];
    // 3598-3599.
    let gi = s.get("GlobalIllumination");
    let lens = if s.get("LensDrops") > 0.5 { s.get("Rain").min(1.0) } else { 0.0 };
    c[37] = [0.0, 150.0, if gi > 0.0 { gi } else { 0.0 }, lens];
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_sky_or_clouds_replace_the_games() {
        let hidden = |set: &[(&str, f32)]| {
            let mut t = TmvsValues::default();
            for (k, v) in set {
                t.set(k, [*v, 0.0, 0.0, 0.0]);
            }
            own_clouds(&t)
        };
        assert!(!hidden(&[("SkyMode", 0.0), ("VolumetricClouds", 0.0)]));
        assert!(hidden(&[("SkyMode", 1.0), ("VolumetricClouds", 0.0)]));
        assert!(hidden(&[("SkyMode", 0.0), ("VolumetricClouds", 0.5)]));
        assert!(!hidden(&[("SkyMode", 2.0), ("GameSkyClouds", 1.0)]));
        let real = |set: &[(&str, f32)]| {
            let mut t = TmvsValues::default();
            set.iter().for_each(|(k, v)| t.set(k, [*v, 0.0, 0.0, 0.0]));
            real_clouds(&t)
        };
        assert!(real(&[("SkyMode", 0.0), ("VolumetricClouds", 0.35)]));
        // The slider at 0 and the automatic quality (autoquality.cpp:66) send the same value.
        assert!(!real(&[("SkyMode", 0.0), ("VolumetricClouds", 0.0)]));
        assert!(!hidden(&[("SkyMode", 0.0), ("VolumetricClouds", 0.0)]), "without own clouds the game's stay");
        assert!(!real(&[("SkyMode", 2.0), ("VolumetricClouds", 0.35)]));
        let plain = [("SkyMode", 0.0), ("VolumetricClouds", 0.35), ("RealisticClouds", 0.0)];
        assert!(!real(&plain) && hidden(&plain), "the plain layer instead");
        assert!(!real(&[("SkyMode", 0.0), ("VolumetricClouds", 0.35), ("Rain", 0.5)]));
    }

    #[test]
    fn view_basis_and_projection_match_ours() {
        let view = glam::camera::rh::view::look_at_mat4(Vec3::new(10.0, 5.0, 3.0), Vec3::new(30.0, 2.0, 40.0), Vec3::Y);
        let rz = Mat4::from_cols(glam::Vec4::X, glam::Vec4::Y, glam::Vec4::new(0.0, 0.0, -1.0, 0.0), glam::Vec4::new(0.0, 0.0, 1.0, 1.0));
        let proj = rz * glam::camera::rh::proj::directx::perspective(1.0, 16.0 / 9.0, 0.5, 6000.0);
        let tv = tmvs_view(&view, &proj);
        let p = Vec3::new(25.0, 4.0, 30.0);
        let v = view.transform_point3(p);
        let tz = -v.z;
        // TMVS ndc of a view point against ours.
        let clip = proj * v.extend(1.0);
        let ours = clip.truncate().truncate() / clip.w;
        let vt = p - Vec3::new(10.0, 5.0, 3.0);
        let (x, y, z) = (vt.dot(tv.right), vt.dot(tv.up), vt.dot(tv.fwd));
        assert!((z - tz).abs() < 1e-4);
        let ndc = [x * tv.proj[0] / z + tv.proj[2], y * tv.proj[1] / z + tv.proj[3]];
        assert!((ndc[0] - ours.x).abs() < 1e-5 && (ndc[1] - ours.y).abs() < 1e-5, "{ndc:?} {ours}");
        // linearDepth of our reversed depth.
        let d = clip.z / clip.w;
        let lin = proj.w_axis.z / (d + proj.z_axis.z);
        assert!((lin - z).abs() < 1e-4 * z, "{lin} {z}");
    }
}
