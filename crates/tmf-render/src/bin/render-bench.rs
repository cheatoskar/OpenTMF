//! Benchmarks tmf-render on a synthetic scene or (feature `fv`) the real C15-Speed track.
//!
//! Offscreen by default with at most `--latency` frames in flight like a swapchain; frame time is
//! the interval between completed frames. `--screenshot` captures only our own render target.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Quat, Vec3, Vec4};
use tmf_render::{
    Camera, DebugView, DrawMode, DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass,
    NoTextures, SceneRenderer, Settings, TextureQuality, TextureSource,
};
use tmf_scene::RenderScene;

#[derive(Clone, Debug)]
struct Args {
    frames: usize,
    warmup: usize,
    width: u32,
    height: u32,
    msaa: u32,
    aniso: u16,
    mode: DrawMode,
    backend: wgpu::Backends,
    window: bool,
    screenshot: Option<PathBuf>,
    /// `--dump-hdr`: the screenshot frame's float game image as TMVS's capture format (`TMH1`).
    dump_hdr: Option<PathBuf>,
    shot_at: f32,
    debug: DebugView,
    textures: bool,
    fog: bool,
    post_fx: bool,
    backdrop_blur: f32,
    lightmap: bool,
    tex_delay_ms: u64,
    quality: TextureQuality,
    cull: bool,
    indirect_validation: bool,
    latency: usize,
    fv: bool,
    packs: Option<PathBuf>,
    replay: Option<PathBuf>,
    dump_materials: Option<PathBuf>,
    dump_vcolor: bool,
    dump_tex: Option<String>,
    linear: bool,
    no_lightmap: bool,
    lightmap_corpora: Option<PathBuf>,
    lightmap_force: bool,
    mood: Option<String>,
    tmcap: Option<PathBuf>,
    tmcap_input: bool,
    /// With `--tmcap-input`: the car's position and forward, as `tmvs_preview --carpose` places it.
    tmcap_car: Option<[[f32; 3]; 2]>,
    /// The car drives during the frames: metres a frame straight to `tmcap_car`, or the replay's last seconds.
    car_drive: Option<f32>,
    frame_log: Option<PathBuf>,
    /// Screenshot camera: eye and look-at point.
    shot_cam: Option<(Vec3, Vec3)>,
    cam_shift: Vec3,
    shot_fov: f32,
    block_flares: bool,
    cam_far: Option<f32>,
    /// Fixed animation time (flags, water) in seconds.
    anim_time: Option<f64>,
    /// `--anim-fps`: rate of the clock that leads up to the fixed time (0: the time stands still).
    anim_fps: f64,
    start_lights: tmf_render::StartLights,
    particles: bool,
    shot_time: Option<f32>,
    car_time: Option<f32>,
    car_pos: Option<Vec3>,
    ghost_time: Option<f32>,
    opponent_time: Option<f32>,
    car_spawn_rest: bool,
    no_headlight: bool,
    no_car: bool,
    water_splash_test: u8,
    letterbox: Option<(f32, f32)>,
    car_skin: Option<PathBuf>,
    car_skin_api: Option<PathBuf>,
    media: Option<String>,
    video: Option<PathBuf>,
    video_size: (u32, u32),
    video_fps: u32,
    video_secs: f64,
    video_from: f64,
    video_ss: u32,
    video_hdr: bool,
    /// Mix the replay's sound into the video (`--video-audio`), volumes master,engine,effects,music.
    video_audio: bool,
    video_vol: [f32; 4],
    video_horn: Option<PathBuf>,
    /// Time sub-steps per frame (`--video-mb K`), 0 = no motion blur.
    video_mb: u32,
    /// Stop (and remove the partial file) when a line `cancel` arrives on stdin or stdin closes.
    video_stdin_cancel: bool,
    /// Encoder settings (`--video-codec`, `--video-quality`, ...), applied over `ExportSettings::default()`.
    #[cfg(feature = "video")]
    video_enc: VideoEnc,
    ab: Vec<u32>,
    /// `--ab` values are improved-look masks (`IMPROVED_*`) instead of debug features.
    ab_improved: bool,
    /// `--improved <mask>`: effects of the improved look (31 = all).
    improved: u32,
    /// `--shader-pack <dir>` (docs/PLUGIN-API.md 8), its look, level, frame mode and single values.
    shader_pack: Option<PathBuf>,
    /// `--shader-packs <file>`: the client's running packs with their values (`tmf_shaderpack::write_packs`).
    shader_packs: Option<PathBuf>,
    shader_look: Option<String>,
    shader_level: Option<String>,
    shader_mode: u32,
    shader_set: Vec<(String, String)>,
    shader_set_shot: Vec<(String, String)>,
    /// `--tmvs-timing`: GPU time per pass of the TMVS chain.
    tmvs_timing: bool,
    /// Part of the drive (`--ab-range a,b`, 0..1) the `--ab` blocks run over.
    ab_range: (f32, f32),
    features: u32,
    /// `--shader high|medium|low|off`: RenderQuality::shader_quality.
    shader: tmf_render::QualityLevel,
}

impl Default for Args {
    fn default() -> Self {
        Args {
            frames: 2000,
            warmup: 200,
            width: 1920,
            height: 1080,
            msaa: 4,
            aniso: 16,
            mode: DrawMode::Indirect,
            backend: wgpu::Backends::VULKAN | wgpu::Backends::DX12 | wgpu::Backends::METAL,
            window: false,
            screenshot: None,
            dump_hdr: None,
            shot_at: 0.3,
            debug: DebugView::None,
            textures: true,
            fog: true,
            post_fx: false,
            backdrop_blur: 0.0,
            lightmap: false,
            tex_delay_ms: 0,
            quality: TextureQuality::Full,
            cull: true,
            indirect_validation: false,
            latency: 2,
            fv: false,
            packs: None,
            replay: None,
            dump_materials: None,
            dump_vcolor: false,
            dump_tex: None,
            linear: false,
            no_lightmap: false,
            lightmap_corpora: None,
            lightmap_force: false,
            mood: None,
            tmcap: None,
            tmcap_input: false,
            tmcap_car: None,
            car_drive: None,
            frame_log: None,
            shot_cam: None,
            cam_shift: Vec3::ZERO,
            shot_fov: 70.0,
            block_flares: true,
            cam_far: None,
            anim_time: None,
            anim_fps: 60.0,
            start_lights: tmf_render::StartLights::default(),
            particles: false,
            shot_time: None,
            car_time: None,
            car_pos: None,
            ghost_time: None,
            opponent_time: None,
            car_spawn_rest: false,
            no_headlight: false,
            no_car: false,
            water_splash_test: 0,
            letterbox: None,
            car_skin: None,
            car_skin_api: None,
            media: None,
            video: None,
            video_size: (1280, 720),
            video_fps: 30,
            video_secs: 2.0,
            video_from: 0.0,
            video_ss: 1,
            video_hdr: false,
            video_audio: false,
            video_vol: [0.8, 0.9, 1.0, 0.5],
            video_horn: None,
            video_mb: 0,
            video_stdin_cancel: false,
            #[cfg(feature = "video")]
            video_enc: VideoEnc::default(),
            ab: Vec::new(),
            ab_improved: false,
            improved: 0,
            shader_pack: None,
            shader_packs: None,
            shader_look: None,
            shader_level: None,
            shader_mode: 0,
            shader_set: Vec::new(),
            shader_set_shot: Vec::new(),
            tmvs_timing: false,
            ab_range: (0.0, 1.0),
            features: 0,
            shader: tmf_render::QualityLevel::High,
        }
    }
}

const HELP: &str = "render-bench [options]
  --frames N            Measured frames (2000)     --warmup N    Warm-up frames (200)
  --size WxH            Resolution (1920x1080)     --msaa 1|2|4|8 (4)   --aniso 1..16 (16)
  --mode direct|indirect|bundles                   --backend dx12|vulkan|metal|auto
  --window              own window instead of offscreen
  --dump-hdr <file>     with --screenshot: the float game image (TMVS GameHdr) as TMH1 (w, h u32, RGBA half)
  --screenshot <png>    save an image of the own rendering; --shot-at 0..1 (position along the drive)
  --debug albedo|light|class|wire                  --no-textures  --no-fog  --postfx  --backdrop-blur S  --no-cull
  --lightmap            synthetic test lightmap  --tex-delay ms (artificial load time per texture)
  --quality full|half|quarter                      --latency N (frames in flight, 2)
  --indirect-validation keep wgpu validation of the indirect draws on
  --linear              compute in linear space instead of gamma space
  --fv --packs <path> --replay <path>   real track (feature fv)
  --dump-materials <tsv>                Write material paths and classes of the scene
  --dump-tex <folder>,<path>,...        Write textures (first level) as PNG (diagnostic)
  --no-lightmap         do not apply the original lightmap (--fv)
  --lightmap-corpora <tsv>  Corpus table instead of the shim data (diagnostic only)
  --lightmap-force      apply rectangles even if the grid does not match the cache
  --mood sunrise|day|sunset|night  force the mood (otherwise from the replay, feature pak)
  --cam-shift x,y,z     shift the camera by metres (world); --cam-far <m>: projection with near 0.2 and this far plane
  --frame-log <csv>     frame time per frame (index, path position 0..1, ms) of the measurement
  --tmcap <file>        camera and projection of the screenshot from a TMVS capture (header TMC2); its time
                        is the animation time unless --anim-time is given; its sun is printed beside ours
  --tmcap-input         the TMVS chain reads the capture itself instead of our frame: its .hdr16, .add16, depth,
                        .mat, sun and light colour (as TMVS's tmvs_preview; --size must be the capture's)
  --tmcap-car x,y,z:x,y,z  with --tmcap-input: position and forward of the car (as tmvs_preview --carpose; for
                        CarHeadlights; default: no car)
  --car-drive <v>       the car drives during the frames (NeonTrail): v metres a frame to --tmcap-car, else the
                        replay up to --car-time at v frames a second (with --anim-fps v)
  --shot-cam x,y,z:x,y,z  camera of the screenshot: eye and target point
  --shot-fov <deg>      vertical field of view of --shot-cam (70)
  --no-block-flares     without the lens flares of the block lights (on as in the client)
  --anim-time <s>       animation time (flags, water, TMVS) of the screenshot; the frames before it run on a clock
                        of --anim-fps N frames per second (60; 0: the time stands still)
  --start-lights off|red|yellow|green  lit lens of the start lights (default green)
                        (.Challenge.Gbx instead of replay: car stands at the start, 3 s drive without input)
  --particles           smoke and spark probe at the target point in the screenshot (particle API)
  --shot-time <s>       position along the drive in seconds instead of --shot-at
  --car-time <s>        car pose in the screenshot from this second of the drive (comparison with captures)
  --car-pos x,y,z       the car at rest there in the screenshot, turned as at the start (water)
  --ghost-time <s>      also the car at this second of the drive as the player's own best-run ghost (glass look)
  --opponent-time <s>   also the car at this second of the drive as an opponent (solid)
  --letterbox T,B       scene only between the bars (fractions of the image height top/bottom), rest black
  --no-headlight        headlight projector off (comparison only)
  --no-car              do not draw the car, headlight stays (cockpit view like the client: CAM3_INTERNAL)
  --car-spawn-rest      car at rest at the start (countdown): pose of pose 0, height/wheels from 0.12 s
  --car-skin <zip>      skin zip (Diffuse.dds) for the car (--fv)
  --media <fx>          MediaTracker probe: fade=0.4,sat=-1,contrast=0.3,bloom=1,tri (comma list, screenshot only)
  --car-skin-api <zip>  like --car-skin, but at run time via SceneRenderer::set_car_skin (car painter preview)
  --video <mp4|folder>  export a video via tmf-video (feature video): --video-size WxH (1280x720)
                        --video-fps N (30) --video-secs S (2) --video-from S (0) --video-ss n (1)
                        --video-hdr (Rgba16F linear instead of Rgba8)
                        --video-audio (mix the sound offline) --video-vol master,engine,effects,music (0.8,0.9,1,0.5)
                        --video-horn <wav> (own horn) --video-mb K (motion blur, K time steps)
                        --video-stdin-cancel (a line 'cancel' on stdin or EOF aborts)
                        --video-codec h264|hevc|av1 --video-quality 0-100 (80) --video-bitrate Mbit/s
                        --video-effort fast|balanced|best --video-10bit --video-shutter deg (360)
                        --video-encoder hw|sw|<ffmpeg name> --video-ffmpeg <exe> --video-linear (8-bit samples
                        averaged in light) --video-cpu (average and convert on the CPU) --video-no-dither
                        --video-aspect 1|2 (crop to 2:1 or 2.39:1) --video-codec-fallback (HEVC, then H.264 if the codec has no encoder)
  --features N          shader switches (bits) for all frames (profiling/experiments)
  --ab a,b,...          alternate shader switches (bits) block-wise, GPU time per switch (profiling)
  --shader-pack <dir>   shader pack (plugin.json with a shader section): --shader-look <name> --shader-level <level>
                        --shader-mode N (frame.mode.x: 0 race, 1 replay, 3 video) --shader-set Key=Value,...
                        --shader-packs <file> the client's running packs with their values
                        --shader-set-shot Key=Value,... from the screenshot on, the loaded pack stays
                        --water-splash-test N (TMVS splash test on the water ahead: 1 splash, 2 wake, 3 drips)
  --tmvs-timing         GPU time per pass of the TMVS chain (TIMESTAMP_QUERY; reports unsupported otherwise)
  --ab-range a,b        run the --ab blocks over this part of the drive only (0..1, e.g. 0.75,0.9 the StadiumA1 hall)";

fn parse_args() -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{k}: value missing"));
        match k.as_str() {
            "--frames" => a.frames = val()?.parse().map_err(|e| format!("{e}"))?,
            "--warmup" => a.warmup = val()?.parse().map_err(|e| format!("{e}"))?,
            "--size" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or("--size BxH")?;
                a.width = w.parse().map_err(|e| format!("{e}"))?;
                a.height = h.parse().map_err(|e| format!("{e}"))?;
            }
            "--msaa" => a.msaa = val()?.parse().map_err(|e| format!("{e}"))?,
            "--aniso" => a.aniso = val()?.parse().map_err(|e| format!("{e}"))?,
            "--mode" => {
                a.mode = match val()?.as_str() {
                    "direct" => DrawMode::Direct,
                    "indirect" => DrawMode::Indirect,
                    "bundles" => DrawMode::Bundles,
                    m => return Err(format!("unknown mode {m}")),
                }
            }
            "--backend" => {
                a.backend = match val()?.as_str() {
                    "dx12" => wgpu::Backends::DX12,
                    "vulkan" => wgpu::Backends::VULKAN,
                    "metal" => wgpu::Backends::METAL,
                    _ => wgpu::Backends::VULKAN | wgpu::Backends::DX12 | wgpu::Backends::METAL,
                }
            }
            "--window" => a.window = true,
            "--screenshot" => a.screenshot = Some(val()?.into()),
            "--dump-hdr" => a.dump_hdr = Some(val()?.into()),
            "--shot-at" => a.shot_at = val()?.parse().map_err(|e| format!("{e}"))?,
            "--debug" => {
                a.debug = match val()?.as_str() {
                    "albedo" => DebugView::Albedo,
                    "light" => DebugView::Lighting,
                    "class" => DebugView::MaterialClass,
                    "wire" => DebugView::Wireframe,
                    "matid" => DebugView::MaterialId,
                    "lm" => DebugView::TrackLightmap,
                    "lighting" => DebugView::LightingMap,
                    "occ" => DebugView::LightingOcc,
                    "amb" => DebugView::Ambient,
                    "spec" => DebugView::Specular,
                    "normal" => DebugView::Normal,
                    _ => DebugView::None,
                }
            }
            "--no-textures" => a.textures = false,
            "--no-fog" => a.fog = false,
            "--postfx" => a.post_fx = true,
            "--backdrop-blur" => a.backdrop_blur = val()?.parse().map_err(|e| format!("{e}"))?,
            "--no-cull" => a.cull = false,
            "--lightmap" => a.lightmap = true,
            "--tex-delay" => a.tex_delay_ms = val()?.parse().map_err(|e| format!("{e}"))?,
            "--quality" => {
                a.quality = match val()?.as_str() {
                    "half" => TextureQuality::Half,
                    "quarter" => TextureQuality::Quarter,
                    _ => TextureQuality::Full,
                }
            }
            "--latency" => a.latency = val()?.parse::<usize>().map_err(|e| format!("{e}"))?.max(1),
            "--indirect-validation" => a.indirect_validation = true,
            "--linear" => a.linear = true,
            "--fv" => a.fv = true,
            "--packs" => a.packs = Some(val()?.into()),
            "--replay" => a.replay = Some(val()?.into()),
            "--dump-materials" => a.dump_materials = Some(val()?.into()),
            "--dump-vcolor" => a.dump_vcolor = true,
            "--dump-tex" => a.dump_tex = Some(val()?),
            "--no-lightmap" => a.no_lightmap = true,
            "--lightmap-corpora" => a.lightmap_corpora = Some(val()?.into()),
            "--lightmap-force" => a.lightmap_force = true,
            "--mood" => a.mood = Some(val()?),
            "--tmcap" => a.tmcap = Some(val()?.into()),
            "--tmcap-input" => a.tmcap_input = true,
            "--car-drive" => a.car_drive = Some(val()?.parse().map_err(|e| format!("--car-drive: {e}"))?),
            "--tmcap-car" => {
                let v = val()?;
                let n: Vec<f32> = v.split([',', ':']).map(|x| x.parse().map_err(|e| format!("--tmcap-car {v}: {e}"))).collect::<Result<_, _>>()?;
                let [px, py, pz, fx, fy, fz] = n[..] else { return Err(format!("--tmcap-car {v}: x,y,z:fx,fy,fz")) };
                a.tmcap_car = Some([[px, py, pz], [fx, fy, fz]]);
            }
            "--frame-log" => a.frame_log = Some(val()?.into()),
            "--anim-time" => a.anim_time = Some(val()?.parse().map_err(|e| format!("--anim-time: {e}"))?),
            "--anim-fps" => a.anim_fps = val()?.parse::<f64>().map_err(|e| format!("--anim-fps: {e}"))?.max(0.0),
            "--start-lights" => {
                a.start_lights = match val()?.as_str() {
                    "off" => tmf_render::StartLights::Off,
                    "red" => tmf_render::StartLights::Red,
                    "yellow" => tmf_render::StartLights::Yellow,
                    _ => tmf_render::StartLights::Green,
                }
            }
            "--shot-cam" => {
                let v = val()?;
                let p = |s: &str| -> Result<Vec3, String> {
                    let c: Vec<f32> = s.split(',').map(|x| x.trim().parse::<f32>().map_err(|e| format!("--shot-cam: {e}"))).collect::<Result<_, _>>()?;
                    if c.len() != 3 {
                        return Err("--shot-cam x,y,z:x,y,z".into());
                    }
                    Ok(Vec3::new(c[0], c[1], c[2]))
                };
                let (e, l) = v.split_once(':').ok_or("--shot-cam x,y,z:x,y,z")?;
                a.shot_cam = Some((p(e)?, p(l)?));
            }
            "--cam-shift" => {
                let v: Vec<f32> = val()?.split(',').map(|x| x.trim().parse::<f32>().map_err(|e| format!("--cam-shift: {e}"))).collect::<Result<_, _>>()?;
                if v.len() != 3 {
                    return Err("--cam-shift x,y,z (m, world)".into());
                }
                a.cam_shift = Vec3::new(v[0], v[1], v[2]);
            }
            "--shot-fov" => a.shot_fov = val()?.parse().map_err(|e| format!("--shot-fov: {e}"))?,
            "--block-flares" => a.block_flares = true,
            "--no-block-flares" => a.block_flares = false,
            "--cam-far" => a.cam_far = Some(val()?.parse().map_err(|e| format!("{e}"))?),
            "--particles" => a.particles = true,
            "--shot-time" => a.shot_time = Some(val()?.parse().map_err(|e| format!("{e}"))?),
            "--car-time" => a.car_time = Some(val()?.parse().map_err(|e| format!("{e}"))?),
            "--car-pos" => {
                let v: Vec<f32> = val()?.split(',').map(|x| x.trim().parse::<f32>().map_err(|e| format!("--car-pos: {e}"))).collect::<Result<_, _>>()?;
                a.car_pos = Some(Vec3::from_slice(v.get(..3).ok_or("--car-pos x,y,z")?));
            }
            "--ghost-time" => a.ghost_time = Some(val()?.parse().map_err(|e| format!("{e}"))?),
            "--opponent-time" => a.opponent_time = Some(val()?.parse().map_err(|e| format!("{e}"))?),
            "--car-spawn-rest" => a.car_spawn_rest = true,
            "--no-headlight" => a.no_headlight = true,
            "--no-car" => a.no_car = true,
            "--water-splash-test" => a.water_splash_test = val()?.parse().map_err(|e| format!("--water-splash-test: {e}"))?,
            "--letterbox" => {
                let v = val()?;
                let (t, b) = v.split_once(',').ok_or("--letterbox top,bottom")?;
                a.letterbox = Some((t.parse().map_err(|e| format!("{e}"))?, b.parse().map_err(|e| format!("{e}"))?));
            }
            "--car-skin" => a.car_skin = Some(val()?.into()),
            "--car-skin-api" => a.car_skin_api = Some(val()?.into()),
            "--media" => a.media = Some(val()?),
            "--video" => a.video = Some(val()?.into()),
            "--video-size" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or("--video-size BxH")?;
                a.video_size = (w.parse().map_err(|e| format!("{e}"))?, h.parse().map_err(|e| format!("{e}"))?);
            }
            "--video-fps" => a.video_fps = val()?.parse().map_err(|e| format!("{e}"))?,
            "--video-secs" => a.video_secs = val()?.parse().map_err(|e| format!("{e}"))?,
            "--video-from" => a.video_from = val()?.parse().map_err(|e| format!("{e}"))?,
            "--video-ss" => a.video_ss = val()?.parse().map_err(|e| format!("{e}"))?,
            "--video-hdr" => a.video_hdr = true,
            "--video-audio" => a.video_audio = true,
            "--video-vol" => {
                let v = val()?;
                let p: Vec<f32> = v.split(',').map(|x| x.trim().parse::<f32>().map_err(|e| format!("--video-vol: {e}"))).collect::<Result<_, _>>()?;
                a.video_vol = p.try_into().map_err(|_| "--video-vol master,engine,effects,music".to_string())?;
            }
            "--video-horn" => a.video_horn = Some(val()?.into()),
            "--video-mb" => a.video_mb = val()?.parse().map_err(|e| format!("{e}"))?,
            "--video-stdin-cancel" => a.video_stdin_cancel = true,
            #[cfg(feature = "video")]
            k if k.starts_with("--video-") => a.video_enc.parse(k, &mut val)?,
            "--features" => a.features = val()?.parse().map_err(|e| format!("{e}"))?,
            "--shader" => {
                use tmf_render::QualityLevel as L;
                a.shader = match val()?.as_str() {
                    "medium" => L::Medium,
                    "low" => L::Low,
                    "off" => L::Off,
                    _ => L::High,
                }
            }
            "--ab-range" => {
                let v = val()?;
                let (x, y) = v.split_once(',').ok_or("--ab-range a,b")?;
                a.ab_range = (x.parse().map_err(|e| format!("--ab-range: {e}"))?, y.parse().map_err(|e| format!("--ab-range: {e}"))?);
            }
            "--improved" => a.improved = val()?.parse().map_err(|e| format!("{e}"))?,
            "--shader-pack" => a.shader_pack = Some(val()?.into()),
            "--shader-packs" => a.shader_packs = Some(val()?.into()),
            "--shader-look" => a.shader_look = Some(val()?),
            "--shader-level" => a.shader_level = Some(val()?),
            "--shader-mode" => a.shader_mode = val()?.parse().map_err(|e| format!("--shader-mode: {e}"))?,
            "--shader-set" | "--shader-set-shot" => {
                let first = k == "--shader-set";
                for kv in val()?.split(',') {
                    let (k, v) = kv.split_once('=').ok_or("--shader-set Key=Value,...")?;
                    let list = if first { &mut a.shader_set } else { &mut a.shader_set_shot };
                    list.push((k.trim().to_string(), v.trim().to_string()));
                }
            }
            "--ab-improved" => a.ab_improved = true,
            "--tmvs-timing" => a.tmvs_timing = true,
            "--ab" => {
                a.ab = val()?.split(',').map(|v| v.parse::<u32>().map_err(|e| format!("--ab: {e}"))).collect::<Result<_, _>>()?
            }
            "-h" | "--help" => return Err(HELP.into()),
            _ => return Err(format!("unknown: {k}\n{HELP}")),
        }
    }
    Ok(a)
}

/// `--shader-pack`: loads the pack with its look and single values and makes it active.
fn apply_shader_pack(r: &mut SceneRenderer, a: &Args) -> Result<Option<tmf_render::ActivePack>, String> {
    if let Some(file) = &a.shader_packs {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let list = tmf_render::shaderpack::read_packs(&text).map_err(|e| format!("shader packs: {e}"))?;
        for (p, _) in &list {
            println!("Shader pack {} {}", p.id, p.version);
        }
        let failed = r.set_shader_packs(list.into_iter().map(|(p, state)| tmf_render::ActivePack { pack: Arc::new(p), state }).collect());
        return match failed.first() {
            Some((id, e)) => Err(format!("shader pack {id}: {e}")),
            None => Ok(None),
        };
    }
    let Some(dir) = &a.shader_pack else { return Ok(None) };
    let pack = tmf_render::shaderpack::Pack::load(dir, None).map_err(|e| format!("shader pack: {e}"))?;
    for w in &pack.warnings {
        println!("shader pack: {w}");
    }
    let mut st = pack.default_state();
    if let Some(look) = a.shader_look.clone().or_else(|| pack.looks.default.clone()) {
        let path = pack.look_path(&look, a.shader_level.as_deref()).ok_or_else(|| format!("shader look {look} not found"))?;
        let unknown = pack.load_look(&mut st, &path)?;
        println!("Shader look {} ({} keys not in the pack)", path.display(), unknown.len());
    }
    let set = tmf_render::shaderpack::Look { entries: a.shader_set.clone(), ..Default::default() };
    for k in pack.apply_look(&mut st, &set) {
        println!("--shader-set: {k} not in the pack");
    }
    r.set_shader_frame_mode(a.shader_mode);
    r.set_tmvs_timing(a.tmvs_timing);
    r.set_water_splash_test(a.water_splash_test);
    let pack = tmf_render::ActivePack { pack: Arc::new(pack), state: st };
    let failed = r.set_shader_packs(vec![pack.clone()]);
    match failed.first() {
        Some((id, e)) => Err(format!("shader pack {id}: {e}")),
        None => Ok(Some(pack)),
    }
}

/// Pose index (50 Hz) at which the replay car has settled on the start block.
const SETTLED_POSE: usize = 6;

#[derive(Clone)]
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
struct CarPose {
    car: tmf_scene::CarState,
    ellipsoids: Vec<tmf_scene::Ellipsoid>,
    wheels: Option<[tmf_scene::WheelState; 4]>,
}

/// Dynamic meshes registered with the renderer.
struct Dyn {
    sphere: DynamicMeshId,
    car: Option<tmf_render::CarHandle>,
}

fn register_dynamic(r: &mut SceneRenderer, car: Option<&tmf_scene::CarModel>) -> Dyn {
    let sphere = r.add_dynamic_mesh(
        &tmf_render::synth::sphere_mesh(12, 24),
        DynamicMaterial {
            class: MaterialClass::Opaque,
            color: [1.0; 4],
            texture: None,
        },
    );
    let car = car
        .map(|m| r.add_car_model(m))
        .filter(|h| h.part_count() > 0);
    Dyn { sphere, car }
}

#[derive(Clone)]
enum Path {
    Orbit {
        center: Vec3,
        radius: Vec3,
    },
    #[cfg_attr(not(feature = "fv"), allow(dead_code))]
    Car {
        poses: Vec<CarPose>,
    },
}

impl Path {
    fn camera(&self, t: f32, aspect: f32) -> Camera {
        let fov = 70f32.to_radians();
        match self {
            Path::Orbit { center, radius } => {
                let a = t * std::f32::consts::TAU;
                let eye = *center
                    + Vec3::new(a.cos() * radius.x * 0.8, radius.y, a.sin() * radius.z * 0.8);
                let ahead = *center
                    + Vec3::new(
                        (a + 0.15).cos() * radius.x * 0.8,
                        0.0,
                        (a + 0.15).sin() * radius.z * 0.8,
                    );
                Camera::look_at(eye, ahead, fov, aspect, 0.3, 6000.0)
            }
            Path::Car { poses } => Self::chase_camera(&Self::pose(poses, t).car, aspect),
        }
    }

    fn chase_camera(c: &tmf_scene::CarState, aspect: f32) -> Camera {
        let p = Vec3::from_array(c.position);
        let q = Quat::from_array(c.rotation).normalize();
        let fwd = (q * Vec3::Z).with_y(0.0).normalize_or(Vec3::Z);
        let eye = p - fwd * 7.0 + Vec3::Y * 2.4;
        Camera::look_at(eye, p + Vec3::Y * 1.0, 70f32.to_radians(), aspect, 0.3, 6000.0)
    }

    /// Car pose at race time `s`, blended between the 20 ms poses: video frame times fall between them
    /// and the unblended poses would stutter.
    #[cfg_attr(not(feature = "video"), allow(dead_code))]
    fn blended(&self, s: f64) -> CarPose {
        let Path::Car { poses } = self else { unreachable!("blended is for car paths") };
        let f = (s * 50.0).max(0.0);
        let i = (f as usize).min(poses.len() - 1);
        let (p0, p1) = (&poses[i], &poses[(i + 1).min(poses.len() - 1)]);
        let k = (f - i as f64).clamp(0.0, 1.0) as f32;
        let mut p = p0.clone();
        let lerp3 = |a: [f32; 3], b: [f32; 3]| Vec3::from_array(a).lerp(Vec3::from_array(b), k).to_array();
        p.car.position = lerp3(p0.car.position, p1.car.position);
        p.car.linear_velocity = lerp3(p0.car.linear_velocity, p1.car.linear_velocity);
        p.car.rotation = Quat::from_array(p0.car.rotation).normalize().slerp(Quat::from_array(p1.car.rotation).normalize(), k).to_array();
        if let (Some(w), Some(w1)) = (p.wheels.as_mut(), p1.wheels) {
            for (w, w1) in w.iter_mut().zip(w1) {
                let turn = (w1.spin - w.spin + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                w.spin = (w.spin + turn * k).rem_euclid(std::f32::consts::TAU);
                w.steer += (w1.steer - w.steer) * k;
                w.suspension += (w1.suspension - w.suspension) * k;
            }
        }
        for (e, e1) in p.ellipsoids.iter_mut().zip(&p1.ellipsoids) {
            e.center = lerp3(e.center, e1.center);
            e.rotation = Quat::from_array(e.rotation).normalize().slerp(Quat::from_array(e1.rotation).normalize(), k).to_array();
        }
        p
    }

    /// Path parameter of a race time (poses every 20 ms from the start).
    fn at_seconds(&self, s: f32) -> f32 {
        match self {
            Path::Car { poses } if poses.len() > 1 => (s * 50.0 / (poses.len() - 1) as f32).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    /// The car resting at the start during the countdown: the
    /// replay's first pose still hovers 19 cm high and from 0.1 s on it rolls forward, so x/z and
    /// rotation come from pose 0, height and suspension from the settled pose at 0.12 s.
    fn spawn_rest(&self) -> Option<CarPose> {
        let Path::Car { poses } = self else { return None };
        let (first, settled) = (poses.first()?, poses.get(SETTLED_POSE).or(poses.last())?);
        let mut p = first.clone();
        let dy = settled.car.position[1] - first.car.position[1];
        p.car.position[1] = settled.car.position[1];
        p.car.linear_velocity = [0.0; 3];
        p.car.angular_velocity = [0.0; 3];
        p.car.wheel_contact = settled.car.wheel_contact;
        if let (Some(w), Some(sw)) = (p.wheels.as_mut(), settled.wheels) {
            for (w, sw) in w.iter_mut().zip(sw) {
                w.suspension = sw.suspension;
            }
        }
        for e in &mut p.ellipsoids {
            e.center[1] += dy;
        }
        Some(p)
    }

    fn pose(poses: &[CarPose], t: f32) -> &CarPose {
        &poses[((t.clamp(0.0, 1.0) * (poses.len() - 1) as f32) as usize).min(poses.len() - 1)]
    }

    fn car_pose(&self, t: f32) -> Option<&CarPose> {
        match self {
            Path::Car { poses } => Some(Self::pose(poses, t)),
            Path::Orbit { .. } => None,
        }
    }

    fn dynamic(&self, t: f32, d: &Dyn) -> Vec<DynamicObject> {
        let sphere = d.sphere;
        match self {
            Path::Orbit { center, radius } => {
                let a = t * std::f32::consts::TAU + 0.05;
                let p = *center
                    + Vec3::new(
                        a.cos() * radius.x * 0.8,
                        radius.y - 2.0,
                        a.sin() * radius.z * 0.8,
                    );
                vec![DynamicObject {
                    mesh: sphere,
                    transform: Mat4::from_scale_rotation_translation(
                        Vec3::new(1.0, 0.6, 2.0),
                        Quat::IDENTITY,
                        p,
                    ),
                    tint: [1.0, 0.2, 0.4, 1.0],
                }]
            }
            Path::Car { poses } => Self::pose_objects(Self::pose(poses, t), d),
        }
    }

    fn pose_objects(pose: &CarPose, d: &Dyn) -> Vec<DynamicObject> {
        if let Some(car) = &d.car {
            let mut out = Vec::new();
            car.objects(&pose.car, pose.wheels, [1.0; 4], &mut out);
            return out;
        }
        const COLORS: [[f32; 4]; 4] = [
            [1.0, 0.1, 0.45, 1.0],
            [0.1, 0.8, 1.0, 1.0],
            [1.0, 0.85, 0.1, 1.0],
            [0.3, 1.0, 0.2, 1.0],
        ];
        pose.ellipsoids
            .iter()
            .enumerate()
            .map(|(i, e)| DynamicObject {
                mesh: d.sphere,
                transform: Mat4::from_scale_rotation_translation(
                    Vec3::from_array(e.radii),
                    Quat::from_array(e.rotation).normalize(),
                    Vec3::from_array(e.center),
                ),
                tint: COLORS[i % 4],
            })
            .collect()
    }
}

struct Loaded {
    scene: RenderScene,
    source: Arc<dyn TextureSource>,
    path: Path,
    label: String,
    car: Option<tmf_scene::CarModel>,
    lightmap: Option<(tmf_render::SceneExtras, tmf_render::LightmapData)>,
    mood: Option<tmf_mood::MoodParams>,
    /// Texture sets per mesh (`RenderSceneExtras::mesh_uv_sets`, else `mesh_uv1` as set 1).
    uv_sets: Option<Vec<Vec<Vec<[f32; 2]>>>>,
    sprites: Vec<tmf_scene::SpriteBatch>,
    linked: Vec<tmf_scene::LinkedSolid>,
    /// Block of every instance (`tmf_render::block_order`).
    blocks: Vec<u32>,
    block_lights: Vec<tmf_render::blocklight::BlockLight>,
    block_flares: Vec<tmf_render::blocklight::BlockFlare>,
    /// Block skins of the map (`tmf_bink::map::map_skins`).
    skins: Option<Arc<tmf_bink::MapSkins>>,
    /// Physics state per 10 ms tick for the video's sound (only with `--video-audio`).
    #[cfg(all(feature = "video", feature = "fv"))]
    audio_ticks: Vec<tmf_render::video_audio::AudioTick>,
}

fn upload_scene(r: &mut SceneRenderer, loaded: &Loaded, a: &Args) -> Result<(), String> {
    r.set_mood(loaded.mood.as_ref());
    if let Some(sets) = &loaded.uv_sets {
        r.set_mesh_uv_sets(sets.clone());
    }
    r.set_sprites(loaded.sprites.clone());
    r.set_linked_solids(loaded.linked.clone());
    r.set_instance_blocks(loaded.blocks.clone());
    r.set_block_lights(loaded.block_lights.clone());
    r.set_block_skins(loaded.skins.clone());
    if a.block_flares {
        r.set_block_flares(loaded.block_flares.clone());
    }
    let lm = if a.lightmap {
        Some(tmf_render::synth::lightmap(&loaded.scene))
    } else {
        loaded.lightmap.clone()
    };
    match lm {
        Some((extras, lm)) => {
            r.load_scene_with(&loaded.scene, Arc::clone(&loaded.source), &extras);
            r.set_lightmap(Some(&lm))?;
        }
        None => r.load_scene(&loaded.scene, Arc::clone(&loaded.source)),
    }
    if std::env::var_os("TMF_DUMP_ENV").is_some() {
        println!("Environment: {:#?}", r.env);
    }
    Ok(())
}

/// Mood of the replay (or `--mood`), read from the packs; `None` keeps the renderer's estimate.
#[cfg(feature = "pak")]
fn load_mood(a: &Args, packs: Option<&std::path::Path>) -> Option<tmf_mood::MoodParams> {
    use tmf_mood::{read, Mood};
    let set = match tmf_pak::PackSet::open(packs?) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Mood: paks not readable ({e}), estimated values");
            return None;
        }
    };
    let ident = a
        .replay
        .as_deref()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| tmf_mood::ident::ident_of_file(&b).ok());
    let env = ident.as_ref().map_or("Stadium".to_string(), |i| i.environment.clone());
    let mood = match (&a.mood, &ident) {
        (Some(m), _) => Mood::from_decoration(m),
        (None, Some(i)) => Mood::from_decoration(&i.decoration),
        (None, None) => None,
    }?;
    let (p, notes) = read::read_mood(&set, &env, mood);
    let read = p.table().iter().filter(|(_, _, s)| s.is_read()).count();
    println!("Mood: {env} {mood} (x = {:.3}), {read}/{} values read from the packs or reproduced", p.day_x.value, p.table().len());
    for n in notes {
        println!("Mood: {n}");
    }
    Some(p)
}

#[cfg(not(feature = "pak"))]
fn load_mood(_: &Args, _: Option<&std::path::Path>) -> Option<tmf_mood::MoodParams> {
    None
}

/// Camera of a TMVS capture: "TMC2", u16 width, u16 height, u32, then the D3D view matrix
/// (row-major, row vectors) and projection. TM's projection mirrors x, which matches our
/// right-handed look-at with the same forward and up.
/// What a TMVS capture holds besides its camera (src/framecap.cpp, tools/opentmf/tmcap.py): towards the sun (w > 0.5:
/// known), the frame's time in seconds, the sun colour (w > 0.5: known).
struct TmcapLight {
    size: (u32, u32),
    sun: [f32; 4],
    time: f32,
    sun_color: [f32; 4],
}

fn tmcap_light(path: &std::path::Path) -> Result<TmcapLight, String> {
    use std::io::Read;
    let mut b = [0u8; 176];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut b)).map_err(|e| format!("{}: {e}", path.display()))?;
    if &b[..4] != b"TMC2" {
        return Err(format!("{}: no TMC2 header", path.display()));
    }
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    Ok(TmcapLight {
        size: (u(4), u(8)),
        sun: [f(140), f(144), f(148), f(152)],
        time: f(156),
        sun_color: [f(160), f(164), f(168), f(172)],
    })
}

fn tmcap_camera(path: &std::path::Path, aspect: f32) -> Result<Camera, String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if b.len() < 12 + 32 * 4 || &b[..4] != b"TMC2" {
        return Err(format!("{}: no TMC2 header", path.display()));
    }
    let f = |i: usize| f32::from_le_bytes(b[12 + i * 4..16 + i * 4].try_into().unwrap());
    let row = |r: usize| Vec3::new(f(r * 4), f(r * 4 + 1), f(r * 4 + 2));
    let t = row(3);
    let eye = Vec3::new(-t.dot(row(0)), -t.dot(row(1)), -t.dot(row(2)));
    let up = Vec3::new(f(1), f(5), f(9));
    let fwd = Vec3::new(f(2), f(6), f(10));
    let fov_y = 2.0 * (1.0 / f(16 + 5)).atan();
    let near = -f(16 + 14);
    Ok(Camera {
        view: glam::camera::rh::view::look_at_mat4(eye, eye + fwd, up),
        proj: glam::camera::rh::proj::directx::perspective(fov_y, aspect, near.max(0.05), 6000.0),
        position: eye,
    })
}

fn load_synthetic(a: &Args) -> Loaded {
    let t0 = Instant::now();
    let scene = tmf_render::synth::scene(tmf_render::synth::SynthParams::default());
    let (center, radius) = tmf_render::synth::scene_center();
    println!(
        "Synthetic scene built in {:.0} ms",
        t0.elapsed().as_secs_f64() * 1e3
    );
    let mut label = "synthetic".to_string();
    let source: Arc<dyn TextureSource> = if !a.textures {
        Arc::new(NoTextures)
    } else if let Some(packs) = a.packs.as_deref().filter(|_| !a.fv) {
        match real_textures(packs) {
            Ok(s) => {
                label = "synthetic, real Stadium textures".into();
                s
            }
            Err(e) => {
                eprintln!("Real textures unavailable ({e}), using synthetic ones");
                Arc::new(tmf_render::synth::SynthTextures {
                    delay: Duration::from_millis(a.tex_delay_ms),
                })
            }
        }
    } else {
        Arc::new(tmf_render::synth::SynthTextures {
            delay: Duration::from_millis(a.tex_delay_ms),
        })
    };
    Loaded {
        scene,
        source,
        path: Path::Orbit { center, radius },
        label,
        car: None,
        lightmap: None,
        mood: load_mood(a, a.packs.as_deref()),
        uv_sets: None,
        sprites: Vec::new(),
        linked: Vec::new(),
        blocks: Vec::new(),
        block_lights: Vec::new(),
        block_flares: Vec::new(),
        skins: None,
        #[cfg(all(feature = "video", feature = "fv"))]
        audio_ticks: Vec::new(),
    }
}

/// Maps synthetic bitmap names onto real Stadium bitmaps, to test real pack textures while the
/// render scene still has no material paths.
#[cfg(feature = "pak")]
struct RemapSource {
    inner: tmf_render::pak::PakTextureSource,
    general: Vec<String>,
    cutout: Vec<String>,
    glass: Vec<String>,
}

#[cfg(feature = "pak")]
impl TextureSource for RemapSource {
    fn load(&self, path: &str) -> Result<tmf_render::TextureImage, tmf_render::TextureError> {
        let name = path.rsplit('\\').next().unwrap_or(path);
        let name = name.split('.').next().unwrap_or(name);
        let digits = name.trim_start_matches(|c: char| !c.is_ascii_digit());
        let kind = &name[..name.len() - digits.len()];
        let n: usize = digits.parse().unwrap_or(0);
        let list = match kind {
            "Fence" | "PalmTree" if !self.cutout.is_empty() => &self.cutout,
            "WindowGlass" if !self.glass.is_empty() => &self.glass,
            _ => &self.general,
        };
        self.inner.load(&list[n % list.len()])
    }
}

#[cfg(feature = "pak")]
fn real_textures(packs: &std::path::Path) -> Result<Arc<dyn TextureSource>, String> {
    let t = Instant::now();
    let inner = tmf_render::pak::PakTextureSource::open(packs)?;
    let all = inner.bitmap_paths("Stadium");
    let has = |p: &str, keys: &[&str]| {
        let l = p.to_ascii_lowercase();
        keys.iter().any(|k| l.contains(k))
    };
    let skip = [
        "cube",
        "cloud",
        "sky",
        "env",
        "lightmap",
        "interface",
        "icon",
        "default",
        "render",
        "normal",
        "spec",
        "hemi",
    ];
    let general: Vec<String> = all
        .iter()
        .filter(|p| {
            p.contains(r"\Texture\") && !has(p, &skip) && !tmf_render::material::is_hashed(p)
        })
        .cloned()
        .collect();
    let cutout: Vec<String> = all
        .iter()
        .filter(|p| has(p, &["fence", "grid", "grill", "tree", "palm"]))
        .cloned()
        .collect();
    let glass: Vec<String> = all
        .iter()
        .filter(|p| has(p, &["glass", "window", "vitre"]))
        .cloned()
        .collect();
    if general.is_empty() {
        return Err("no Stadium bitmaps with plaintext names found".into());
    }
    println!(
        "Real Stadium bitmaps: {} general, {} cutout, {} glass ({:.1} s)",
        general.len(),
        cutout.len(),
        glass.len(),
        t.elapsed().as_secs_f64()
    );
    let src = RemapSource {
        inner,
        general,
        cutout,
        glass,
    };
    Ok(Arc::new(src))
}

#[cfg(not(feature = "pak"))]
fn real_textures(_: &std::path::Path) -> Result<Arc<dyn TextureSource>, String> {
    Err("Build without feature `pak`".into())
}

#[cfg(feature = "fv")]
fn load_fv(a: &Args) -> Result<Loaded, String> {
    use tmf_scene::{Mode, Simulation};
    let packs = a.packs.as_deref().ok_or("--packs missing")?;
    let replay = a.replay.as_deref().ok_or("--replay missing")?;
    let t0 = Instant::now();
    let live = replay.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx");
    let mode = if live { Mode::Live } else { Mode::Replay };
    let mut sim = tmf_physics::ForeverSimulation::open(packs, replay, mode)
        .map_err(|e| e.to_string())?;
    let scene = sim.render_scene().map_err(|e| e.to_string())?;
    println!(
        "Track loaded in {:.2} s ({})",
        t0.elapsed().as_secs_f64(),
        scene.map_name
    );
    let mut poses = Vec::new();
    #[cfg(all(feature = "video", feature = "fv"))]
    let mut audio_ticks = Vec::new();
    loop {
        // The sound wants every 10 ms tick, the picture every second one (results are identical either way).
        #[cfg(all(feature = "video", feature = "fv"))]
        let s = if a.video.is_some() && a.video_audio {
            let mut last = None;
            for _ in 0..2 {
                let s = sim.step(1).map_err(|e| e.to_string())?;
                audio_ticks.push(tmf_render::video_audio::AudioTick::new(s.clone(), sim.wheel_ground(), sim.turbo_type()));
                last = Some(s);
            }
            last.expect("two ticks")
        } else {
            sim.step(2).map_err(|e| e.to_string())?
        };
        #[cfg(not(all(feature = "video", feature = "fv")))]
        let s = sim.step(2).map_err(|e| e.to_string())?;
        poses.push(CarPose {
            car: s.car,
            ellipsoids: s.car_ellipsoids.clone(),
            wheels: sim.wheel_states(),
        });
        if s.race_completed || poses.len() > 100_000 || (live && poses.len() >= 150) {
            break;
        }
    }
    println!("Drive: {} sample points", poses.len());
    if let Some(p0) = poses.first() {
        let q = Quat::from_array(p0.car.rotation).normalize();
        println!("Start pose: position {:?}, forward {:?} (for --shot-cam)", p0.car.position, (q * Vec3::Z).to_array());
    }
    let car = match sim.car_model() {
        Ok(Some(m)) => {
            println!(
                "Car model: {} meshes, {} parts",
                m.meshes.len(),
                m.parts.len()
            );
            Some(m)
        }
        Ok(None) => None,
        Err(e) => {
            eprintln!("Car model not readable ({e}), ellipsoids as placeholder");
            None
        }
    };
    // A skin with its own body replaces the car's visual parts (option "custom car models" on).
    let car = match (&a.car_skin, car) {
        (Some(zip), Some(model)) if tmf_skin::body::has_geometry(zip) => match tmf_skin::body::read(zip) {
            Ok(Some(body)) => {
                println!("Skin body {} ({}, {} parts)", zip.display(), body.entry, body.parts.len());
                Some(tmf_skin::body::apply(&model, &body))
            }
            Ok(None) => Some(model),
            Err(e) => {
                eprintln!("Skin body {}: {e}, default model", zip.display());
                Some(model)
            }
        },
        (_, car) => car,
    };
    let source: Arc<dyn TextureSource> = if a.textures {
        let t1 = Instant::now();
        match tmf_render::pak::PakTextureSource::open(packs) {
            Ok(s) => {
                println!(
                    "Pak texture source ready in {:.2} s",
                    t1.elapsed().as_secs_f64()
                );
                Arc::new(s)
            }
            Err(e) => {
                eprintln!("Textures from the paks unavailable: {e}");
                Arc::new(NoTextures)
            }
        }
    } else {
        Arc::new(NoTextures)
    };
    let source = match (&a.car_skin, &car) {
        (Some(zip), Some(model)) => SkinSource::wrap(source.clone(), model, zip).unwrap_or(source),
        _ => source,
    };
    let uv_sets = {
        use tmf_scene::Simulation;
        sim.render_scene_extras().ok().flatten().map(|e| {
            if e.mesh_uv_sets.iter().any(|s| !s.is_empty()) {
                e.mesh_uv_sets
            } else {
                e.mesh_uv1.into_iter().map(|u| vec![Vec::new(), u.unwrap_or_default()]).collect()
            }
        })
    };
    let (sprites, linked, blocks) = {
        use tmf_scene::Simulation;
        sim.render_scene_extras().ok().flatten().map(|e| (tmf_render::block_order(&e), e)).map(|(b, e)| (e.sprites, e.linked_solids, b)).unwrap_or_default()
    };
    if std::env::var("INSDUMP").is_ok() { for (n, i) in scene.instances.iter().enumerate() { let m = glam::Mat4::from_cols_array_2d(&i.transform); let me = &scene.meshes[i.mesh as usize]; let (mut lo, mut hi) = (glam::Vec3::splat(1e9), glam::Vec3::splat(-1e9)); for v in &me.vertices { let w = m.transform_point3(glam::Vec3::from_array(v.position)); lo = lo.min(w); hi = hi.max(w); } let mt = &scene.materials[i.material as usize]; eprintln!("INS n={} lod={} far={} vis={} mesh={} t=({:.1},{:.1},{:.1}) tris={} mat={} bb=({:.2},{:.2},{:.2})-({:.2},{:.2},{:.2})", n, i.lod_level, i.lod_far_distance, i.visible, i.mesh, i.transform[3][0], i.transform[3][1], i.transform[3][2], me.indices.len()/3, mt.source_path, lo.x, lo.y, lo.z, hi.x, hi.y, hi.z); } }
    if std::env::var("CORPDUMP").is_ok() {
        use tmf_scene::Simulation;
        if let Some(e) = sim.render_scene_extras().ok().flatten() {
            for d in &e.diagnostics {
                eprintln!("DIAG {:?}", d);
            }
            for (n, c) in e.instance_corpus.iter().enumerate() {
                if let Some(c) = c {
                    eprintln!("CORP n={} solid={}", n, e.corpora[*c as usize].solid_path);
                }
            }
        }
    }
    if !sprites.is_empty() {
        eprintln!(
            "Sprites: {} batches, {} quads",
            sprites.len(),
            sprites.iter().map(|b| b.sprites.len()).sum::<usize>()
        );
        if std::env::var("SPRDUMP").is_ok() { for b in &sprites { let m = glam::Mat4::from_cols_array_2d(&b.transform); for sp in &b.sprites { let w = m.transform_point3(glam::Vec3::from_array(sp.position)); eprintln!("SP mat={} lod={} far={} w=({:.1},{:.1},{:.1}) size={} frame={} blk={}", b.material, b.lod_level, b.lod_far_distance, w.x, w.y, w.z, sp.size, sp.frame, b.block_name); } } }
    }
    let block_lights = {
        use tmf_scene::Simulation;
        let t = Instant::now();
        let (l, missed) = sim
            .render_scene_extras()
            .ok()
            .flatten()
            .map(|e| tmf_render::blocklight::place(&scene, &e, &|p| source.solid_lights(p)))
            .unwrap_or_default();
        eprintln!(
            "Block lights: {} ({} night only), {} corpora without position, {:.0} ms",
            l.len(),
            l.iter().filter(|b| b.night_only).count(),
            missed,
            t.elapsed().as_secs_f64() * 1e3
        );
        if std::env::var("BLKDUMP").is_ok() {
            for b in &l {
                eprintln!("BLK {b:?}");
            }
        }
        l
    };
    let block_flares = {
        use tmf_scene::Simulation;
        let f = sim
            .render_scene_extras()
            .ok()
            .flatten()
            .map(|e| tmf_render::blocklight::place_flares(&scene, &e, &|p| source.solid_lights(p)))
            .unwrap_or_default();
        if std::env::var("BLKDUMP").is_ok() {
            for b in &f {
                eprintln!("FLARE {b:?}");
            }
        }
        eprintln!("Block flares: {}", f.len());
        f
    };
    let lightmap = if a.no_lightmap {
        None
    } else {
        real_lightmap(a, &sim, &scene, packs, replay)
    };
    let skins = block_skins(&sim, &scene, packs, replay);
    Ok(Loaded {
        scene,
        source,
        path: Path::Car { poses },
        label: "C15-Speed (FV)".into(),
        car,
        lightmap,
        mood: load_mood(a, Some(packs)),
        uv_sets,
        sprites,
        linked,
        blocks,
        block_lights,
        block_flares,
        skins,
        #[cfg(all(feature = "video", feature = "fv"))]
        audio_ticks,
    })
}

/// Block skins of the replay's map; `None` without any (or with `TMF_NO_BLOCK_SKINS=1`).
#[cfg(feature = "fv")]
fn block_skins(
    sim: &tmf_physics::ForeverSimulation,
    scene: &RenderScene,
    packs: &std::path::Path,
    replay: &std::path::Path,
) -> Option<Arc<tmf_bink::MapSkins>> {
    use tmf_scene::Simulation;
    if std::env::var_os("TMF_NO_BLOCK_SKINS").is_some() {
        return None;
    }
    let t = Instant::now();
    let bytes = std::fs::read(replay).ok()?;
    let (env, blocks) = tmf_bink::map::map_blocks(&bytes).map_err(|e| eprintln!("Block skins: {e}")).ok()?;
    let names = sim.instance_block_names().ok().flatten()?;
    let s = tmf_bink::map::map_skins(&env, &blocks, &names, scene, packs);
    eprintln!(
        "Block skins: {} instances, {} files, {} missing, {:.0} ms",
        s.instances.len(),
        s.files.len(),
        s.missing.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
    for (p, why) in &s.missing {
        eprintln!("Block skin {p}: {why}");
    }
    (!s.instances.is_empty()).then(|| Arc::new(s))
}

/// Answers the diffuse path of the car's `*CarSkin` material with a skin zip's `Diffuse.dds`, and that of
/// `*CarDetails` with `Details.dds` if the zip has one.
#[cfg(feature = "fv")]
struct SkinSource {
    inner: Arc<dyn TextureSource>,
    images: Vec<(String, tmf_render::TextureImage)>,
}

#[cfg(feature = "fv")]
impl SkinSource {
    fn wrap(inner: Arc<dyn TextureSource>, car: &tmf_scene::CarModel, zip: &std::path::Path) -> Option<Arc<dyn TextureSource>> {
        let mut images = Vec::new();
        for (entry, key) in [("Diffuse.dds", "carskin."), ("Details.dds", "cardetails.")] {
            let Some(path) = car
                .materials
                .iter()
                .filter(|m| m.source_path.to_ascii_lowercase().contains(key))
                .find_map(|m| tmf_render::material_setup(inner.as_ref(), m).1)
            else {
                continue;
            };
            let image = match tmf_skin::body::read_entry_ci(zip, entry) {
                Ok(Some(b)) => tmf_gbx::image::decode_image(&b).map_err(|e| e.to_string()),
                Ok(None) => continue,
                Err(e) => Err(e),
            };
            match image {
                Ok(i) => {
                    println!("Skin {} ({entry}) on {path}", zip.display());
                    images.push((path, tmf_render::pak::convert(i)));
                }
                Err(e) => eprintln!("Skin {} {entry}: {e}", zip.display()),
            }
        }
        (!images.is_empty()).then(|| Arc::new(SkinSource { inner, images }) as Arc<dyn TextureSource>)
    }
}

#[cfg(feature = "fv")]
impl TextureSource for SkinSource {
    fn load(&self, path: &str) -> Result<tmf_render::TextureImage, tmf_render::TextureError> {
        match self.images.iter().find(|(p, _)| path.eq_ignore_ascii_case(p)) {
            Some((_, i)) => Ok(i.clone()),
            None => self.inner.load(path),
        }
    }

    fn describe_material(&self, source_path: &str) -> Option<tmf_render::MaterialDesc> {
        self.inner.describe_material(source_path)
    }

    fn for_mood(&self, mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
        let inner = self.inner.for_mood(mood)?;
        Some(Arc::new(SkinSource { inner, images: self.images.clone() }))
    }

    fn headlight(&self, environment: &str) -> Option<tmf_render::Headlight> {
        self.inner.headlight(environment)
    }

    fn clouds(&self, environment: &str) -> Option<tmf_render::clouds::CloudData> {
        self.inner.clouds(environment)
    }

    fn prelight(&self, environment: &str) -> Option<[f32; 2]> {
        self.inner.prelight(environment)
    }

    fn linked_model(&self, solid_path: &str, block_name: &str) -> Option<Arc<tmf_render::linked::LinkedModel>> {
        self.inner.linked_model(solid_path, block_name)
    }

    fn solid_lights(&self, solid_path: &str) -> Option<Arc<tmf_render::blocklight::SolidLights>> {
        self.inner.solid_lights(solid_path)
    }
}

#[cfg(feature = "fv")]
fn real_lightmap(
    a: &Args,
    sim: &tmf_physics::ForeverSimulation,
    scene: &RenderScene,
    packs: &std::path::Path,
    replay: &std::path::Path,
) -> Option<(tmf_render::SceneExtras, tmf_render::LightmapData)> {
    use tmf_scene::Simulation;
    let t0 = Instant::now();
    let game_dir = packs.parent().unwrap_or(packs);
    let lm = tmf_render::lightmap::load(replay, game_dir);
    let load_time = t0.elapsed();
    let table = match &a.lightmap_corpora {
        Some(p) => match std::fs::read_to_string(p)
            .map_err(|e| e.to_string())
            .and_then(|t| tmf_lightmap::CorpusTable::parse_tsv(&t).map_err(|e| e.0))
        {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("Corpus table {}: {e}", p.display());
                None
            }
        },
        None => None,
    };
    let extras = sim.render_scene_extras().ok().flatten();
    let p = tmf_render::lightmap::prepare(lm, scene, extras.as_ref(), table.as_ref(), a.lightmap_force);
    let r = &p.report;
    if let Some(src) = &r.source {
        println!(
            "Lightmap: {} ({}), cache search {:.0} ms",
            src.display(),
            r.decoration,
            load_time.as_secs_f64() * 1e3
        );
    }
    if let Some(f) = &r.grid_mismatch {
        if r.only_outside {
            println!("Lightmap only for the stadium shell: {f}");
        } else {
            println!("Lightmap applied everywhere anyway (--lightmap-force): {f}");
        }
    }
    if let Ok(list) = std::env::var("MESHDUMP") {
        for mi in list.split(',').filter_map(|t| t.parse::<usize>().ok()) {
            let bounds = |u: &[[f32; 2]]| {
                let f = |k: usize| (u.iter().map(|v| v[k]).fold(f32::MAX, f32::min), u.iter().map(|v| v[k]).fold(f32::MIN, f32::max));
                format!("n={} u {:?} v {:?}", u.len(), f(0), f(1))
            };
            println!("MESH {mi} verts {}", scene.meshes[mi].vertices.len());
            if let Some(sets) = extras.as_ref().and_then(|e| e.mesh_uv_sets.get(mi)) {
                for (k, s) in sets.iter().enumerate() {
                    println!("  set {k}: {}", bounds(s));
                }
            }
            if let Some(u) = p.extras.mesh_uv1.get(mi) {
                println!("  chosen: {}", bounds(u));
            }
        }
    }
    match p.data {
        Ok(data) => {
            println!(
                "Lightmap: grid {}x{} with {} cells; {} of {} instances with rectangle, {} of them assigned; UV set per mesh {:?}, without matching set {}; assignment {:.0} ms",
                r.grid.0,
                r.grid.1,
                r.grid.2,
                r.instances_with_rect,
                scene.instances.len(),
                r.instances_mapped,
                r.meshes_per_set,
                r.meshes_without_set,
                r.map_time.as_secs_f64() * 1e3
            );
            Some((p.extras, data))
        }
        Err(f) => {
            println!("Lightmap: neutral light, reason: {f}");
            None
        }
    }
}

#[cfg(not(feature = "fv"))]
fn load_fv(_: &Args) -> Result<Loaded, String> {
    Err("This build lacks the feature `fv`: cargo build --release -p tmf-render --features fv".into())
}

fn dump_materials(
    scene: &RenderScene,
    car: Option<&tmf_scene::CarModel>,
    source: &dyn TextureSource,
    path: &std::path::Path,
) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    writeln!(
        f,
        "index	class	diffuse	surface	water	material	shader	shader_flags	blend	bitmaps"
    )?;
    let car_mats = car.map_or(&[][..], |c| &c.materials[..]);
    for (i, m) in scene.materials.iter().chain(car_mats).enumerate() {
        let (c, d) = tmf_render::material_setup(source, m);
        let desc = source.describe_material(&m.source_path).unwrap_or_default();
        let bitmaps: Vec<String> = if m.bitmap_paths.is_empty() {
            desc.bitmaps.iter().map(|(r, p)| format!("{r}={p}")).collect()
        } else {
            m.bitmap_paths.clone()
        };
        let tag = if i >= scene.materials.len() { "auto:" } else { "" };
        writeln!(
            f,
            "{tag}{i}	{}	{}	{}	{}	{}	{}	{:#x}	{:#x}	{}",
            c.map_or("invisible".to_string(), |c| format!("{c:?}")),
            d.unwrap_or_default(),
            m.surface_id,
            m.water,
            m.source_path,
            desc.shader,
            desc.shader_flags,
            desc.blend,
            bitmaps.join(";")
        )?;
        if !desc.pos_scale.is_empty() {
            writeln!(f, "#	pos_scale	{:?}", desc.pos_scale)?;
        }
    }
    Ok(())
}

/// Per material: instances, vertices, mean/min/max of the vertex colour (diagnosis of Color0 use).
fn dump_vertex_colors(scene: &RenderScene) {
    for (mi, m) in scene.materials.iter().enumerate() {
        let (mut n, mut inst) = (0usize, 0usize);
        let (mut sum, mut lo, mut hi) = ([0f64; 4], [f32::MAX; 4], [f32::MIN; 4]);
        let mut seen = std::collections::HashSet::new();
        for i in scene.instances.iter().filter(|i| i.material as usize == mi) {
            inst += 1;
            if !seen.insert(i.mesh) {
                continue;
            }
            for v in &scene.meshes[i.mesh as usize].vertices {
                n += 1;
                for c in 0..4 {
                    sum[c] += f64::from(v.color[c]);
                    lo[c] = lo[c].min(v.color[c]);
                    hi[c] = hi[c].max(v.color[c]);
                }
            }
        }
        if n == 0 {
            continue;
        }
        let k = n as f64;
        println!(
            "vcolor {mi} {} inst {inst} vtx {n} mean {:.3},{:.3},{:.3},{:.3} min {:.3},{:.3},{:.3},{:.3} max {:.3},{:.3},{:.3},{:.3}",
            m.source_path, sum[0] / k, sum[1] / k, sum[2] / k, sum[3] / k, lo[0], lo[1], lo[2], lo[3], hi[0], hi[1], hi[2], hi[3]
        );
    }
}

fn dump_textures(source: &dyn TextureSource, spec: &str) {
    let mut it = spec.split(',');
    let dir = std::path::PathBuf::from(it.next().unwrap_or("."));
    let _ = std::fs::create_dir_all(&dir);
    for path in it {
        let img = match source.load(path) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("{path}: {e:?}");
                continue;
            }
        };
        let (fmt, w, h) = (img.format, img.width, img.height);
        let p = match tmf_render::texture::prepare(img, false, tmf_render::texture::TextureQuality::Full) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{path}: {e}");
                continue;
            }
        };
        let stem = path.rsplit(['\\', '/']).next().unwrap_or(path);
        let out = dir.join(format!("{}.png", stem.split('.').next().unwrap_or(stem)));
        let px = &p.mips[0];
        let n = (px.len() / 4) as f32;
        let avg: Vec<u32> = (0..4)
            .map(|c| (px.iter().skip(c).step_by(4).map(|&v| f32::from(v)).sum::<f32>() / n) as u32)
            .collect();
        match image::save_buffer(&out, px, p.width, p.height, image::ExtendedColorType::Rgba8) {
            Ok(()) => println!("{path}: {fmt:?} {w}x{h} mean {avg:?} -> {}", out.display()),
            Err(e) => eprintln!("{path}: PNG {e}"),
        }
    }
}

fn settings(a: &Args) -> Settings {
    Settings {
        msaa: a.msaa,
        anisotropy: a.aniso,
        texture_quality: a.quality,
        fog: a.fog,
        post_fx: a.post_fx,
        debug_view: a.debug,
        draw_mode: a.mode,
        frustum_culling: a.cull,
        linear_lighting: a.linear,
        gpu_timing: true,
        ..Settings::default()
    }
}

fn instance(a: &Args) -> wgpu::Instance {
    let mut flags = wgpu::InstanceFlags::from_build_config();
    if !a.indirect_validation {
        flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    }
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: a.backend,
        flags,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    })
}

fn device_for(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), String> {
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("render-bench"),
        required_features: tmf_render::wanted_features(adapter),
        required_limits: tmf_render::wanted_limits(adapter),
        ..Default::default()
    }))
    .map_err(|e| format!("Device: {e}"))
}

struct Report {
    times: Vec<f64>,
    total: Duration,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

fn print_report(label: &str, r: &Report, renderer: &mut SceneRenderer, a: &Args) {
    let mut s = r.times.clone();
    s.sort_by(f64::total_cmp);
    let fps = r.times.len() as f64 / r.total.as_secs_f64();
    let st = renderer.stats;
    println!(
        "== {label}: {} frames {}x{}, MSAA {}x, aniso {}x, mode {:?}",
        r.times.len(),
        a.width,
        a.height,
        renderer.caps().samples,
        a.aniso,
        a.mode
    );
    println!(
        "FPS {:.0} | Median {:.3} ms | p99 {:.3} ms | max {:.3} ms",
        fps,
        percentile(&s, 0.5),
        percentile(&s, 0.99),
        s.last().copied().unwrap_or(0.0)
    );
    println!(
        "last frame: {} draws, {} bind-group switches, {} pipeline switches, {} visible groups of {}, {:.2} M triangles",
        st.draw_calls,
        st.bind_group_switches,
        st.pipeline_switches,
        st.visible_groups,
        renderer.groups().len(),
        st.triangles as f64 / 1e6
    );
    if let Some(t) = renderer.take_gpu_timings().filter(|t| t.frames > 0) {
        println!(
            "GPU {:.3} ms/frame ({} frames): opaque {:.3}, dynamic {:.3}, sky {:.3}, transparent {:.3}, resolve {:.3}, PostFx {:.3}",
            t.total_ms, t.frames, t.opaque_ms, t.dynamic_ms, t.sky_ms, t.transparent_ms, t.resolve_ms, t.post_ms
        );
    }
    if a.tmvs_timing {
        match renderer.take_tmvs_timings().filter(|v| !v.is_empty()) {
            Some(v) => {
                for p in v {
                    println!("TMVS {:<18} {:7.3} ms (p10 {:.3}, {} frames)", p.label, p.ms, p.p10_ms, p.frames);
                }
            }
            None => println!("TMVS timing unsupported (no TIMESTAMP_QUERY) or the chain did not run"),
        }
    }
}

fn run_offscreen(a: &Args, loaded: Loaded) -> Result<(), String> {
    let inst = instance(a);
    let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }))
    .map_err(|e| format!("No adapter: {e}"))?;
    let info = adapter.get_info();
    println!("Adapter: {} ({:?})", info.name, info.backend);
    let (device, queue) = device_for(&adapter)?;
    // Not sRGB: TM writes its gamma-space values unchanged. Float stores linear light.
    let format = if a.video_hdr {
        wgpu::TextureFormat::Rgba16Float
    } else {
        tmf_render::OFFSCREEN_FORMAT
    };
    let t0 = Instant::now();
    let mut r = SceneRenderer::new(&device, &queue, format, settings(a), Some(&adapter));
    r.set_backdrop_blur(a.backdrop_blur);
    // A capture's own clock animates sky and water as in it, unless --anim-time says otherwise.
    let cap = a.tmcap.as_deref().map(tmcap_light).transpose()?;
    if let Some(c) = &cap {
        println!(
            "TMVS capture: {}x{}, time {:.3} s, sun {:?}{}, sun colour {:?}{}",
            c.size.0,
            c.size.1,
            c.time,
            &c.sun[..3],
            if c.sun[3] > 0.5 { "" } else { " (unknown)" },
            &c.sun_color[..3],
            if c.sun_color[3] > 0.5 { "" } else { " (unknown)" }
        );
    }
    let fixed_time = a.anim_time.or(cap.as_ref().map(|c| f64::from(c.time)));
    r.set_time(fixed_time);
    if a.tmcap_input {
        let path = a.tmcap.as_deref().ok_or("--tmcap-input needs --tmcap")?;
        let c = tmf_render::TmvsCapture::load(path)?;
        if c.size != (a.width, a.height) {
            return Err(format!("--tmcap-input: the capture is {}x{}, --size {}x{}", c.size.0, c.size.1, a.width, a.height).into());
        }
        println!(
            "TMVS capture as the chain's input: added light {}, materials {}{}",
            if c.added.is_some() { "yes" } else { "no" },
            if c.materials.is_some() { "yes" } else { "no" },
            if c.neon_materials { " (neon strips by their material)" } else { "" }
        );
        r.set_tmvs_capture(Some(std::sync::Arc::new(c)));
    }
    r.set_start_lights(a.start_lights);
    println!(
        "Pipelines precompiled in {:.0} ms; {:?}",
        t0.elapsed().as_secs_f64() * 1e3,
        r.caps()
    );
    r.resize(a.width, a.height);
    r.set_debug_features(a.features);
    r.set_improved(a.improved);
    let shader_pack = apply_shader_pack(&mut r, a)?;
    r.set_quality(tmf_render::RenderQuality { shader_quality: a.shader, ..r.quality() });
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("bench-target"),
        size: wgpu::Extent3d {
            width: a.width,
            height: a.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let aspect = a.width as f32 / a.height as f32;

    let t1 = Instant::now();
    upload_scene(&mut r, &loaded, a)?;
    let dynset = register_dynamic(&mut r, loaded.car.as_ref());
    if let Some(zip) = &a.car_skin_api {
        let skin = tmf_skin::SkinZip::read(zip).map_err(|e| format!("Skin {}: {e}", zip.display()))?;
        r.set_car_skin(&skin.diffuse)?;
        println!("Skin {} via set_car_skin ({} slots)", zip.display(), r.car_skin_slots());
    }
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    println!(
        "Scene uploaded in {:.0} ms (writing materials {:.0} ms): {} instances, {} groups, {:.2} M triangles (without culling), {} materials",
        t1.elapsed().as_secs_f64() * 1e3,
        r.material_time.as_secs_f64() * 1e3,
        r.scene_instances,
        r.groups().len(),
        r.scene_triangles as f64 / 1e6,
        loaded.scene.materials.len()
    );

    // render until all textures arrived to measure streaming hitches. Not for screenshots: how many frames that
    // takes depends on the machine's load, and those frames move the temporal state (histories, frame index, the
    // height map's and caster maps' regions along the path), so the image would differ from run to run.
    let shoot = a.screenshot.is_some();
    let ts = Instant::now();
    let mut worst = 0f64;
    let mut frames = 0usize;
    let mut uploaded = 0u64;
    let mut inflight = std::collections::VecDeque::new();
    while !shoot && r.textures_pending() > 0 && ts.elapsed() < Duration::from_secs(120) {
        let f0 = Instant::now();
        let t = (frames % 2000) as f32 / 2000.0;
        let cam = loaded.path.camera(t, aspect);
        let dynamic = loaded.path.dynamic(t, &dynset);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("bench"),
        });
        r.render(&mut enc, &view, &cam, &dynamic);
        uploaded += r.stats.uploaded_bytes;
        inflight.push_back(queue.submit(Some(enc.finish())));
        if inflight.len() > a.latency {
            let idx = inflight.pop_front().flatten();
            device
                .poll(wgpu::PollType::Wait {
                    submission_index: idx,
                    timeout: None,
                })
                .map_err(|e| e.to_string())?;
        }
        let ms = f0.elapsed().as_secs_f64() * 1e3;
        if frames < 8 || ms > 8.0 {
            println!(
                "  Frame {frames}: {ms:.2} ms, {:.1} MB uploaded",
                r.stats.uploaded_bytes as f64 / 1e6
            );
        }
        worst = worst.max(ms);
        frames += 1;
    }
    r.wait_for_textures(Duration::from_secs(if shoot { 120 } else { 5 }));
    r.wait_for_videos(Duration::from_secs(20));
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    let st = r.stats;
    println!(
        "Textures: {} loaded, {} without image/faulty, {:.1} MB streamed in {:.2} s, {} frames meanwhile, longest {:.2} ms",
        st.textures_loaded,
        st.textures_failed,
        uploaded as f64 / 1e6,
        ts.elapsed().as_secs_f64(),
        frames,
        worst
    );

    for (p, e) in r.texture_failures() {
        println!("  Texture {p}: {e}");
    }
    let (tex_bytes, lm_bytes) = r.texture_bytes();
    println!(
        "Texture memory: materials {:.1} MB, lightmap {:.1} MB, BC {}",
        tex_bytes as f64 / 1e6,
        lm_bytes as f64 / 1e6,
        if r.caps().bc { "yes" } else { "no (RGBA8 unpacked)" }
    );

    if !a.ab.is_empty() {
        // Interleaved blocks over the same camera path: robust against clock changes on a busy machine.
        const BLOCK: usize = 60;
        const SKIP: usize = 10;
        let rounds = (a.frames / BLOCK).max(1);
        let mut acc = vec![(0.0f64, 0.0f64, 0u32, 0.0f64); a.ab.len()];
        let mut wall = vec![(0.0f64, 0u32); a.ab.len()];
        for round in 0..rounds {
            for (k, &bits) in a.ab.iter().enumerate() {
                if a.ab_improved {
                    r.set_improved(bits);
                } else {
                    r.set_debug_features(bits);
                }
                let mut t_block = None;
                // Timings arrive a few frames late: the first SKIP frames absorb the previous block's.
                let mut prev = None;
                for j in 0..BLOCK {
                    if j == SKIP {
                        let _ = r.take_gpu_timings();
                        t_block = Some(std::time::Instant::now());
                    }
                    let t = (round * BLOCK + j) as f32 / (rounds * BLOCK) as f32;
                    let t = a.ab_range.0 + t * (a.ab_range.1 - a.ab_range.0);
                    let cam = match a.shot_cam {
                        Some((eye, look)) => Camera::look_at(eye, look, 70f32.to_radians(), aspect, 0.3, SHOT_FAR),
                        None => loaded.path.camera(t, aspect),
                    };
                    let dynamic = loaded.path.dynamic(t, &dynset);
                    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("bench-ab") });
                    r.render(&mut enc, &view, &cam, &dynamic);
                    let idx = queue.submit(Some(enc.finish()));
                    if let Some(p) = prev.replace(idx) {
                        device
                            .poll(wgpu::PollType::Wait { submission_index: p, timeout: None })
                            .map_err(|e| e.to_string())?;
                    }
                }
                if let Some(p) = prev {
                    device.poll(wgpu::PollType::Wait { submission_index: p, timeout: None }).map_err(|e| e.to_string())?;
                }
                if let Some(t) = t_block {
                    wall[k].0 += t.elapsed().as_secs_f64() * 1e3;
                    wall[k].1 += (BLOCK - SKIP) as u32;
                }
                if let Some(g) = r.take_gpu_timings().filter(|g| g.frames > 0) {
                    let n = f64::from(g.frames);
                    acc[k].0 += g.total_ms * n;
                    acc[k].1 += g.opaque_ms * n;
                    acc[k].2 += g.frames;
                    acc[k].3 += g.post_ms * n;
                }
            }
        }
        r.set_debug_features(a.features);
        r.set_improved(a.improved);
        for (k, &bits) in a.ab.iter().enumerate() {
            let n = f64::from(acc[k].2.max(1));
            let w = wall[k].0 / f64::from(wall[k].1.max(1));
            println!(
                "AB {bits:>5}: GPU {:.3} ms, opaque {:.3} ms, post {:.3} ms, wall {w:.3} ms/frame ({} frames)",
                acc[k].0 / n,
                acc[k].1 / n,
                acc[k].3 / n,
                acc[k].2
            );
        }
    }
    let mut times = Vec::with_capacity(a.frames);
    let mut cpu: Vec<[f64; 3]> = Vec::with_capacity(a.frames);
    inflight.clear();
    let total_frames = a.warmup + a.frames;
    // A fixed time runs like a video clock (time-weighted histories such as TMVS' sky average need a frame
    // delta), timed so that the screenshot's last frame is at that time.
    if let Some(t) = fixed_time.filter(|_| a.anim_fps > 0.0) {
        let frames = total_frames + if a.screenshot.is_some() { r.capture_frames() } else { 0 };
        r.set_time(Some(t - frames.saturating_sub(1) as f64 / a.anim_fps));
        r.set_time_step(Some(1.0 / a.anim_fps));
    }
    // --tmcap-input: every frame from the capture's camera (the chain's histories as in tmvs_preview).
    let fixed_cam = match (&a.tmcap, a.tmcap_input) {
        (Some(p), true) => Some(tmcap_camera(p, aspect)?),
        _ => None,
    };
    let capture_car = |back: f32| {
        a.tmcap_car.map(|[p, f]| {
            let f = Vec3::from_array(f);
            Mat4::from_translation(Vec3::from_array(p) - f * back) * Mat4::from_cols(Vec3::Y.cross(f).extend(0.0), Vec4::Y, f.extend(0.0), Vec4::W)
        })
    };
    let mut last = Instant::now();
    let mut start = last;
    for i in 0..total_frames {
        if let Some(v) = a.car_drive {
            let back = (total_frames - 1 - i) as f32;
            r.set_headlight_pose(if a.tmcap_input {
                capture_car(back * v)
            } else {
                let end = a.car_time.ok_or("--car-drive needs --car-time")?;
                loaded.path.car_pose(loaded.path.at_seconds((end - back / v).max(0.0))).map(|p| tmf_render::CarHandle::car_matrix(&p.car))
            });
        }
        if i == a.warmup {
            start = Instant::now();
            last = start;
            let _ = r.take_gpu_timings();
            let _ = r.take_tmvs_timings();
        }
        let t = i as f32 / total_frames as f32;
        let cam = fixed_cam.clone().unwrap_or_else(|| loaded.path.camera(t, aspect));
        let dynamic = loaded.path.dynamic(t, &dynset);
        let t0 = Instant::now();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("bench"),
        });
        r.render(&mut enc, &view, &cam, &dynamic);
        let t1 = Instant::now();
        let cb = enc.finish();
        let t2 = Instant::now();
        inflight.push_back(queue.submit(Some(cb)));
        if i >= a.warmup {
            cpu.push([(t1 - t0).as_secs_f64() * 1e3, (t2 - t1).as_secs_f64() * 1e3, t2.elapsed().as_secs_f64() * 1e3]);
        }
        if inflight.len() > a.latency {
            let idx = inflight.pop_front().flatten();
            device
                .poll(wgpu::PollType::Wait {
                    submission_index: idx,
                    timeout: None,
                })
                .map_err(|e| e.to_string())?;
        }
        if i >= a.warmup {
            let now = Instant::now();
            times.push((now - last).as_secs_f64() * 1e3);
            last = now;
        }
    }
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    let total = start.elapsed();
    let med = |k: usize| {
        let mut v: Vec<f64> = cpu.iter().map(|c| c[k]).collect();
        v.sort_by(f64::total_cmp);
        (percentile(&v, 0.5), percentile(&v, 0.99))
    };
    let (r50, r99) = med(0);
    let (f50, f99) = med(1);
    let (s50, s99) = med(2);
    println!("CPU ms (Median/p99): render {r50:.3}/{r99:.3}, finish {f50:.3}/{f99:.3}, submit {s50:.3}/{s99:.3}");
    if let Some(p) = &a.frame_log {
        let n = times.len();
        let csv: String = times
            .iter()
            .enumerate()
            .map(|(k, ms)| format!("{k},{:.4},{ms:.4}
", (k + a.warmup) as f32 / total_frames as f32))
            .collect();
        if let Err(e) = std::fs::write(p, format!("bild,t,ms
{csv}")) {
            eprintln!("--frame-log {}: {e} ({n} frames)", p.display());
        }
    }
    print_report(&loaded.label, &Report { times, total }, &mut r, a);

    if let Some(path) = &a.screenshot {
        if let Some(mut p) = shader_pack.filter(|_| !a.shader_set_shot.is_empty()) {
            let set = tmf_render::shaderpack::Look { entries: a.shader_set_shot.clone(), ..Default::default() };
            for k in p.pack.apply_look(&mut p.state, &set) {
                println!("--shader-set-shot: {k} not in the pack");
            }
            r.set_shader_packs(vec![p]);
        }
        if let Some(spec) = &a.media {
            r.set_media_fx(Some(media_probe(spec)));
        }
        r.set_viewport(a.letterbox.map(|(t, b)| tmf_render::Viewport::letterbox((a.width, a.height), t, b)));
        let aspect = r.scene_aspect();
        let at = a.shot_time.map_or(a.shot_at, |s| loaded.path.at_seconds(s));
        let mut cam = match (&a.tmcap, a.shot_cam) {
            (Some(p), _) => {
                // Same map and mood as the capture: the two suns agree (else pick the mood with --mood).
                println!("Sun of the scene (towards it): {:?}", r.env.sun_dir.normalize_or_zero().to_array());
                tmcap_camera(p, aspect)?
            }
            (None, Some((eye, look))) => Camera::look_at(eye, look, a.shot_fov.to_radians(), aspect, 0.3, SHOT_FAR),
            (None, None) => loaded.path.camera(at, aspect),
        };
        if a.cam_shift != Vec3::ZERO || a.cam_far.is_some() {
            // translate the camera and, for --cam-far, rebuild the projection with the client's near/far
            let fov_y = 2.0 * (1.0 / cam.proj.y_axis.y).atan();
            cam.view = cam.view * Mat4::from_translation(-a.cam_shift);
            cam.position += a.cam_shift;
            if let Some(far) = a.cam_far {
                cam.proj = glam::camera::rh::proj::directx::perspective(fov_y, aspect, 0.2, far);
            }
        }
        let car_at = a.car_time.map_or(at, |s| loaded.path.at_seconds(s));
        match r.headlight() {
            Some(h) => println!("Headlight: texture {}, colour {:?}, night only {}", h.texture, h.color, h.night_only),
            None => println!("Headlight: none"),
        }
        let mut rest = loaded.path.spawn_rest().filter(|_| a.car_spawn_rest || a.car_pos.is_some());
        if let (Some(pose), Some(at)) = (&mut rest, a.car_pos) {
            pose.car.position = at.to_array();
        }
        let mut dynamic = match &rest {
            _ if a.no_car => Vec::new(),
            Some(rest) => Path::pose_objects(rest, &dynset),
            None => loaded.path.dynamic(car_at, &dynset),
        };
        let first_ghost = dynamic.len();
        if let (Some(s), Some(car)) = (a.opponent_time, &dynset.car)
            && let Some(pose) = loaded.path.car_pose(loaded.path.at_seconds(s))
        {
            car.objects(&pose.car, pose.wheels, [1.0; 4], &mut dynamic);
        }
        if let (Some(s), Some(car)) = (a.ghost_time, &dynset.car)
            && let Some(pose) = loaded.path.car_pose(loaded.path.at_seconds(s))
        {
            println!("Ghost at {s} s: position {:?}", pose.car.position);
            let first = dynamic.len();
            car.objects(&pose.car, pose.wheels, [1.0, 1.0, 1.0, 0.4], &mut dynamic);
            r.set_ghost_glass(first..dynamic.len());
        }
        r.set_ghost_cars(first_ghost..dynamic.len());
        if a.tmcap_input {
            r.set_headlight_pose(capture_car(0.0));
        } else if dynset.car.is_some() && !a.no_headlight {
            let pose = rest.as_ref().or_else(|| loaded.path.car_pose(car_at));
            r.set_headlight_pose(pose.map(|p| tmf_render::CarHandle::car_matrix(&p.car)));
        }
        if a.particles {
            let centre = a.shot_cam.map_or(cam.position + Vec3::new(0.0, 0.0, -10.0), |(_, l)| l);
            particle_demo(&mut r, centre)?;
        }
        let (w, h, rgba) = r.capture(&cam, &dynamic)?;
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        image::save_buffer(path, &rgba, w, h, image::ExtendedColorType::Rgba8)
            .map_err(|e| format!("PNG: {e}"))?;
        println!("Screenshot (own rendering only): {}", path.display());
        if let Some(out) = &a.dump_hdr {
            match r.read_game_hdr()? {
                Some((w, h, half)) => {
                    let mut f = b"TMH1".to_vec();
                    f.extend_from_slice(&w.to_le_bytes());
                    f.extend_from_slice(&h.to_le_bytes());
                    f.extend_from_slice(&half);
                    std::fs::write(out, f).map_err(|e| format!("--dump-hdr: {e}"))?;
                    println!("Float game image: {}", out.display());
                }
                None => println!("Float game image: none (the TMVS chain does not run with GameHdr)"),
            }
        }
    }
    if let Some(out) = &a.video {
        r.set_time_step(None);
        export_video(a, out, &mut r, &loaded, &dynset)?;
    }
    Ok(())
}

/// Encoder side of the export (`--video-codec`, `--video-quality`, ...). Unset fields keep `ExportSettings::default()`.
#[cfg(feature = "video")]
#[derive(Clone, Debug, Default)]
struct VideoEnc {
    codec: Option<tmf_video::Codec>,
    quality: Option<u8>,
    bitrate_mbps: Option<f64>,
    effort: Option<tmf_video::Preset>,
    ten_bit: bool,
    shutter: Option<f32>,
    /// `hw`, `sw` or an ffmpeg encoder name.
    encoder: Option<String>,
    ffmpeg: Option<PathBuf>,
    linear: bool,
    cpu: bool,
    no_dither: bool,
    aspect: u8,
    codec_fallback: bool,
}

#[cfg(feature = "video")]
impl VideoEnc {
    fn parse(&mut self, k: &str, val: &mut dyn FnMut() -> Result<String, String>) -> Result<(), String> {
        let num = |v: String| v.parse::<f64>().map_err(|e| format!("{k}: {e}"));
        match k {
            "--video-codec" => {
                self.codec = Some(match val()?.as_str() {
                    "h264" => tmf_video::Codec::H264,
                    "hevc" => tmf_video::Codec::Hevc,
                    "av1" => tmf_video::Codec::Av1,
                    v => return Err(format!("--video-codec {v}: h264, hevc or av1")),
                })
            }
            "--video-quality" => self.quality = Some(num(val()?)?.clamp(0.0, 100.0) as u8),
            "--video-bitrate" => self.bitrate_mbps = Some(num(val()?)?).filter(|&b| b > 0.0),
            "--video-effort" => {
                self.effort = Some(match val()?.as_str() {
                    "fast" => tmf_video::Preset::Fast,
                    "best" => tmf_video::Preset::Best,
                    _ => tmf_video::Preset::Balanced,
                })
            }
            "--video-10bit" => self.ten_bit = true,
            "--video-shutter" => self.shutter = Some(num(val()?)?.clamp(1.0, 360.0) as f32),
            "--video-encoder" => self.encoder = Some(val()?),
            "--video-ffmpeg" => self.ffmpeg = Some(val()?.into()),
            "--video-linear" => self.linear = true,
            "--video-cpu" => self.cpu = true,
            "--video-no-dither" => self.no_dither = true,
            "--video-aspect" => self.aspect = num(val()?)?.clamp(0.0, 2.0) as u8,
            "--video-codec-fallback" => self.codec_fallback = true,
            _ => return Err(format!("unknown: {k}\n{HELP}")),
        }
        Ok(())
    }

    fn apply(&self, s: &mut tmf_video::ExportSettings) {
        use tmf_video::{BitDepth, EncoderChoice, RateControl};
        if let Some(c) = self.codec {
            s.codec = c;
        }
        if let Some(q) = self.quality {
            s.rate_control = RateControl::Quality(q);
        }
        if let Some(b) = self.bitrate_mbps {
            s.rate_control = RateControl::Bitrate((b * 1e6) as u32);
        }
        if let Some(p) = self.effort {
            s.preset = p;
        }
        if self.ten_bit {
            s.bit_depth = BitDepth::Ten;
        }
        if let (Some(mb), Some(angle)) = (s.motion_blur.as_mut(), self.shutter) {
            mb.shutter_angle_deg = angle;
        }
        match self.encoder.as_deref() {
            Some("hw") => s.encoder_choice = EncoderChoice::PreferHardware,
            Some("sw") => s.encoder_choice = EncoderChoice::Auto,
            Some(name) => s.encoder_name = Some(name.to_string()),
            None => {}
        }
        s.ffmpeg_path = self.ffmpeg.clone();
        s.average_in_linear = self.linear;
        s.source_converts = !self.cpu;
        s.dither = !self.no_dither;
        s.aspect = self.aspect;
        s.codec_fallback = self.codec_fallback;
    }
}

#[cfg(feature = "video")]
fn export_video(a: &Args, out: &std::path::Path, r: &mut SceneRenderer, loaded: &Loaded, dynset: &Dyn) -> Result<(), String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tmf_video::{Container, ExportControl, ExportSettings, MotionBlur, Rational, run_export};
    let (w, h) = a.video_size;
    let aspect = w as f32 / h as f32;
    let png = out.extension().is_none();
    let mut s = ExportSettings {
        width: w,
        height: h,
        fps: Rational::new(a.video_fps, 1),
        start_s: a.video_from,
        duration_s: a.video_secs,
        supersample: a.video_ss,
        motion_blur: (a.video_mb > 1).then(|| MotionBlur { subframes: a.video_mb, ..Default::default() }),
        container: if png { Container::PngSequence } else { Container::Mp4 },
        output: out.to_path_buf(),
        ..Default::default()
    };
    a.video_enc.apply(&mut s);
    let total = s.frame_count();
    println!("  Video 0/{total} frames, 0.0 frames/s");
    let cancel = Arc::new(AtomicBool::new(false));
    if a.video_stdin_cancel {
        let flag = cancel.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            // A closed stdin (the client is gone) stops the export as well.
            for l in std::io::stdin().lock().lines() {
                if l.is_ok_and(|l| l.trim() == "cancel") {
                    break;
                }
            }
            flag.store(true, Ordering::Relaxed);
        });
    }
    let audio = if a.video_audio { Some(video_audio(a, &s, loaded, r.tmvs_weather().map(|w| w.0))?) } else { None };
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let path = &loaded.path;
    let water = r.water().clone();
    let mut water_cam = tmf_render::water::WaterCamera::default();
    let scene_at = move |t: f64| match path {
        Path::Car { .. } => {
            let pose = path.blended(t);
            let mut cam = Path::chase_camera(&pose.car, aspect);
            if let Some(p) = water_cam.pose(&water, cam.position, Vec3::from_array(pose.car.position), Quat::from_array(pose.car.rotation)) {
                let eye = Vec3::from_array(p.position);
                cam = Camera::look_at(eye, eye + Vec3::from_array(p.forward), p.fov_deg.to_radians(), aspect, 0.3, 6000.0);
            }
            (cam, Path::pose_objects(&pose, dynset))
        }
        _ => {
            let at = path.at_seconds(t as f32);
            (path.camera(at, aspect), path.dynamic(at, dynset))
        }
    };
    let car_at = move |t: f64| match path {
        Path::Car { .. } if !a.no_headlight => Some(tmf_render::CarHandle::car_matrix(&path.blended(t).car)),
        _ => None,
    };
    let mut src = tmf_render::video::RendererSource::new(r, Box::new(scene_at)).with_car(Box::new(car_at));
    let ctl = ExportControl {
        cancel: Some(cancel.clone()),
        on_progress: Some(Box::new(|p: &tmf_video::Progress| {
            println!("  Video {}/{} frames, {:.1} frames/s", p.frame, p.total_frames, p.frames_per_s);
        })),
        // No ffmpeg: PNG sequence + WAV next to where the MP4 would have been.
        fallback_to_png: true,
    };
    let rep = run_export(&s, &mut src, audio, ctl).map_err(|e| e.to_string())?;
    println!(
        "Video: {} frames ({} sub-frames) in {:.2} s -> {} ({:.1} MB, {})",
        rep.frames,
        rep.sub_frames,
        rep.elapsed.as_secs_f64(),
        rep.output.display(),
        rep.bytes as f64 / 1e6,
        rep.description
    );
    if let Some(n) = &rep.note {
        println!("Video note: {n}");
    }
    if let Some(c) = &rep.command {
        eprintln!("ffmpeg: {c}");
    }
    Ok(())
}

/// The replay's sound for the video range, mixed offline (`tmf-audio`), never played back.
#[cfg(all(feature = "video", feature = "fv"))]
fn video_audio(a: &Args, s: &tmf_video::ExportSettings, loaded: &Loaded, weather: Option<tmf_render::shaderpack::TmvsValues>) -> Result<tmf_video::AudioTrack, String> {
    let packs = a.packs.as_deref().ok_or("--video-audio needs --packs")?;
    let replay = a.replay.as_deref().ok_or("--video-audio needs --replay")?;
    if loaded.audio_ticks.is_empty() {
        return Err("--video-audio: no physics states (only with --fv and a replay)".into());
    }
    let horn = a.video_horn.as_ref().and_then(|p| match std::fs::read(p) {
        Ok(b) => Some(b),
        Err(e) => {
            eprintln!("Horn {}: {e}", p.display());
            None
        }
    });
    let [master, engine, effects, music] = a.video_vol;
    let plan = tmf_render::video_audio::AudioPlan {
        ticks: &loaded.audio_ticks,
        packs,
        replay,
        skin: a.car_skin.as_deref(),
        horn,
        volumes: tmf_audio::Volumes { master, engine, effects, music },
        music: true,
        clip: None,
        weather,
    };
    let t0 = Instant::now();
    let secs = s.frame_count() as f64 * f64::from(s.fps.den) / f64::from(s.fps.num);
    let track = tmf_render::video_audio::mix(&plan, s.start_s, secs)?;
    println!("Sound mixed: {:.1} s in {:.2} s", track.duration_s(), t0.elapsed().as_secs_f64());
    Ok(track)
}

#[cfg(all(feature = "video", not(feature = "fv")))]
fn video_audio(_: &Args, _: &tmf_video::ExportSettings, _: &Loaded, _: Option<tmf_render::shaderpack::TmvsValues>) -> Result<tmf_video::AudioTrack, String> {
    Err("--video-audio needs the feature fv".into())
}

#[cfg(not(feature = "video"))]
fn export_video(_: &Args, _: &std::path::Path, _: &mut SceneRenderer, _: &Loaded, _: &Dyn) -> Result<(), String> {
    Err("--video needs the feature video".into())
}

mod window {
    //! Window mode without vsync; measures the interval between presents.
    use super::*;
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::window::{Window, WindowId};

    struct App {
        args: Args,
        loaded: Option<Loaded>,
        state: Option<State>,
        error: Option<String>,
    }

    struct State {
        window: Arc<Window>,
        surface: wgpu::Surface<'static>,
        device: wgpu::Device,
        queue: wgpu::Queue,
        r: SceneRenderer,
        dynset: Dyn,
        path: Path,
        label: String,
        frame: usize,
        times: Vec<f64>,
        last: Instant,
        start: Instant,
    }

    impl App {
        fn init(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
            let a = &self.args;
            let window = Arc::new(
                el.create_window(tmf_devwin::place(
                    el,
                    Window::default_attributes()
                        .with_title("render-bench")
                        .with_inner_size(winit::dpi::PhysicalSize::new(a.width, a.height)),
                    true,
                ))
                .map_err(|e| e.to_string())?,
            );
            let inst = instance(a);
            let surface = inst
                .create_surface(Arc::clone(&window))
                .map_err(|e| e.to_string())?;
            let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
                apply_limit_buckets: false,
            }))
            .map_err(|e| e.to_string())?;
            println!(
                "Adapter: {} ({:?})",
                adapter.get_info().name,
                adapter.get_info().backend
            );
            let (device, queue) = device_for(&adapter)?;
            let caps = surface.get_capabilities(&adapter);
            let format = tmf_render::surface_format(&caps.formats).ok_or("Surface without a format")?;
            let size = window.inner_size();
            let mut config = surface
                .get_default_config(&adapter, size.width.max(1), size.height.max(1))
                .ok_or("Surface not configurable")?;
            config.format = format;
            config.desired_maximum_frame_latency = a.latency as u32;
            config.present_mode = [wgpu::PresentMode::Immediate, wgpu::PresentMode::Mailbox]
                .into_iter()
                .find(|m| caps.present_modes.contains(m))
                .unwrap_or(wgpu::PresentMode::Fifo);
            surface.configure(&device, &config);
            let mut r = SceneRenderer::new(&device, &queue, format, settings(a), Some(&adapter));
            r.set_backdrop_blur(a.backdrop_blur);
            r.set_time(a.anim_time);
            r.set_time_step(a.anim_time.filter(|_| a.anim_fps > 0.0).map(|_| 1.0 / a.anim_fps));
            r.set_start_lights(a.start_lights);
            r.resize(config.width, config.height);
            apply_shader_pack(&mut r, a)?;
            let loaded = self.loaded.take().ok_or("scene missing")?;
            upload_scene(&mut r, &loaded, a)?;
            let dynset = register_dynamic(&mut r, loaded.car.as_ref());
            r.wait_for_textures(Duration::from_secs(60));
            r.wait_for_videos(Duration::from_secs(20));
            let now = Instant::now();
            self.state = Some(State {
                window,
                surface,
                device,
                queue,
                r,
                dynset,
                path: loaded.path,
                label: loaded.label,
                frame: 0,
                times: Vec::new(),
                last: now,
                start: now,
            });
            Ok(())
        }
    }

    impl ApplicationHandler for App {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            if self.state.is_none()
                && let Err(e) = self.init(el)
            {
                self.error = Some(e);
                el.exit();
            }
        }

        fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
            if let Some(s) = &self.state {
                s.window.request_redraw();
            }
        }

        fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
            let a = self.args.clone();
            let Some(s) = self.state.as_mut() else { return };
            match event {
                WindowEvent::CloseRequested => el.exit(),
                WindowEvent::RedrawRequested => {
                    let total = a.warmup + a.frames;
                    let frame = match s.surface.get_current_texture() {
                        wgpu::CurrentSurfaceTexture::Success(f)
                        | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                        _ => return,
                    };
                    let view = frame
                        .texture
                        .create_view(&wgpu::TextureViewDescriptor::default());
                    let (w, h) = s.r.size();
                    let t = s.frame as f32 / total as f32;
                    let cam = s.path.camera(t, w as f32 / h as f32);
                    let dynamic = s.path.dynamic(t, &s.dynset);
                    let mut enc =
                        s.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("bench"),
                            });
                    s.r.render(&mut enc, &view, &cam, &dynamic);
                    s.queue.submit(Some(enc.finish()));
                    s.queue.present(frame);
                    let now = Instant::now();
                    if s.frame == a.warmup {
                        s.start = now;
                    } else if s.frame > a.warmup {
                        s.times.push((now - s.last).as_secs_f64() * 1e3);
                    }
                    s.last = now;
                    s.frame += 1;
                    if s.frame > total {
                        let total_t = now - s.start;
                        print_report(
                            &format!("{} (window)", s.label),
                            &Report {
                                times: s.times.clone(),
                                total: total_t,
                            },
                            &mut s.r,
                            &a,
                        );
                        el.exit();
                    }
                }
                _ => {}
            }
        }
    }

    pub fn run(args: Args, loaded: Loaded) -> Result<(), String> {
        let el = EventLoop::new().map_err(|e| e.to_string())?;
        el.set_control_flow(ControlFlow::Poll);
        let mut app = App {
            args,
            loaded: Some(loaded),
            state: None,
            error: None,
        };
        el.run_app(&mut app).map_err(|e| e.to_string())?;
        if let Some(s) = &app.state {
            let _ = &s.window;
        }
        app.error.map_or(Ok(()), Err)
    }
}

/// Smoke puffs (alpha) and sparks (additive, axis-aligned) around `centre`.
fn particle_demo(r: &mut SceneRenderer, centre: Vec3) -> Result<(), String> {
    use tmf_render::{
        Particle, ParticleBatch, ParticleBlend, ParticleTextureId, RibbonBatch, RibbonVertex, TexFormat,
        TextureImage,
    };
    let n = 64u32;
    let mut px = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let d = ((x as f32 + 0.5) / n as f32 * 2.0 - 1.0).hypot((y as f32 + 0.5) / n as f32 * 2.0 - 1.0);
            let a = (1.0 - d).clamp(0.0, 1.0).powf(1.5);
            px.extend_from_slice(&[255, 255, 255, (a * 255.0) as u8]);
        }
    }
    let tex = r.add_particle_texture(TextureImage { format: TexFormat::Rgba8, width: n, height: n, mips: vec![px], cube: false })?;
    let mut smoke = Vec::new();
    let mut sparks = Vec::new();
    for k in 0..120 {
        let f = k as f32;
        let a = f * 2.399;
        let rad = 0.4 + (f * 0.37).fract() * 3.0;
        let pos = centre + Vec3::new(a.cos() * rad, 0.5 + f * 0.05, a.sin() * rad);
        let grey = 0.6 + 0.3 * (f * 0.61).fract();
        smoke.push(Particle {
            position: pos.into(),
            rotation: f,
            size: [1.5 + f * 0.02; 2],
            color: [grey, grey, grey, 0.35],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            axis: [0.0; 3],
        });
        let dir = Vec3::new(a.cos(), 1.2 + (f * 0.13).fract(), a.sin()).normalize();
        sparks.push(Particle {
            position: (centre + dir * (1.0 + (f * 0.29).fract() * 2.5)).into(),
            rotation: 0.0,
            size: [0.08, 0.6],
            color: [1.0, 0.7, 0.3, 1.0],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            axis: dir.into(),
        });
    }
    smoke.reverse();
    // a curved dark mark 2 cm above the centre (meant to lie on the ground)
    let mut ribbon = Vec::new();
    let pt = |k: f32, side: f32| {
        let a = k * 0.15;
        let c = centre + Vec3::new(a.cos() * 6.0 - 6.0, 0.02, a.sin() * 6.0);
        let n = Vec3::new(a.cos(), 0.0, a.sin());
        RibbonVertex { position: (c + n * side * 0.2).into(), uv: [side * 0.5 + 0.5, k * 0.5], color: [0.05, 0.05, 0.05, 0.8] }
    };
    for k in 0..20 {
        let (k0, k1) = (k as f32, k as f32 + 1.0);
        ribbon.extend_from_slice(&[pt(k0, -1.0), pt(k0, 1.0), pt(k1, 1.0), pt(k0, -1.0), pt(k1, 1.0), pt(k1, -1.0)]);
    }
    r.set_ribbons(&[RibbonBatch { texture: ParticleTextureId::WHITE, blend: ParticleBlend::Alpha, vertices: &ribbon }]);
    r.set_particles(&[
        ParticleBatch { texture: tex, blend: ParticleBlend::Alpha, particles: &smoke },
        ParticleBatch { texture: tex, blend: ParticleBlend::Additive, particles: &sparks },
    ]);
    Ok(())
}

// Far enough for the sea to reach the horizon (the dome radius is ~28 km).
const SHOT_FAR: f32 = 30000.0;

fn main() {
    let a = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let loaded = if a.fv {
        load_fv(&a)
    } else {
        Ok(load_synthetic(&a))
    };
    let mut loaded = match loaded {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    if let Ok(list) = std::env::var("TMF_HIDE_MATERIALS") {
        let hide: Vec<u32> = list.split(',').filter_map(|s| s.trim().parse().ok()).collect();
        for inst in &mut loaded.scene.instances {
            if hide.contains(&inst.material) {
                inst.visible = false;
            }
        }
    }
    if let Ok(list) = std::env::var("TMF_LIST_MATERIALS") {
        let want: Vec<u32> = list.split(',').filter_map(|s| s.trim().parse().ok()).collect();
        for (n, inst) in loaded.scene.instances.iter().enumerate() {
            if !want.contains(&inst.material) {
                continue;
            }
            let t = glam::Mat4::from_cols_array_2d(&inst.transform);
            let (mut lo, mut hi) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
            let mesh = &loaded.scene.meshes[inst.mesh as usize];
            for v in &mesh.vertices {
                let p = t.transform_point3(glam::Vec3::from(v.position));
                lo = lo.min(p);
                hi = hi.max(p);
            }
            println!(
                "inst {n} mat {} mesh {} tris {} vis {} lod {} bbox {:.1},{:.1},{:.1} .. {:.1},{:.1},{:.1}",
                inst.material, inst.mesh, mesh.indices.len() / 3, inst.visible, inst.lod_level,
                lo.x, lo.y, lo.z, hi.x, hi.y, hi.z
            );
            if std::env::var_os("TMF_LIST_VERTS").is_some() && mesh.indices.len() <= 36 {
                for v in &mesh.vertices {
                    let p = t.transform_point3(glam::Vec3::from(v.position));
                    println!("  v {:.2},{:.2},{:.2} uv {:.3},{:.3} n {:.2},{:.2},{:.2}", p.x, p.y, p.z, v.uv0[0], v.uv0[1], v.normal[0], v.normal[1], v.normal[2]);
                }
            }
        }
    }
    if let Some(p) = &a.dump_materials {
        match dump_materials(&loaded.scene, loaded.car.as_ref(), loaded.source.as_ref(), p) {
            Ok(()) => println!("Materials to {}", p.display()),
            Err(e) => eprintln!("Material list: {e}"),
        }
    }
    if a.dump_vcolor {
        dump_vertex_colors(&loaded.scene);
    }
    if let Some(spec) = &a.dump_tex {
        dump_textures(loaded.source.as_ref(), spec);
    }
    let res = if a.window {
        window::run(a, loaded)
    } else {
        run_offscreen(&a, loaded)
    };
    if let Err(e) = res {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

/// `--media fade=0.4,sat=-1,hue=0.1,bright=0.1,contrast=0.3,invert=1,bloom=1,tri`: a hand-made frame for the effects.
fn media_probe(spec: &str) -> tmf_render::MediaFx {
    use tmf_media::mediatracker::ColorParams;
    let mut fx = tmf_render::MediaFx::default();
    let mut p = ColorParams { rgb: [1.0; 3], unknown: [1.0, 1.0, 1.0, 0.0], ..Default::default() };
    let mut colors = false;
    for item in spec.split(',') {
        let (k, v) = item.split_once('=').unwrap_or((item, "1"));
        let v: f32 = v.parse().unwrap_or(1.0);
        match k {
            "fade" => fx.fade = Some(([0.0; 3], v)),
            "sat" => (p.saturation, colors) = (v, true),
            "hue" => (p.hue, colors) = (v, true),
            "bright" => (p.brightness, colors) = (v, true),
            "contrast" => (p.contrast, colors) = (v, true),
            "invert" => (p.inverse, colors) = (v, true),
            "bloom" => fx.bloom = Some(v),
            "tri" => fx.overlays.push(tmf_render::MediaOverlay {
                kind: tmf_render::MediaOverlayKind::Triangles {
                    positions: vec![[-0.3, -0.3], [0.3, -0.3], [0.0, 0.3]],
                    colors: vec![[1.0, 0.2, 0.2, 1.0], [0.2, 1.0, 0.2, 1.0], [0.2, 0.2, 1.0, 1.0]],
                    triangles: vec![[0, 1, 2]],
                },
                position: [0.0, 0.5],
                rotation: 0.0,
                scale: [1.0, 1.0],
                opacity: 0.8,
                depth: 0.0,
                centered: true,
                track: 0,
            }),
            _ => eprintln!("--media: unknown {k}"),
        }
    }
    if colors {
        fx.grade = Some(tmf_render::Grade::from_params(&p, 1.0));
    }
    fx
}
