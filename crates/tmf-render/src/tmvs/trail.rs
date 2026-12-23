//! TMVS NeonTrail (src/pipeline.cpp:2010-2560, trail.wgsl): a glowing line behind the player's car, its points in a
//! ring buffer texture. Deviations: the points are written from the CPU (TMVS draws them, as it may have to find the car
//! in the depth buffer; our renderer always knows it), and every split screen view has its own ring. TrailKeepRuns is left
//! out on purpose: the line of an earlier run is a driving line (PLUGIN-API.md 10), so every new run clears the ring.

use super::regs::FrameIn;
use super::{Gpu, Pass, F16};
use glam::Vec3;
use tmf_shaderpack::TmvsValues;

/// pipeline.h:779-800
const WIDTH: u32 = 128;
const HEIGHT: u32 = 128;
const POINTS: u32 = WIDTH * HEIGHT;
const MIN_STEP: f32 = 0.3;
const TELEPORT: f32 = 60.0;

/// RainRegs (screen.wgsl), one set per line.
const VC: usize = 37;
const VC_STRIDE: u64 = 768;

/// What the renderer knows of the drive (plugin.cpp:6134-6164).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TrailIn {
    /// Split screen view the frame belongs to.
    pub view: usize,
    /// Counters of loaded maps, race starts and respawns.
    pub map: u32,
    pub run: u64,
    pub respawns: u32,
}

/// The ring's bookkeeping (`m_trail*`), without the GPU.
struct Ring {
    reset: bool,
    broken: bool,
    /// Next point to write, points kept (up to `POINTS`).
    head: u32,
    count: u32,
    /// Time since the last point, since the reset.
    clock: f32,
    time: f32,
    kept: Option<Vec3>,
    seen: Vec3,
    seen_at: f32,
    /// The first point of this run.
    run_at: Option<Vec3>,
    respawn_at: f32,
    last: Option<TrailIn>,
    last_time: Option<f32>,
}

impl Default for Ring {
    fn default() -> Ring {
        Ring {
            reset: true,
            broken: true,
            head: 0,
            count: 0,
            clock: 0.0,
            time: 0.0,
            kept: None,
            seen: Vec3::ZERO,
            seen_at: -100.0,
            run_at: None,
            respawn_at: -100.0,
            last: None,
            last_time: None,
        }
    }
}

/// A frame's result: the ring slot to write (point, stamp, negative = a new line starts) and the points to draw.
#[derive(Debug, PartialEq)]
struct Step {
    write: Option<(u32, [f32; 4])>,
    points: u32,
    next: u32,
}

impl Ring {
    /// plugin.cpp:6134-6164: a new map starts it over, so does a restart; a respawn starts a new line.
    fn observe(&mut self, now: TrailIn) {
        match self.last {
            Some(l) if l.map == now.map => {
                if l.run != now.run {
                    self.reset = true;
                } else if now.respawns > l.respawns {
                    self.broken = true;
                    self.respawn_at = self.time;
                }
            }
            _ => self.reset = true,
        }
        self.last = Some(now);
    }

    /// pipeline.cpp:2290-2480. `driving`: the player drives (no replay, no export).
    fn step(&mut self, now: f32, car: Option<Vec3>, driving: bool) -> Step {
        let dt = self.last_time.map_or(0.0, |l| (now - l).max(0.0));
        self.last_time = Some(now);
        // A restart nobody announced: the car jumped far, or is back where the run began after frames without it.
        if let Some(car) = car.filter(|_| !self.reset && driving && self.time - self.respawn_at > 1.0) {
            let since = self.time - self.seen_at;
            if since < 0.5 {
                self.reset = car.distance(self.seen) > f32::max(TELEPORT, (since + dt) * 350.0);
            } else if let (Some(kept), Some(began)) = (self.kept, self.run_at) {
                self.reset = car.distance(kept) > TELEPORT && car.distance(began) < 12.0;
            }
        }
        if self.reset {
            // The texture keeps its old points: none outside [next - points, next) is ever used.
            *self = Ring { reset: false, last: self.last, last_time: self.last_time, ..Ring::default() };
        }
        self.time += dt;
        self.clock += dt;
        match car {
            Some(car) => {
                self.seen = car;
                self.seen_at = self.time;
            }
            None => self.broken = true,
        }
        let mut live = false;
        let mut write = None;
        if let Some(car) = car.filter(|_| driving && dt > 0.0) {
            live = true;
            // Never 0 (= no car).
            let stamp = self.time + 1.0;
            write = Some((self.head, car.extend(if self.broken { -stamp } else { stamp }).to_array()));
            // Kept 60 times a second while the car moves, and every metre; closer than 30 cm is no line.
            let moved = self.kept.map(|k| car.distance(k));
            let keep = match moved {
                Some(m) => {
                    live = m >= MIN_STEP;
                    (self.clock >= 1.0 / 60.0 && m >= MIN_STEP) || m >= 1.0
                }
                None => self.clock >= 1.0 / 30.0,
            };
            if keep {
                self.clock = match moved {
                    Some(m) if m >= 1.0 => 0.0,
                    Some(_) => self.clock % (1.0 / 60.0),
                    None => self.clock % (1.0 / 30.0),
                };
                self.kept = Some(car);
                self.run_at.get_or_insert(car);
                self.broken = false;
                self.head = (self.head + 1) % POINTS;
                self.count = (self.count + 1).min(POINTS);
                live = false;
            }
        }
        // The kept points plus the live end.
        Step {
            write,
            points: if live { (self.count + 1).min(POINTS) } else { self.count },
            next: if live { (self.head + 1) % POINTS } else { self.head },
        }
    }
}

struct RingGpu {
    texture: wgpu::Texture,
    ubuf: wgpu::Buffer,
    /// Per line: the registers and the ring.
    groups: [wgpu::BindGroup; 2],
}

struct TrailGpu {
    bgl2: wgpu::BindGroupLayout,
    ib: wgpu::Buffer,
    /// Without and with the coverage target.
    pipes: [wgpu::RenderPipeline; 2],
}

/// One view's trail.
#[derive(Default)]
struct View {
    ring: Ring,
    gpu: Option<RingGpu>,
}

#[derive(Default)]
pub(super) struct Trail {
    views: Vec<View>,
    gpu: Option<TrailGpu>,
}

impl TrailGpu {
    fn new(device: &crate::dev::Dev, g: &Gpu) -> TrailGpu {
        use wgpu::util::DeviceExt;
        // pipeline.cpp:2243-2256 (indices of the last quad end at 65535).
        let idx: Vec<u16> = (0..POINTS).flat_map(|q| [0, 1, 2, 2, 1, 3].map(|k| (q * 4 + k) as u16)).collect();
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("tmvs-trail-ib"),
            contents: bytemuck::cast_slice(&idx),
            usage: wgpu::BufferUsages::INDEX,
        });
        let bgl2 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-tmvs-trail"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new((VC * 16) as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-tmvs-trail"),
            bind_group_layouts: &[Some(&g.bgl0), Some(&g.bgl1), Some(&bgl2)],
            immediate_size: 0,
        });
        let one = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
        let target = |write_mask| Some(wgpu::ColorTargetState { format: F16, blend: Some(wgpu::BlendState { color: one, alpha: one }), write_mask });
        let targets = [target(wgpu::ColorWrites::COLOR), target(wgpu::ColorWrites::ALPHA)];
        let pipe = |entry, n: usize| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &g.module, entry_point: Some("trailVS"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState { module: &g.module, entry_point: Some(entry), compilation_options: Default::default(), targets: &targets[..n] }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipes = [pipe("PS_Trail", 1), pipe("PS_TrailMasked", 2)];
        TrailGpu { bgl2, ib, pipes }
    }

    fn ring(&self, device: &crate::dev::Dev) -> RingGpu {
        // The points in the upper half, the car's up at each point in the lower half.
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tmvs-trail-points"),
            size: wgpu::Extent3d { width: WIDTH, height: HEIGHT * 2, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmvs-trail-regs"),
            size: VC_STRIDE * 2,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let groups = std::array::from_fn(|k| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-tmvs-trail"),
                layout: &self.bgl2,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &ubuf,
                            offset: k as u64 * VC_STRIDE,
                            size: wgpu::BufferSize::new((VC * 16) as u64),
                        }),
                    },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&view) },
                ],
            })
        });
        RingGpu { texture, ubuf, groups }
    }
}

impl Trail {
    /// Every trail starts over (the chain rested, pipeline.cpp:4014).
    pub(super) fn reset(&mut self) {
        for v in &mut self.views {
            v.ring.reset = true;
        }
    }

    /// Records the car and adds the lines to `hdr` (linear light); `mask`: the coverage for PS_TAA. Returns whether
    /// `mask` was drawn.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &mut self,
        g: &mut Gpu,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        s: &TmvsValues,
        inp: &FrameIn,
        nd: &wgpu::TextureView,
        hdr: &wgpu::TextureView,
        mask: Option<&wgpu::TextureView>,
    ) -> bool {
        let strength = s.get("NeonTrail");
        if strength <= 0.0 {
            if let Some(v) = self.views.get_mut(inp.trail.view) {
                v.ring.reset = true;
            }
            return false;
        }
        if self.views.len() <= inp.trail.view {
            self.views.resize_with(inp.trail.view + 1, View::default);
        }
        let gpu = self.gpu.get_or_insert_with(|| TrailGpu::new(device, g));
        let view = &mut self.views[inp.trail.view];
        let ring_gpu = view.gpu.get_or_insert_with(|| gpu.ring(device));
        let ring = &mut view.ring;
        ring.observe(inp.trail);
        let step = ring.step(inp.time, inp.car.map(|c| c.position), !inp.cinematic);
        if let (Some((slot, point)), Some(car)) = (step.write, inp.car) {
            for (value, half) in [(point, 0), (car.up.extend(1.0).to_array(), HEIGHT)] {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &ring_gpu.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x: slot % WIDTH, y: slot / WIDTH + half, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    bytemuck::cast_slice(&value),
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(16), rows_per_image: Some(1) },
                    wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                );
            }
        }
        if step.points < 2 {
            return false;
        }

        let tv = super::regs::tmvs_view(&inp.view, &inp.proj);
        let mut vc = [[0.0f32; 4]; VC];
        for (j, a) in [tv.right, tv.up, tv.fwd].into_iter().enumerate() {
            vc[j] = [a.x, a.y, a.z, -a.dot(inp.cam)];
        }
        let (w, h) = (inp.size.0.max(1) as f32, inp.size.1.max(1) as f32);
        // Before TAA: the frame's own projection, jitter included.
        vc[3] = tv.proj;
        vc[4] = [-inp.proj.z_axis.z, inp.proj.w_axis.z, 2.0 / w, 2.0 / h];
        // Unwrapped indices: next + POINTS keeps them positive.
        vc[16] = [step.points as f32, (step.next + POINTS) as f32, ring.time + 1.0, s.get("TrailDuration")];
        // Two lines from the rear tyres, or one from the middle of the car.
        let tyres = s.get("TrailTyres") > 0.5;
        let lines = if tyres { 2 } else { 1 };
        const STEP: usize = VC_STRIDE as usize / 16;
        let mut both = [[0.0f32; 4]; STEP * 2];
        for (k, offset) in [if tyres { -0.75 } else { 0.0 }, 0.75].into_iter().take(lines).enumerate() {
            vc[17] = [offset, s.get("TrailWidth") * 0.5, 0.0, 0.0];
            both[k * STEP..][..VC].copy_from_slice(&vc);
        }
        queue.write_buffer(&ring_gpu.ubuf, 0, bytemuck::cast_slice(&both));

        let colour = s.color("TrailColor").map(|c| c * strength * 2.0);
        let pass = Pass::new("PS_Trail", hdr, F16).s(0, nd).p0([colour[0], colour[1], colour[2], 0.0]);
        let (b0, b1) = g.bind_groups(device, queue, &pass);
        let writes = g.prof.as_mut().and_then(|t| t.pass("PS_Trail"));
        let target = |view, load| Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } });
        let attachments = [target(hdr, wgpu::LoadOp::Load), mask.and_then(|m| target(m, wgpu::LoadOp::Clear(wgpu::Color::BLACK)))];
        let used = 1 + usize::from(mask.is_some());
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("PS_Trail"),
            color_attachments: &attachments[..used],
            depth_stencil_attachment: None,
            timestamp_writes: writes,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(&gpu.pipes[used - 1]);
        rp.set_bind_group(0, &b0, &[]);
        rp.set_bind_group(1, &b1, &[]);
        rp.set_index_buffer(gpu.ib.slice(..), wgpu::IndexFormat::Uint16);
        for group in &ring_gpu.groups[..lines] {
            rp.set_bind_group(2, group, &[]);
            rp.draw_indexed(0..(step.points - 1) * 6, 0, 0..1);
        }
        mask.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.01;

    struct Drive {
        ring: Ring,
        t: f32,
        x: f32,
        game: TrailIn,
        driving: bool,
    }

    impl Drive {
        fn new() -> Drive {
            Drive { ring: Ring::default(), t: 1.0, x: 0.0, game: TrailIn::default(), driving: true }
        }
        /// `n` frames of 10 ms, `v` metres each.
        fn go(&mut self, n: usize, v: f32) -> Step {
            let mut last = Step { write: None, points: 0, next: 0 };
            for _ in 0..n {
                self.t += DT;
                self.x += v;
                self.ring.observe(self.game);
                last = self.ring.step(self.t, Some(Vec3::new(self.x, 0.0, 0.0)), self.driving);
            }
            last
        }
    }

    #[test]
    fn points_follow_the_drive() {
        let mut d = Drive::new();
        // Standing: one point, then nothing closer than 30 cm.
        d.go(100, 0.0);
        assert_eq!(d.ring.count, 1);
        // 0.5 m a frame: 60 a second at most, so every second frame.
        d.go(100, 0.5);
        assert!((50..=61).contains(&(d.ring.count - 1)), "{}", d.ring.count);
        // 2 m a frame: every frame.
        let before = d.ring.count;
        let s = d.go(10, 2.0);
        assert_eq!(d.ring.count, before + 10);
        assert_eq!((s.points, s.next), (d.ring.count, d.ring.head));
        // A frame at the same time (a screenshot, a paused game) records nothing and draws the same.
        let same = d.ring.step(d.t, Some(Vec3::new(d.x, 0.0, 0.0)), true);
        assert_eq!((same.write, same.points), (None, s.points));
    }

    #[test]
    fn every_new_run_clears_the_trail() {
        let mut d = Drive::new();
        for run in 1..=3 {
            assert!(d.go(50, 2.0).points > 40);
            // Also while a replay plays: the run before it must not show there.
            d.driving = run != 2;
            (d.game.run, d.x) = (run, 0.0);
            let s = d.go(1, 0.0);
            assert!(s.points <= 1, "{}", s.points);
            assert_eq!(s.write.map(|w| w.1[3] < 0.0), d.driving.then_some(true), "a new line");
            d.driving = true;
        }
    }

    #[test]
    fn jumps_respawns_and_maps() {
        // An unannounced jump of 200 m is a restart; a respawn only breaks the line.
        let mut d = Drive::new();
        d.go(200, 2.0);
        d.x -= 200.0;
        d.go(1, 0.0);
        assert!(d.ring.count <= 1);
        let mut d = Drive::new();
        d.go(200, 2.0);
        let before = d.ring.count;
        (d.game.respawns, d.x) = (1, d.x - 200.0);
        let s = d.go(1, 0.0);
        assert!(s.write.unwrap().1[3] < 0.0 && d.ring.count >= before);
        // A replay records nothing, wherever it seeks, and leaves the trail.
        d.driving = false;
        d.go(5, 300.0);
        d.go(5, -300.0);
        assert!(d.ring.count >= before && d.go(1, 1.0).write.is_none());
        // Without the car (a gap) the next point starts a new line.
        d.driving = true;
        d.t += DT;
        assert!(d.ring.step(d.t, None, true).write.is_none() && d.ring.broken);
        d.game.map = 1;
        d.go(1, 0.0);
        assert!(d.ring.count <= 1, "a new map");
    }

    #[test]
    fn the_ring_wraps() {
        let mut d = Drive::new();
        let s = d.go(POINTS as usize + 100, 2.0);
        assert_eq!((d.ring.count, s.points), (POINTS, POINTS));
        assert!(s.next < POINTS);
    }
}
