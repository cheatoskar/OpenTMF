//! Visibility for the baker on the GPU: shadow maps instead of rays.
//!
//! This is how TM computes its own lightmaps (`LightMap\Media\Text\PHLSL\AccumLightDir PC3`,
//! `AccumIsLighted`, `AccumNorm`, pack `CHmsPackLightMap`): the lightmap UV layout is rasterised to
//! world position and normal per texel, then for every light a shadow map is rendered and
//! `lit = DoLightDir(N) * IsLighted(shadowMap, pos)` is accumulated per texel; the ambient term is
//! the same with many directions (`PointsInSphere`), weighted by `N.L`. Here: sun = a few directions
//! in a small cone (soft edge), sky = directions on a sphere, orthographic maps fitted to the scene.
//!
//! Output is the same per-texel `[sun visibility, N.L, sky visibility]` the CPU path produces, so
//! smoothing and encoding stay shared.

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::bvh::{Tri, add, cross, dot, normalize, scale};

type V3 = [f32; 3];

/// What to render. Directions point from the surface towards the light.
#[derive(Clone, Debug)]
pub struct GpuRequest {
    pub sun_dirs: Vec<V3>,
    pub sky_dirs: Vec<V3>,
    /// Shadow map edge in pixels.
    pub sun_res: u32,
    pub sky_res: u32,
    /// Direction used for the stored `N.L` term.
    pub light_dir: V3,
    /// Depth bias and receiver offset along the normal, in shadow map texels.
    pub bias_depth: f32,
    pub bias_normal: f32,
    /// Sky occlusion only counts within this distance (metres, like the CPU rays' `t_max`); 0 = unlimited.
    /// Each sky direction is then rendered as depth slabs of `sky_range + sky_slab` with clipped
    /// geometry, and a receiver is evaluated in the slab it belongs to.
    pub sky_range: f32,
    pub sky_slab: f32,
    /// Sky occluders cast only with their back faces towards the sky direction (like the sun maps).
    pub sky_cull: bool,
    /// Sun directions below a receiver's horizon are still tested (see `BakeParams::sun_backfacing`).
    pub sun_backfacing: bool,
    /// Sun term = mean of visibility·max(N·L, 0) over the directions (see `BakeParams::sun_cosine`).
    pub sun_cosine: bool,
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct DirUniform {
    pub(crate) r: [f32; 4],
    pub(crate) u: [f32; 4],
    pub(crate) d: [f32; 4],
    /// min r, min u, max d, kind (0 sun, 1 sky)
    pub(crate) lo: [f32; 4],
    /// 1/(extent r), 1/(extent u), 1/(extent d), world size of a shadow map texel
    pub(crate) inv: [f32; 4],
    /// resolution, point count, threads per row, 0
    pub(crate) misc: [u32; 4],
    /// depth bias and normal offset (shadow map texels), far threshold in map depth units
    pub(crate) bias: [f32; 4],
    /// slab mode: distance from the first slab's start to the light plane origin, slab width,
    /// index, enabled (1/0)
    pub(crate) slab: [f32; 4],
}

pub(crate) const STRIDE: u64 = 256;
const WORKGROUP: u32 = 64;

/// Shadow map projection, the depth-only vertex stage and the shadow lookup, shared by the point-list
/// accumulation below and the atlas path in `gpu_atlas`.
pub(crate) const COMMON: &str = r#"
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
@group(0) @binding(0) var<uniform> dir: Dir;
@group(0) @binding(1) var<storage, read> tris: array<f32>;

fn project_with(d: Dir, p: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        (dot(p, d.r.xyz) - d.lo.x) * d.inv.x,
        (dot(p, d.u.xyz) - d.lo.y) * d.inv.y,
        (d.lo.z - dot(p, d.d.xyz)) * d.inv.z);
}

fn project(p: vec3<f32>) -> vec3<f32> {
    return project_with(dir, p);
}

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let o = (vi / 3u) * 9u + (vi % 3u) * 3u;
    let q = project(vec3<f32>(tris[o], tris[o + 1u], tris[o + 2u]));
    return vec4<f32>(q.x * 2.0 - 1.0, q.y * 2.0 - 1.0, q.z, 1.0);
}
"#;

const POINTS_TAIL: &str = r#"
@group(1) @binding(2) var depth: texture_depth_2d;

fn lit_at(p: vec3<f32>) -> f32 {
    let q = project(p);
    let res = f32(dir.misc.x);
    if (q.x < 0.0 || q.y < 0.0 || q.x >= 1.0 || q.y >= 1.0) {
        return 1.0;
    }
    let fx = q.x * res - 0.5;
    let fy = (1.0 - q.y) * res - 0.5;
    let x0 = floor(fx);
    let y0 = floor(fy);
    let tx = fx - x0;
    let ty = fy - y0;
    let lim = i32(dir.misc.x) - 1;
    let bias = dir.inv.w * dir.bias.x * dir.inv.z + 0.00002;
    var sum = 0.0;
    for (var j = 0; j < 2; j++) {
        for (var i = 0; i < 2; i++) {
            let c = vec2<i32>(clamp(i32(x0) + i, 0, lim), clamp(i32(y0) + j, 0, lim));
            let z = textureLoad(depth, c, 0);
            let w = select(1.0 - tx, tx, i == 1) * select(1.0 - ty, ty, j == 1);
            sum += w * select(0.0, 1.0, q.z <= z + bias || q.z - z > dir.bias.z);
        }
    }
    return sum;
}

@group(1) @binding(0) var<storage, read> pts: array<f32>;
@group(1) @binding(1) var<storage, read_write> acc: array<vec4<f32>>;

@compute @workgroup_size(64)
fn cs(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.y * dir.misc.z + gid.x;
    if (i >= dir.misc.y) {
        return;
    }
    let pos = vec3<f32>(pts[i * 6u], pts[i * 6u + 1u], pts[i * 6u + 2u]);
    let n = vec3<f32>(pts[i * 6u + 3u], pts[i * 6u + 4u], pts[i * 6u + 5u]);
    let ndl = dot(n, dir.d.xyz);
    let sky = dir.lo.w > 0.5;
    // Surfaces facing away from the light get nothing; the bias would otherwise let their own
    // shadow-map layer leak (the game multiplies by N.L as well).
    let w = select(1.0, max(ndl, 0.0), sky);
    if (ndl <= 0.0 && (sky || dir.slab.z < 0.5)) {
        return;
    }
    if (dir.slab.w > 0.5) {
        // The slab a receiver belongs to follows from its distance along the light direction.
        let s = dir.slab.x - dot(pos, dir.d.xyz);
        let k = clamp(floor(s / dir.slab.y), 0.0, f32(dir.misc.w));
        if (k != dir.slab.z) {
            return;
        }
    }
    let lit = lit_at(pos + n * (dir.inv.w * dir.bias.y));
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

/// Creates the device and compiles every pipeline now (about a quarter of a second), so the first
/// bake of a session does not pay for it. Safe to call from any thread, any number of times.
pub fn warm_up() {
    if let Some(g) = GpuBaker::shared() {
        let _ = g.atlas.get_or_init(|| crate::gpu_atlas::AtlasPipes::new(g));
    }
}

/// Creating a Vulkan instance or device takes the loader's lock and then that of every layer; an overlay layer (RivaTuner)
/// takes them the other way round when the window's swapchain is created. Both at once stood still for good, so the
/// client holds this lock around its swapchain calls and the baker around its set-up.
static DRIVER: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn driver_lock() -> std::sync::MutexGuard<'static, ()> {
    DRIVER.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct GpuBaker {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub adapter_name: String,
    pub(crate) bgl0: wgpu::BindGroupLayout,
    bgl1: wgpu::BindGroupLayout,
    pub(crate) shadow_cull_front: wgpu::RenderPipeline,
    pub(crate) shadow_cull_none: wgpu::RenderPipeline,
    compute: wgpu::ComputePipeline,
    pub(crate) max_storage: u64,
    pub(crate) atlas: std::sync::OnceLock<Result<crate::gpu_atlas::AtlasPipes, String>>,
    alone: std::sync::Mutex<()>,
}

impl GpuBaker {
    /// One device per process; `None` when no adapter is available.
    pub fn shared() -> Option<&'static GpuBaker> {
        static CELL: std::sync::OnceLock<Option<GpuBaker>> = std::sync::OnceLock::new();
        CELL.get_or_init(|| match GpuBaker::new() {
            Ok(g) => Some(g),
            Err(e) => {
                eprintln!("Lightmap bake: no GPU ({e}), rays on the CPU");
                None
            }
        })
        .as_ref()
    }

    /// Held for a whole bake. Two at once on this device crashed in two of four test runs (Intel Arc 140V, 0xc0000005).
    pub(crate) fn alone(&self) -> std::sync::MutexGuard<'_, ()> {
        self.alone.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn new() -> Result<Self, String> {
        let driver = driver_lock();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("Adapter: {e}"))?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("lightmap-bake"),
            // GPU time of each job of the block light pass (`gpu_atlas`), where the adapter has it
            required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| format!("device: {e}"))?;
        drop(driver);
        let max_storage = device.limits().max_storage_buffer_binding_size;
        let both = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::COMPUTE;
        let storage = |binding, visibility, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lm-g0"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: both,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(size_of::<DirUniform>() as u64),
                    },
                    count: None,
                },
                storage(1, wgpu::ShaderStages::VERTEX, true),
            ],
        });
        let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lm-g1"),
            entries: &[
                storage(0, wgpu::ShaderStages::COMPUTE, true),
                storage(1, wgpu::ShaderStages::COMPUTE, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lm-shader"),
            source: wgpu::ShaderSource::Wgsl(format!("{COMMON}{POINTS_TAIL}").into()),
        });
        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lm-shadow-layout"),
            bind_group_layouts: &[Some(&bgl0)],
            immediate_size: 0,
        });
        let full_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lm-compute-layout"),
            bind_group_layouts: &[Some(&bgl0), Some(&bgl1)],
            immediate_size: 0,
        });
        let shadow = |cull| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("lm-shadow"),
                layout: Some(&shadow_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: None,
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let shadow_cull_front = shadow(Some(wgpu::Face::Front));
        let shadow_cull_none = shadow(None);
        let compute = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("lm-compute"),
            layout: Some(&full_layout),
            module: &module,
            entry_point: Some("cs"),
            compilation_options: Default::default(),
            cache: None,
        });
        Ok(GpuBaker {
            device,
            queue,
            adapter_name: format!("{} ({:?})", info.name, info.backend),
            bgl0,
            bgl1,
            shadow_cull_front,
            shadow_cull_none,
            compute,
            max_storage,
            atlas: std::sync::OnceLock::new(),
            alone: std::sync::Mutex::new(()),
        })
    }

    /// `[sun visibility, N.L, sky visibility]` per point, like the CPU rays.
    pub fn visibility(&self, tris: &[Tri], points: &[(V3, V3)], req: &GpuRequest) -> Result<Vec<[f32; 3]>, String> {
        if tris.is_empty() || points.is_empty() {
            return Ok(vec![[1.0, 0.0, 1.0]; points.len()]);
        }
        let dev = &self.device;
        let mut tri_data: Vec<f32> = Vec::with_capacity(tris.len() * 9);
        let (mut occ_lo, mut occ_hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for t in tris {
            for v in [t.v0, add(t.v0, t.e1), add(t.v0, t.e2)] {
                tri_data.extend_from_slice(&v);
                for k in 0..3 {
                    occ_lo[k] = occ_lo[k].min(v[k]);
                    occ_hi[k] = occ_hi[k].max(v[k]);
                }
            }
        }
        let (mut rec_lo, mut rec_hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for (p, _) in points {
            for k in 0..3 {
                rec_lo[k] = rec_lo[k].min(p[k]);
                rec_hi[k] = rec_hi[k].max(p[k]);
            }
        }
        if tri_data.len() as u64 * 4 > self.max_storage {
            return Err(format!("{} triangles do not fit in a storage buffer", tris.len()));
        }
        let tri_buf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("lm-tris"),
            contents: bytemuck::cast_slice(&tri_data),
            usage: wgpu::BufferUsages::STORAGE,
        });
        drop(tri_data);

        let mut passes: Vec<(DirUniform, bool)> = Vec::new();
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
                if kind > 0.5 && req.sky_range > 0.0 {
                    passes.extend(slab_passes(&u, req.sky_range, req.sky_slab.max(1.0), rec_lo, rec_hi).into_iter().map(|u| (u, true)));
                } else {
                    passes.push((u, kind > 0.5));
                }
            }
        }
        let ubuf = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lm-dirs"),
            size: passes.len() as u64 * STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let depth_tex = |res: u32| {
            dev.create_texture(&wgpu::TextureDescriptor {
                label: Some("lm-depth"),
                size: wgpu::Extent3d { width: res, height: res, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let (sun_tex, sky_tex) = (depth_tex(req.sun_res), depth_tex(req.sky_res));
        let (sun_view, sky_view) = (sun_tex.create_view(&Default::default()), sky_tex.create_view(&Default::default()));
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

        let chunk_max = ((self.max_storage / 24).min(1 << 23)) as usize;
        let mut out = vec![[0.0f32; 3]; points.len()];
        let n_sun = req.sun_dirs.len().max(1) as f32;
        let draw_count = tris.len() as u32 * 3;
        for (ci, chunk) in points.chunks(chunk_max).enumerate() {
            // Uniform per pass: the point count of this chunk goes in, then all passes are queued.
            let mut bytes = vec![0u8; passes.len() * STRIDE as usize];
            let per_row = 65535 * WORKGROUP;
            for (k, (u, _)) in passes.iter().enumerate() {
                let mut u = *u;
                u.misc[1] = chunk.len() as u32;
                u.misc[2] = per_row.min(chunk.len().next_multiple_of(WORKGROUP as usize) as u32);
                bytes[k * STRIDE as usize..k * STRIDE as usize + size_of::<DirUniform>()]
                    .copy_from_slice(bytemuck::bytes_of(&u));
            }
            self.queue.write_buffer(&ubuf, 0, &bytes);
            let flat: Vec<f32> = chunk.iter().flat_map(|(p, n)| [p[0], p[1], p[2], n[0], n[1], n[2]]).collect();
            let pts = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lm-points"),
                contents: bytemuck::cast_slice(&flat),
                usage: wgpu::BufferUsages::STORAGE,
            });
            drop(flat);
            let acc_size = chunk.len() as u64 * 16;
            let acc = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lm-acc"),
                size: acc_size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let bg1 = |view: &wgpu::TextureView| {
                dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lm-bg1"),
                    layout: &self.bgl1,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: pts.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: acc.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(view) },
                    ],
                })
            };
            let (bg_sun, bg_sky) = (bg1(&sun_view), bg1(&sky_view));
            let groups = (chunk.len() as u32).div_ceil(WORKGROUP);
            let (gx, gy) = (groups.min(65535), groups.div_ceil(65535));
            let mut enc = dev.create_command_encoder(&Default::default());
            for (k, (_, sky)) in passes.iter().enumerate() {
                let (view, bg, pipe) = if *sky {
                    (&sky_view, &bg_sky, if req.sky_cull { &self.shadow_cull_front } else { &self.shadow_cull_none })
                } else {
                    (&sun_view, &bg_sun, &self.shadow_cull_front)
                };
                let off = k as u32 * STRIDE as u32;
                {
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("lm-shadow"),
                        color_attachments: &[],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(1.0),
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    pass.set_pipeline(pipe);
                    pass.set_bind_group(0, &bg0, &[off]);
                    pass.draw(0..draw_count, 0..1);
                }
                {
                    let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("lm-accum"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(&self.compute);
                    pass.set_bind_group(0, &bg0, &[off]);
                    pass.set_bind_group(1, bg, &[]);
                    pass.dispatch_workgroups(gx, gy, 1);
                }
                if (k + 1) % 6 == 0 {
                    // Short submissions keep each one well below the driver's watchdog.
                    self.queue.submit(Some(enc.finish()));
                    let _ = dev.poll(wgpu::PollType::Poll);
                    enc = dev.create_command_encoder(&Default::default());
                }
            }
            let staging = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lm-readback"),
                size: acc_size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            enc.copy_buffer_to_buffer(&acc, 0, &staging, 0, acc_size);
            self.queue.submit(Some(enc.finish()));
            let (tx, rx) = std::sync::mpsc::channel();
            staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            dev.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("GPU: {e}"))?;
            rx.recv().map_err(|e| e.to_string())?.map_err(|e| format!("Readback: {e}"))?;
            {
                let data = staging.slice(..).get_mapped_range().map_err(|e| format!("Readback: {e}"))?;
                let a: &[[f32; 4]] = bytemuck::cast_slice(&data);
                let base = ci * chunk_max;
                for (k, v) in a.iter().enumerate() {
                    let n = points[base + k].1;
                    out[base + k] = [v[0] / n_sun, if req.sun_cosine { 1.0 } else { dot(n, req.light_dir) }, if v[2] > 0.0 { v[1] / v[2] } else { 1.0 }];
                }
            }
            staging.unmap();
        }
        Ok(out)
    }
}

/// Splits a sky direction into depth slabs. Slab `k` owns the receivers whose distance along the
/// light direction lies in `[k*slab, (k+1)*slab)` (from the nearest receiver); its map holds only
/// geometry from `range` before that interval to its end, so the nearest occluder in it is within
/// `range + slab` of every owned receiver.
pub(crate) fn slab_passes(base: &DirUniform, range: f32, slab: f32, rec_lo: V3, rec_hi: V3) -> Vec<DirUniform> {
    let d = [base.d[0], base.d[1], base.d[2]];
    let top = base.lo[2];
    let (d0r, d1r) = box_range(rec_lo, rec_hi, d);
    let (t_min, t_max) = (top - d1r, top - d0r);
    let n = (((t_max - t_min) / slab).ceil() as u32).clamp(1, 256);
    let len = range + slab;
    (0..n)
        .map(|k| {
            let t0 = t_min + k as f32 * slab - range;
            let mut u = *base;
            u.lo[2] = top - t0;
            u.inv[2] = 1.0 / len;
            u.bias[2] = range / len;
            u.slab = [top - t_min, slab, k as f32, 1.0];
            u.misc[3] = n - 1;
            u
        })
        .collect()
}

pub(crate) fn box_range(lo: V3, hi: V3, axis: V3) -> (f32, f32) {
    let (mut a, mut b) = (f32::MAX, f32::MIN);
    for c in 0..8 {
        let p = [
            if c & 1 == 0 { lo[0] } else { hi[0] },
            if c & 2 == 0 { lo[1] } else { hi[1] },
            if c & 4 == 0 { lo[2] } else { hi[2] },
        ];
        let v = dot(p, axis);
        a = a.min(v);
        b = b.max(v);
    }
    (a, b)
}

/// Orthographic map along `d` (towards the light): lateral extent from the receivers, depth range
/// from everything that can cast a shadow.
pub(crate) fn dir_uniform(d: V3, kind: f32, res: u32, rec_lo: V3, rec_hi: V3, occ_lo: V3, occ_hi: V3) -> DirUniform {
    let d = normalize(d);
    let helper = if d[1].abs() > 0.95 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let r = normalize(cross(helper, d));
    let u = cross(d, r);
    let range = box_range;
    let (r0, r1) = range(rec_lo, rec_hi, r);
    let (u0, u1) = range(rec_lo, rec_hi, u);
    let (d0, d1) = range(occ_lo, occ_hi, d);
    let (d0r, d1r) = range(rec_lo, rec_hi, d);
    let (d0, d1) = (d0.min(d0r), d1.max(d1r));
    let pad = 0.5;
    let (r0, r1, u0, u1) = (r0 - pad, r1 + pad, u0 - pad, u1 + pad);
    let (er, eu) = ((r1 - r0).max(1.0), (u1 - u0).max(1.0));
    let ed = ((d1 - d0) * 1.002 + 1.0).max(1.0);
    let tw = (er / res as f32).max(eu / res as f32);
    DirUniform {
        r: [r[0], r[1], r[2], 0.0],
        u: [u[0], u[1], u[2], 0.0],
        d: [d[0], d[1], d[2], 0.0],
        lo: [r0, u0, d1 + 0.5, kind],
        inv: [1.0 / er, 1.0 / eu, 1.0 / ed, tw],
        misc: [res, 0, 0, 0],
        bias: [0.0; 4],
        slab: [0.0; 4],
    }
}

/// `n` directions in a cone of half angle `cone_deg` around `l` (golden-angle disc).
pub fn cone_dirs(l: V3, cone_deg: f32, n: u32) -> Vec<V3> {
    let l = normalize(l);
    let helper = if l[1].abs() > 0.95 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let t = normalize(cross(helper, l));
    let b = cross(l, t);
    // Evenly over the spherical cap, like the exe's subset of `PointsInSphere` inside the cone.
    let h = 1.0 - cone_deg.to_radians().cos();
    (0..n)
        .map(|k| {
            let z = 1.0 - h * (k as f32 + 0.5) / n as f32;
            let r = (1.0 - z * z).max(0.0).sqrt();
            let a = k as f32 * 2.399_963_2;
            normalize(add(scale(l, z), add(scale(t, r * a.cos()), scale(b, r * a.sin()))))
        })
        .collect()
}

/// `n` directions spread evenly over the sphere (Fibonacci lattice).
pub fn sphere_dirs(n: u32) -> Vec<V3> {
    (0..n)
        .map(|k| {
            let z = 1.0 - 2.0 * (k as f32 + 0.5) / n as f32;
            let rho = (1.0 - z * z).max(0.0).sqrt();
            let phi = k as f32 * 2.399_963_2;
            [rho * phi.cos(), z, rho * phi.sin()]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roof() -> Vec<Tri> {
        let (a, b, c, d) = ([-5.0, 10.0, -5.0], [5.0, 10.0, -5.0], [5.0, 10.0, 5.0], [-5.0, 10.0, 5.0]);
        vec![Tri::new(a, b, c), Tri::new(a, c, d), Tri::new(a, c, b), Tri::new(a, d, c)]
    }

    fn request(sky_range: f32) -> GpuRequest {
        GpuRequest {
            sun_dirs: cone_dirs([0.0, 1.0, 0.0], 0.5, 4),
            sky_dirs: sphere_dirs(48),
            sun_res: 1024,
            sky_res: 1024,
            light_dir: [0.0, 1.0, 0.0],
            bias_depth: 1.2,
            bias_normal: 0.75,
            sky_range,
            sky_slab: sky_range * 0.5,
            sky_cull: false,
            sun_backfacing: false,
            sun_cosine: false,
        }
    }

    #[test]
    fn roof_shadows_the_ground_below() {
        let Ok(g) = GpuBaker::new() else { return };
        let pts = [([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]), ([30.0, 0.0, 0.0], [0.0, 1.0, 0.0])];
        for range in [0.0, 100.0] {
            let v = g.visibility(&roof(), &pts, &request(range)).unwrap();
            assert!(v[0][0] < 0.05, "sun under the roof: {:?}", v[0]);
            assert!(v[1][0] > 0.95, "sun in the open: {:?}", v[1]);
            assert!(v[0][2] < v[1][2] - 0.3, "sky under {:?} vs open {:?}", v[0], v[1]);
            assert!(v[1][2] > 0.95);
        }
    }

    #[test]
    fn sky_range_ignores_distant_occluders() {
        let Ok(g) = GpuBaker::new() else { return };
        let pts = [([0.0, 0.0, 0.0], [0.0, 1.0, 0.0])];
        let unlimited = g.visibility(&roof(), &pts, &request(0.0)).unwrap()[0][2];
        let near = g.visibility(&roof(), &pts, &request(5.0)).unwrap()[0][2];
        assert!(near > unlimited + 0.2, "range 5 m: {near} vs unlimited {unlimited}");
    }

    #[test]
    fn directions_are_unit_and_spread() {
        let s = sphere_dirs(64);
        assert!(s.iter().all(|d| (dot(*d, *d) - 1.0).abs() < 1e-4));
        assert!(s.iter().map(|d| d[1]).sum::<f32>().abs() < 1.0);
        let c = cone_dirs([0.0, 1.0, 0.0], 5.0, 8);
        assert!(c.iter().all(|d| d[1] > 0.99));
    }
}
