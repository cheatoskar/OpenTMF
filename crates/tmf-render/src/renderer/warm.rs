//! Changing the look (shader packs, improved look) without stopping the game: the new look is drawn once by a second,
//! tiny renderer on another thread, whose commands are thrown away. The pipelines it asks for are compiled there, and
//! the running renderer changes over when they are all in the shared memory (`crate::dev`). The picture comes from the
//! same code as ever; a pipeline the rehearsal missed is only made late, on the render thread.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use super::*;
use crate::pack::ActivePack;

/// Frames of the rehearsal: the chain's histories, its height map (every other frame) and what reads them.
const FRAMES: u32 = 6;
/// The longest wait for the compiler threads when the renderer goes away; a driver call cannot be broken off.
const DROP_WAIT: Duration = Duration::from_millis(1500);
/// Shorter preparations are not worth a word to the player.
const LONG: Duration = Duration::from_millis(500);
/// TMVS settings the chain reads as whole numbers; of the others only 0 and 0.5 are thresholds.
const STEPS: [&str; 6] = ["Quality", "SkyMode", "EngineMoon", "MSAASamples", "WaterLook", "DebugView"];

#[derive(Default)]
pub(super) struct Warm {
    /// What was asked for last and is not drawn yet; `None`: stays as it is.
    packs: Option<Vec<ActivePack>>,
    improved: Option<u32>,
    job: Option<Job>,
    /// Keys of the looks whose pipelines exist.
    known: HashSet<u64>,
    epoch: u32,
    since: Option<Instant>,
}

struct Job {
    key: u64,
    stop: Arc<AtomicBool>,
    /// Closed when the thread ends, also by a panic.
    done: mpsc::Receiver<()>,
}

impl Drop for Warm {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.stop.store(true, Relaxed);
            let _ = j.done.recv_timeout(DROP_WAIT);
        }
    }
}

/// Everything of the running renderer that decides which pipelines a frame needs.
struct Rehearsal {
    dev: Dev,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    settings: Settings,
    quality: RenderQuality,
    size: (u32, u32),
    packs: Vec<ActivePack>,
    improved: u32,
    env: Environment,
    mood: Option<tmf_mood::MoodParams>,
    water_level: Option<f32>,
    photo: Option<PhotoView>,
    pack_mode_value: f32,
    exporting: bool,
    export_samples: u32,
    /// Frames are being drawn meanwhile (not the first loading).
    running: bool,
}

impl SceneRenderer {
    /// [`Self::set_shader_packs`] in the background: the picture stays as it is until [`Self::look_frame`] changes it.
    pub fn request_shader_packs(&mut self, list: Vec<ActivePack>) {
        if !crate::MODS {
            return;
        }
        self.warm.packs = Some(list);
        self.warm.since.get_or_insert_with(Instant::now);
    }

    /// [`Self::set_improved`] in the background. Asked for in the same frame as other packs, both change at once.
    pub fn request_improved(&mut self, effects: u32) {
        if !crate::MODS {
            return;
        }
        self.warm.improved = Some(effects & crate::improved::IMPROVED_ALL);
        self.warm.since.get_or_insert_with(Instant::now);
    }

    pub(super) fn requested_packs(&self) -> Option<&[ActivePack]> {
        self.warm.packs.as_deref()
    }

    /// A requested look is not drawn yet.
    pub fn look_pending(&self) -> bool {
        self.warm.since.is_some()
    }

    /// A requested look has been in the works long enough for a message.
    pub fn look_takes_long(&self) -> bool {
        self.warm.since.is_some_and(|t| t.elapsed() >= LONG)
    }

    /// Once per frame before drawing: starts the preparation of the requested look, or changes over when it is ready.
    /// Returns the packs that failed, as [`Self::set_shader_packs`].
    pub fn look_frame(&mut self) -> Vec<(String, String)> {
        let mut unprepared = None;
        if let Some(j) = self.warm.job.take_if(|j| j.done.try_recv() == Err(mpsc::TryRecvError::Disconnected))
            && !j.stop.load(Relaxed)
        {
            self.warm.known.insert(j.key);
        }
        if self.warm.since.is_none() {
            return Vec::new();
        }
        if self.warm.epoch != self.device.epoch() {
            self.warm.epoch = self.device.epoch();
            self.warm.known.clear();
        }
        if self.time_rendered {
            let now = self.look_key(&self.pack_list, self.improved);
            self.warm.known.insert(now);
        }
        let improved = self.warm.improved.unwrap_or(self.improved);
        let key = self.look_key(self.warm.packs.as_ref().unwrap_or(&self.pack_list), improved);
        // `TMF_LOOK_SYNC` (measurements): everything on the render thread, as before there was a rehearsal.
        if !self.warm.known.contains(&key) && std::env::var_os("TMF_LOOK_SYNC").is_none() {
            match &self.warm.job {
                Some(j) if j.key == key => return Vec::new(),
                Some(j) => {
                    j.stop.store(true, Relaxed);
                    return Vec::new();
                }
                None => match self.rehearse(key, improved) {
                    Ok(job) => {
                        self.warm.job = Some(job);
                        return Vec::new();
                    }
                    Err(e) => unprepared = Some(e),
                },
            }
        }
        if let Some(e) = unprepared {
            eprintln!("Shader preparation without a thread ({e}): compiled now");
        }
        // Another look's preparation is of no use any more.
        if let Some(j) = &self.warm.job {
            j.stop.store(true, Relaxed);
        }
        let packs = self.warm.packs.take();
        self.set_improved(improved);
        packs.map(|p| self.set_shader_packs(p)).unwrap_or_default()
    }

    /// A set look replaces a requested one.
    pub(super) fn drop_request(&mut self, packs: bool, improved: bool) {
        if packs {
            self.warm.packs = None;
        }
        if improved {
            self.warm.improved = None;
        }
        if self.warm.packs.is_none() && self.warm.improved.is_none() {
            self.warm.since = None;
        }
    }

    /// Two looks with the same key need the same pipelines.
    fn look_key(&self, packs: &[ActivePack], improved: u32) -> u64 {
        let mut h = std::hash::DefaultHasher::new();
        let s = &self.settings;
        (improved, self.format, s.msaa, s.alpha_to_coverage, s.post_fx, s.debug_view as u32, self.exporting).hash(&mut h);
        self.photo.map(|v| v.plain.runs()).hash(&mut h);
        self.mood.as_ref().map(|m| m.is_night).hash(&mut h);
        for p in packs {
            (Arc::as_ptr(&p.pack) as usize, &p.pack.id, &p.state.pass_off).hash(&mut h);
            let host = p.pack.host_params(&p.state);
            for v in [host.shafts, host.shaft_decay, host.ao, host.glow] {
                v.map(|v| v > 0.0).hash(&mut h);
            }
            let t = &host.tmvs;
            for (k, set) in tmf_shaderpack::TMVS_KEYS.iter().zip(&t.0) {
                let v = t.get(k.key);
                let step = if STEPS.contains(&k.key) { v as i32 } else { i32::from(v > 0.0) + i32::from(v > 0.5) + i32::from(v >= 0.99) };
                (set.is_some(), step).hash(&mut h);
            }
        }
        h.finish()
    }

    fn rehearse(&self, key: u64, improved: u32) -> std::io::Result<Job> {
        let r = Rehearsal {
            dev: self.device.dry(),
            queue: self.queue.clone(),
            format: self.format,
            settings: Settings { gpu_timing: false, loader_threads: 1, ..self.settings },
            quality: self.quality,
            size: self.fsr.full,
            packs: self.warm.packs.clone().unwrap_or_else(|| self.pack_list.clone()),
            improved,
            env: self.env,
            mood: self.mood.clone(),
            water_level: self.water_level,
            photo: self.photo,
            pack_mode_value: self.pack_mode_value,
            exporting: self.exporting,
            export_samples: self.export_samples,
            running: self.time_rendered,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (alive, done) = mpsc::channel::<()>();
        let stopped = stop.clone();
        std::thread::Builder::new().name("tmf-render-look".into()).spawn(move || {
            let _alive = alive;
            r.run(&stopped);
        })?;
        Ok(Job { key, stop, done })
    }
}

/// Compiler threads: two cores stay with the game, and its other threads want a share of the rest.
fn threads() -> usize {
    let n = std::thread::available_parallelism().map_or(2, |n| n.get());
    n.saturating_sub(2).clamp(1, 8)
}

impl Rehearsal {
    fn run(self, stop: &AtomicBool) {
        crate::activity::quiet_thread();
        if self.running {
            crate::dev::background_priority();
        }
        let t0 = Instant::now();
        // Its passes hold stand-ins and are never submitted: whatever wgpu finds wrong with them does not matter.
        let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::dev::caught(&self.dev, || self.draw(stop))));
        let plan = self.dev.take_plan();
        let t1 = Instant::now();
        self.dev.make_all(&plan, threads(), self.running, stop);
        if drawn.is_err() {
            eprintln!("Look rehearsal failed: the rest compiles while drawing");
        }
        if !stop.load(Relaxed) && !plan.is_empty() {
            println!("Look prepared: {} pipelines in {:.2} s (rehearsal {:.2} s)", plan.len(), t1.elapsed().as_secs_f64(), (t1 - t0).as_secs_f64());
        }
        self.dev.save_cache();
    }

    fn draw(&self, stop: &AtomicBool) {
        let mut r = SceneRenderer::with_dev(&self.dev, &self.queue, self.format, self.settings, self.dev.adapter());
        r.resize(self.size.0, self.size.1);
        r.set_quality(self.quality);
        r.set_mood(self.mood.as_ref());
        r.load_scene(&triangle(), Arc::new(crate::texture::NoTextures));
        r.env = self.env;
        r.water_level = self.water_level;
        r.pack_mode_value = self.pack_mode_value;
        r.exporting = self.exporting;
        r.export_samples = self.export_samples;
        r.set_improved(self.improved);
        r.set_shader_packs(self.packs.clone());
        r.set_photo(self.photo);
        r.set_time(Some(100.0));
        r.set_time_step(Some(0.25));
        let target = self.dev.create_texture(&wgpu::TextureDescriptor {
            label: Some("tmf-render-rehearsal"),
            size: wgpu::Extent3d { width: self.size.0, height: self.size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = target.create_view(&Default::default());
        let aspect = self.size.0 as f32 / self.size.1.max(1) as f32;
        for k in 0..FRAMES {
            if stop.load(Relaxed) {
                return;
            }
            // A car on the move: spray, trail and head light follow it.
            let at = Vec3::new(k as f32 * 3.0, 1.0, 0.0);
            r.set_headlight_pose(Some(Mat4::from_translation(at)));
            r.car_wheels.get_or_insert([1.2, -1.2, 0.8, -0.3]);
            // With and without the game's clouds, for the realistic ones need them.
            r.clouds = (k % 2 == 0).then(no_clouds);
            // Half of the frames as if it were in the water, which it may reach later.
            if k >= FRAMES / 2 {
                r.water_level.get_or_insert(0.0);
                r.splash_test = 2;
            }
            let eye = at + Vec3::new(0.0, 4.0, -10.0);
            // The light shafts only run with the sun in the picture.
            let set = r.packs.as_ref().and_then(crate::pack::Packs::host_params).unwrap_or_default().tmvs;
            let sun = crate::tmvs::regs::light_world(&set, Some(r.env.sun_dir.normalize_or_zero())).unwrap_or(r.env.sun_dir);
            let look = if k % 3 == 1 { eye + sun * 10.0 } else { at };
            let camera = Camera::look_at(eye, look, 1.2, aspect, 0.3, 5000.0);
            let mut encoder = self.dev.create_command_encoder(&Default::default());
            r.render(&mut encoder, &view, &camera, &[]);
        }
    }
}

/// A cloud layer without a cloud: what depends on the game having one.
fn no_clouds() -> CloudLayer {
    CloudLayer { data: Default::default(), tex: ParticleTextureId::WHITE, cache: Default::default(), alpha: None }
}

/// Something solid for the passes that draw the track's shadow casters.
fn triangle() -> RenderScene {
    let vertex = |x: f32, z: f32| tmf_scene::Vertex { position: [x, 0.0, z], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] };
    RenderScene {
        meshes: vec![Mesh { vertices: vec![vertex(-50.0, -50.0), vertex(0.0, 50.0), vertex(50.0, -50.0)], indices: vec![0, 1, 2] }],
        materials: vec![Default::default()],
        instances: vec![tmf_scene::Instance {
            mesh: 0,
            material: 0,
            transform: Mat4::IDENTITY.to_cols_array_2d(),
            layer: tmf_scene::RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        }],
        ..Default::default()
    }
}

#[cfg(test)]
pub(in crate::renderer) mod tests {
    use super::*;

    pub(in crate::renderer) fn renderer() -> Option<(wgpu::Device, wgpu::Queue, SceneRenderer)> {
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: crate::wanted_features(&adapter),
            required_limits: crate::wanted_limits(&adapter),
            ..Default::default()
        }))
        .ok()?;
        let mut r = SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, Settings::default(), Some(&adapter));
        r.resize(640, 400);
        r.load_scene(&triangle(), Arc::new(crate::texture::NoTextures));
        Some((device, queue, r))
    }

    /// A pack in the hdr slot that drives the TMVS chain; `body` ends its shader.
    pub(in crate::renderer) fn pack(name: &str, body: &str) -> ActivePack {
        let keys = ["ShadowStrength", "LongShadows", "VolumetricLight", "GlobalIllumination", "Rain", "Wetness", "NeonTrail", "TAA", "GameHdr", "GameMaterials"];
        pack_with(name, body, &keys)
    }

    fn pack_with(name: &str, body: &str, keys: &[&str]) -> ActivePack {
        let dir = std::env::temp_dir().join(format!("tmf-warm-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shader = format!(
            "@group(1) @binding(0) var scene_tex: texture_2d<f32>;\n@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {{\n    return textureSampleLevel(scene_tex, samp, in.uv, 0.0) * params.Gain{body};\n}}\n"
        );
        std::fs::write(dir.join("p.wgsl"), shader).unwrap();
        let hosted: String = keys.iter().map(|k| format!(r#",{{"name":"{k}","type":"float","default":1,"min":0,"max":1,"host":"tmvs.{k}"}}"#)).collect();
        std::fs::write(
            dir.join("plugin.json"),
            format!(
                r#"{{"id":"{name}","name":"t","version":"1.0.0","kind":"shader","abi":1,"games":["opentmf"],"permissions":["shader"],
                "shader":{{"slot":"hdr","needs":["depth"],"passes":[{{"name":"p","shader":"p.wgsl","inputs":["scene"],"output":"scene"}}],
                "params":[{{"name":"Gain","type":"float","default":1,"min":0,"max":2}}{hosted}]}}}}"#
            ),
        )
        .unwrap();
        let p = tmf_shaderpack::Pack::load(&dir, None).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        ActivePack { state: p.default_state(), pack: Arc::new(p) }
    }

    fn frames(device: &wgpu::Device, queue: &wgpu::Queue, r: &mut SceneRenderer, n: u32) {
        let t = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 640, height: 400, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let camera = Camera::look_at(Vec3::new(0.0, 10.0, -30.0), Vec3::ZERO, 1.2, 1.6, 0.3, 5000.0);
        for _ in 0..n {
            let mut enc = device.create_command_encoder(&Default::default());
            r.render(&mut enc, &t.create_view(&Default::default()), &camera, &[]);
            queue.submit([enc.finish()]);
        }
    }

    /// Frames of the old look until the new one is in; what failed.
    fn wait(device: &wgpu::Device, queue: &wgpu::Queue, r: &mut SceneRenderer) -> Vec<(String, String)> {
        let t0 = Instant::now();
        loop {
            let failed = r.look_frame();
            if !r.look_pending() {
                return failed;
            }
            assert!(t0.elapsed() < Duration::from_secs(600), "never ready");
            frames(device, queue, r, 1);
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// One test, for the pipeline memory's counter is the process's: a switched-on look has all its pipelines, the last
    /// wish wins, a broken pack is reported, and dropping the renderer in the middle of it is safe. Needs a GPU adapter, skips
    /// without one. Shaders take minutes with an unoptimised naga:
    /// `cargo test -p tmf-render --config profile.dev.package.naga.opt-level=3 -- --ignored looks_change`.
    #[test]
    #[ignore = "minutes in a debug build"]
    fn looks_change_without_pipelines_on_the_render_thread() {
        let Some((device, queue, mut r)) = renderer() else { return };
        r.clouds = Some(no_clouds());
        frames(&device, &queue, &mut r, 3);
        // The improved look's own sky, then the same clouds in the TMVS chain.
        r.request_improved(crate::improved::IMPROVED_ALL);
        wait(&device, &queue, &mut r);
        let before = r.device.compiled();
        frames(&device, &queue, &mut r, 4);
        assert!(r.improved_sky.is_some());
        assert_eq!(r.device.compiled(), before, "the rehearsal missed the improved sky");
        r.request_improved(0);
        r.request_shader_packs(vec![pack_with("clouds", "", &["VolumetricClouds", "VolumetricLight"])]);
        assert!(wait(&device, &queue, &mut r).is_empty());
        let before = r.device.compiled();
        frames(&device, &queue, &mut r, 6);
        assert_eq!(r.device.compiled(), before, "the rehearsal missed the realistic clouds");
        r.request_shader_packs(Vec::new());
        wait(&device, &queue, &mut r);
        let (a, b) = (pack("a", ""), pack("b", " * 0.5"));

        r.request_shader_packs(vec![a.clone()]);
        r.request_improved(crate::improved::IMPROVED_ALL);
        assert!(r.look_frame().is_empty() && r.look_pending() && r.pack_list.is_empty() && r.improved() == 0, "the old look stays");
        assert!(wait(&device, &queue, &mut r).is_empty());
        assert_eq!((r.pack_list.len(), r.improved()), (1, crate::improved::IMPROVED_ALL));
        let before = r.device.compiled();
        frames(&device, &queue, &mut r, 10);
        assert_eq!(r.device.compiled(), before, "the rehearsal missed pipelines");

        // Off and on again costs nothing any more, a value without a threshold neither.
        r.request_shader_packs(Vec::new());
        r.request_improved(0);
        assert!(r.look_frame().is_empty() && !r.look_pending() && r.pack_list.is_empty());
        frames(&device, &queue, &mut r, 2);
        let mut c = a.clone();
        a.pack.set_float(&mut c.state, "Gain", 1.5).unwrap();
        r.request_shader_packs(vec![c]);
        r.request_improved(crate::improved::IMPROVED_ALL);
        assert!(r.look_frame().is_empty() && !r.look_pending() && r.pack_list.len() == 1);

        // The last wish while one is in the works.
        r.request_shader_packs(vec![b.clone()]);
        r.look_frame();
        r.request_shader_packs(Vec::new());
        r.look_frame();
        r.request_shader_packs(vec![b.clone()]);
        wait(&device, &queue, &mut r);
        assert!(r.pack_list.len() == 1 && Arc::ptr_eq(&r.pack_list[0].pack, &b.pack));

        r.request_improved(0);
        r.request_shader_packs(vec![a]);
        r.look_frame();
        let t0 = Instant::now();
        drop(r);
        assert!(t0.elapsed() < DROP_WAIT + Duration::from_millis(500));
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }
}
