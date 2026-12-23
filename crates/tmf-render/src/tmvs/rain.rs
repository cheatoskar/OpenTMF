//! Rain, splashes, spray and snow over the finished image (pipeline.cpp:2558-2622 `ensureRain`, 2947-3181 `drawRain`,
//! vertex shaders screen.wgsl `dropVS`..`sprayVS`, `waterVS`), the car in the water last (water.rs).

use super::regs::FrameIn;
use super::water::{Probe, Water};
use super::{Gpu, Pass};
use glam::Vec3;
use std::collections::HashMap;
use tmf_shaderpack::TmvsValues;

/// pipeline.h:725-729
const RAIN_DROPS: u32 = 24000;
const RAIN_SPLASHES: u32 = 5200;
const RAIN_CHUNK: u32 = 12000;
const SPRAY_PARTICLES: u32 = 700;
const SNOW_FLAKES: u32 = 64000;

/// RainRegs (screen.wgsl): c0..c36.
const VC: usize = 37;
/// One register set per draw kind (base, splash near, splash far, snow, then one per water draw), uniform-offset aligned.
const VC_STRIDE: u64 = 768;
const VC_SLOTS: usize = 4 + WATER_DRAWS;
/// drawWater: four entries of six draws, wake, bow wave, drips (pipeline.cpp:2922-2943).
const WATER_DRAWS: usize = 27;

/// The textures the particles read: group 1 of the pixel shaders and group 2 of the vertex shaders.
pub(super) struct Inputs<'a> {
    pub nd: &'a wgpu::TextureView,
    /// The game's image (TMVS `in.color`), linear (the chain's `game`).
    pub game: &'a wgpu::TextureView,
    pub sky_avg: &'a wgpu::TextureView,
    pub spill: Option<&'a wgpu::TextureView>,
    pub lin_z: &'a wgpu::TextureView,
    pub height: Option<&'a wgpu::TextureView>,
    pub ceiling: Option<&'a wgpu::TextureView>,
    /// The height map's placement (`m_heightOrigin`, `m_heightWorld`).
    pub map: [f32; 3],
    /// `m_waterAtlas` (water.rs), bound while the car is in the water.
    pub atlas: &'a wgpu::TextureView,
    pub probe: &'a Probe,
}

pub(super) struct Rain {
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    bgl2: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    ubuf: wgpu::Buffer,
    pipes: HashMap<(&'static str, &'static str, wgpu::TextureFormat), wgpu::RenderPipeline>,
    groups: HashMap<[wgpu::TextureView; 3], [wgpu::BindGroup; VC_SLOTS]>,
    /// `m_adapted` stand-in: the auto exposure lives in the packs; log2(0.2) leaves the particles' exposure neutral.
    adapted: wgpu::TextureView,
    camera_velocity: Vec3,
    rain_camera: Option<Vec3>,
    /// `m_carPrev` (valid with a pose), `m_carVelocity`.
    car_prev: Option<Vec3>,
    car_velocity: Vec3,
    /// The previous frame's view rows and projection (vc0..vc3 as `m_prevView`, `m_prevProjection` give them).
    previous: Option<[[f32; 4]; 4]>,
    water: Water,
}

/// pipeline.cpp:4456: the particles run; `splashing`: the car may splash (water level and car known).
pub(super) fn wanted(s: &TmvsValues, splashing: bool) -> bool {
    s.get("Rain") > 0.0 || s.get("Wetness") > 0.0 || s.get("Snow") > 0.0 || s.get("SnowCover") > 0.0 || splashing
}

impl Rain {
    pub(super) fn new(device: &crate::dev::Dev, queue: &wgpu::Queue, g: &Gpu) -> Rain {
        use wgpu::util::DeviceExt;
        let quads = (RAIN_DROPS + RAIN_SPLASHES).max(SNOW_FLAKES);
        let mut state: u32 = 0x2545_F491;
        let mut random = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / 16_777_216.0
        };
        const CORNERS: [[f32; 2]; 4] = [[-1.0, 0.0], [1.0, 0.0], [-1.0, 1.0], [1.0, 1.0]];
        let mut v: Vec<f32> = Vec::with_capacity(quads as usize * 4 * 6);
        for _ in 0..quads {
            let seed = [random(), random(), random(), random()];
            for c in CORNERS {
                v.extend_from_slice(&seed);
                v.extend_from_slice(&c);
            }
        }
        let mut idx: Vec<u16> = Vec::with_capacity(RAIN_CHUNK as usize * 6);
        for q in 0..RAIN_CHUNK {
            let b = (q * 4) as u16;
            idx.extend_from_slice(&[b, b + 1, b + 2, b + 2, b + 1, b + 3]);
        }
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("tmvs-rain-vb"),
            contents: bytemuck::cast_slice(&v),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("tmvs-rain-ib"),
            contents: bytemuck::cast_slice(&idx),
            usage: wgpu::BufferUsages::INDEX,
        });
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let bgl2 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-tmvs-rain"),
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
                tex(1),
                tex(2),
                tex(3),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-tmvs-rain"),
            bind_group_layouts: &[Some(&g.bgl0), Some(&g.bgl1), Some(&bgl2)],
            immediate_size: 0,
        });
        let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmvs-rain-regs"),
            size: VC_STRIDE * VC_SLOTS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let adapted = device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("tmvs-rain-adapted"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: super::F16,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                bytemuck::cast_slice(&[crate::pack::f16_bits(0.2f32.log2()), 0, 0, 0x3c00]),
            )
            .create_view(&Default::default());
        Rain { vb, ib, bgl2, layout, ubuf, pipes: HashMap::new(), groups: HashMap::new(), adapted, camera_velocity: Vec3::ZERO, rain_camera: None, car_prev: None, car_velocity: Vec3::ZERO, previous: None, water: Water::default() }
    }
}

impl Rain {
    fn pipe(&mut self, device: &crate::dev::Dev, g: &Gpu, vs: &'static str, fs: &'static str, format: wgpu::TextureFormat, linear: u32) -> wgpu::RenderPipeline {
        // `linear` follows from `fs`.
        if let Some(p) = self.pipes.get(&(vs, fs, format)) {
            return p.clone();
        }
        let one = wgpu::BlendFactor::One;
        // Rain additive (ONE/ONE), snow and the water blended over the image (ONE/INVSRCALPHA, pipeline.cpp:3160, 2915).
        let dst = if fs == "PS_SnowFlake" || fs == "PS_WaterSplash" { wgpu::BlendFactor::OneMinusSrcAlpha } else { one };
        let c = wgpu::BlendComponent { src_factor: one, dst_factor: dst, operation: wgpu::BlendOperation::Add };
        let attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x2];
        let constants = [("LINEAR", f64::from(linear))];
        let options = || wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
        let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fs),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &g.module,
                entry_point: Some(vs),
                compilation_options: options(),
                buffers: &[Some(wgpu::VertexBufferLayout { array_stride: 24, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &g.module,
                entry_point: Some(fs),
                compilation_options: options(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState { color: c, alpha: c }), write_mask: wgpu::ColorWrites::COLOR })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        self.pipes.insert((vs, fs, format), p.clone());
        p
    }

    /// pipeline.cpp:2947-3170 onto `out` (the finished image, display values; `format` its view's).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &mut self,
        g: &mut Gpu,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        s: &TmvsValues,
        inp: &FrameIn,
        dt: f32,
        splashes: bool,
        i: &Inputs,
        out: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        let tv = super::regs::tmvs_view(&inp.view, &inp.proj);
        let cam = inp.cam;
        // No camera-cut detection: every frame continues the last (m_stepContinued).
        let velocity = match self.rain_camera {
            Some(prev) if dt > 1e-4 => (cam - prev) / dt,
            _ => Vec3::ZERO,
        };
        self.camera_velocity += (velocity - self.camera_velocity) * 0.3;
        self.rain_camera = Some(cam);
        let cv = self.camera_velocity;
        // The spray's car: its own velocity from its position on the same clock; above 150 m/s a respawn or a cut
        // (pipeline.cpp:2965-2980).
        let moved = match (inp.car, self.car_prev) {
            (Some(c), Some(prev)) if dt > 1e-4 => Some((c.position - prev) / dt).filter(|v| v.length_squared() < 150.0 * 150.0),
            _ => None,
        };
        match moved {
            Some(v) => self.car_velocity += (v - self.car_velocity) * 0.5,
            None if inp.car.is_none() || self.car_prev.is_some() => self.car_velocity = Vec3::ZERO,
            None => {}
        }
        self.car_prev = inp.car.map(|c| c.position);
        self.water.update(inp, s.get("WaterSplash"), i.probe, dt);

        let wind = [2.5 + s.get("Wind") * 5.0, 1.0 + s.get("Wind") * 2.0];
        let fall = 9.0;
        let exposure = 0.03;
        let mut streak = Vec3::new(-(wind[0] - cv.x) * exposure, fall * exposure + cv.y * exposure, -(wind[1] - cv.z) * exposure);
        if streak.length() > 1.2 {
            streak *= 1.2 / streak.length();
        }
        let mut vc = [[0.0f32; 4]; VC];
        for (j, a) in [tv.right, tv.up, tv.fwd].into_iter().enumerate() {
            vc[j] = [a.x, a.y, a.z, -a.dot(cam)];
        }
        let (w, h) = (inp.size.0.max(1) as f32, inp.size.1.max(1) as f32);
        // The drops go onto the image after TAA, which took the jitter out (pipeline.cpp:2998-3003).
        vc[3] = [tv.proj[0], tv.proj[1], tv.proj[2] - 2.0 * inp.jitter[0], tv.proj[3] + 2.0 * inp.jitter[1]];
        // P22, P32 for the view distance (toClip): our reversed-depth projection's NDC z, as the main pass has it.
        vc[4] = [-inp.proj.z_axis.z, inp.proj.w_axis.z, 2.0 / w, 2.0 / h];
        vc[5] = [cam.x, cam.y, cam.z, inp.time % 1000.0];
        vc[6] = [streak.x, streak.y, streak.z, 0.0];
        vc[7] = [30.0, 20.0, fall, 1.0];
        vc[8] = [wind[0], wind[1], 2.5, 30.0];
        vc[9] = [i.map[0], i.map[1], 1.0 / i.map[2], if splashes && s.get("WeatherShelter") > 0.5 { 1.0 } else { 0.0 }];
        if let Some(p) = self.previous {
            vc[10..14].copy_from_slice(&p);
        }
        let previous = self.previous.is_some() && dt > 1e-4;
        vc[14] = [if previous { (exposure / dt).clamp(0.6, 4.0) } else { 0.0 }, if previous { 1.0 } else { 0.0 }, dt, 0.25];
        self.previous = Some([vc[0], vc[1], vc[2], vc[3]]);
        // The spray: from the car's pose when known (its speed along the road), else the camera's speed and the car
        // found in the depth buffer (pipeline.cpp:3048-3078).
        let speed = match inp.car {
            Some(c) => {
                let v = self.car_velocity;
                (v - c.up * v.dot(c.up)).length()
            }
            None => (cv.x * cv.x + cv.z * cv.z).sqrt(),
        };
        let thrown = s.get("Spray") * f32::max(s.get("Wetness"), s.get("SnowCover") * 2.0);
        let spray = [speed, thrown * ((speed - 4.0) / 25.0).clamp(0.0, 1.0)];
        vc[15] = [spray[0], spray[1], 0.0, 0.0];
        let pose = inp.car.unwrap_or(super::CarPose { position: Vec3::ZERO, forward: Vec3::Z, right: Vec3::X, up: Vec3::Y, wheels: [1.7, -1.2, 0.86, -0.35] });
        let (p, w, v) = (pose.position, pose.wheels, self.car_velocity);
        vc[22] = [p.x, p.y, p.z, if inp.car.is_some() { 1.0 } else { 0.0 }];
        vc[23] = [pose.forward.x, pose.forward.y, pose.forward.z, w[0]];
        vc[24] = [pose.right.x, pose.right.y, pose.right.z, w[1]];
        vc[25] = [pose.up.x, pose.up.y, pose.up.z, w[2]];
        vc[26] = [v.x, v.y, v.z, w[3]];
        let snow = s.get("Snow");
        let water = if s.get("WaterSplash") > 0.0 { self.water.draws(inp, s.get("WaterSplash")) } else { None };
        let used = 4 + water.as_ref().map_or(0, |w| w.draws.len());
        let mut slots = vec![vc; used];
        slots[1][19] = [30.0, 0.0, 1.0, 0.4];
        slots[2][19] = [120.0, 30.0, 2.5, 0.45];
        slots[3][18] = [(1.0 + s.get("Wind") * 7.0) * snow.min(1.5), (0.5 + s.get("Wind") * 3.0) * snow.min(1.5), 1.1, 0.0];
        if let Some(w) = &water {
            for (k, (kind, _)) in w.draws.iter().enumerate() {
                slots[4 + k][27..36].copy_from_slice(&w.regs);
                slots[4 + k][36] = *kind;
                if let Some(p) = &w.pose {
                    slots[4 + k][22..27].copy_from_slice(p);
                }
            }
        }
        for (k, regs) in slots.iter().enumerate() {
            queue.write_buffer(&self.ubuf, k as u64 * VC_STRIDE, bytemuck::cast_slice(regs));
        }

        let views = [i.height.unwrap_or(&g.black_r32).clone(), i.lin_z.clone(), i.ceiling.unwrap_or(&g.black_r32).clone()];
        if !self.groups.contains_key(&views) {
            if self.groups.len() >= 16 {
                self.groups.clear();
            }
            let groups = std::array::from_fn(|k| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("tmf-render-tmvs-rain"),
                    layout: &self.bgl2,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &self.ubuf,
                                offset: k as u64 * VC_STRIDE,
                                size: wgpu::BufferSize::new((VC * 16) as u64),
                            }),
                        },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[0]) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[1]) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&views[2]) },
                    ],
                })
            });
            self.groups.insert(views.clone(), groups);
        }
        let b2 = self.groups[&views].clone();

        let black = g.black.clone();
        let adapted = self.adapted.clone();
        let spill = i.spill.unwrap_or(&black);
        let amount = s.get("Rain").min(2.0) * 0.5;
        let drops = (RAIN_DROPS as f32 * amount) as u32;
        let splash_count = (RAIN_SPLASHES as f32 * amount) as u32;
        let flakes = (SNOW_FLAKES as f32 * snow.min(2.0) * 0.5) as u32;
        // (vertex shader, pixel shader, pass constant, register slot, first quad, quads)
        let mut draws: Vec<(&'static str, &'static str, f32, usize, u32, u32)> = Vec::new();
        if spray[1] > 0.0 {
            draws.push(("sprayVS", "PS_Spray", spray[1], 0, 0, SPRAY_PARTICLES));
        }
        if drops > 0 {
            draws.push(("dropVS", "PS_RainDrop", 1.3, 0, 0, drops));
        }
        if splashes && splash_count > 0 {
            draws.push(("splashVS", "PS_RainSplash", 0.8, 1, RAIN_DROPS, splash_count));
            draws.push(("splashVS", "PS_RainSplash", 0.8, 2, RAIN_DROPS, splash_count));
        }
        if flakes > 0 {
            draws.push(("snowVS", "PS_SnowFlake", 1.0, 3, 0, flakes));
        }
        if let Some(w) = &water {
            for (k, (_, quads)) in w.draws.iter().enumerate() {
                draws.push(("waterVS", "PS_WaterSplash", 0.4 + 0.6 * s.get("WaterSplash"), 4 + k, 0, *quads));
            }
        }
        for (vs, fs, p0, slot, base, quads) in draws {
            let pass = Pass::new(fs, out, format).s(0, i.nd).l(1, i.game).s(2, i.sky_avg).l(3, spill).s(4, &adapted).p0([p0, 0.0, 0.0, 0.0]);
            // s5 wraps in TMVS; the shader takes fract() of every coordinate it reads it with.
            let pass = if fs == "PS_WaterSplash" { pass.l(5, i.atlas) } else { pass };
            let pipe = self.pipe(device, g, vs, fs, format, pass.linear);
            let (b0, b1) = g.bind_groups(device, queue, &pass);
            let writes = g.prof.as_mut().and_then(|t| t.pass(fs));
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(fs),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: writes,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(&pipe);
            rp.set_bind_group(0, &b0, &[]);
            rp.set_bind_group(1, &b1, &[]);
            rp.set_bind_group(2, &b2[slot], &[]);
            rp.set_vertex_buffer(0, self.vb.slice(..));
            rp.set_index_buffer(self.ib.slice(..), wgpu::IndexFormat::Uint16);
            // 16-bit indices: chunks, each with its own base vertex (pipeline.cpp:3129-3133).
            let mut first = 0;
            while first < quads {
                let n = (quads - first).min(RAIN_CHUNK);
                rp.draw_indexed(0..n * 6, ((base + first) * 4) as i32, 0..1);
                first += n;
            }
        }
    }
}
