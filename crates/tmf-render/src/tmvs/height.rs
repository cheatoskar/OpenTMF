//! Height map, light grid and shadow heights for the long shadows and the volumetric light (pipeline.cpp:950-1195,
//! 3359-3520, 3596-3605; MIT). Built on the first frame that wants them, kept until the chain goes.

use super::regs::Regs;
use super::{Gpu, Pass, R32};
use glam::Vec3;
use tmf_shaderpack::TmvsValues;

/// pipeline.cpp:3362-3363: 1024 texels over 640 m around the camera, 960 m in photo mode.
const SIZE: u32 = 1024;
const WORLD: f32 = 640.0;
const WORLD_PHOTO: f32 = 960.0;
const RG32: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;

/// Caster maps (casters.h `MapInfo`): R32F depth along the light (0..1), world -> u, v, depth rows, texel, bias.
#[derive(Clone)]
pub(crate) struct CasterMap {
    pub view: wgpu::TextureView,
    pub rows: [[f32; 4]; 3],
    pub texel: f32,
    pub bias: f32,
}

#[derive(Clone, Default)]
pub(crate) struct CasterMaps {
    /// Around the camera, fine (c47-c50, s3).
    pub near: Option<CasterMap>,
    /// The whole track, coarse (c54-c57, s4).
    pub far: Option<CasterMap>,
}

/// What the frame runs, decided before the registers go up.
#[derive(Clone, Copy, Default)]
pub(super) struct Plan {
    /// Long shadows (s2 = grid or height map in PS_OcclusionShadow).
    pub long: bool,
    pub grid: bool,
    pub volume: bool,
    pub casters: bool,
    /// The height map is there and valid this frame (rain splashes, shelter: `heightMap && m_heightValid`).
    pub height: bool,
    /// Roofs and bridges for the rain and snow (the ceiling map, pipeline.cpp:3487).
    ceilings: bool,
    update: Option<([f32; 2], bool)>,
    grid_redo: bool,
    shadow_redo: bool,
}

struct Maps {
    frame: wgpu::TextureView,
    depth: wgpu::TextureView,
    maps: [wgpu::TextureView; 2],
    /// Undersides of roofs and bridges (m_ceilingMap), kept, ping-pong with `maps`.
    ceil: [wgpu::TextureView; 2],
    shadow: wgpu::TextureView,
    grid: [wgpu::TextureView; 2],
    /// Splat points (one per 5 x 5 pixels of the depth) and the depth size they were made for.
    points: Option<(wgpu::Buffer, u32, (u32, u32))>,
    /// The splat's registers, one buffer per pass (top surfaces, ceilings).
    splat_buf: [wgpu::Buffer; 2],
    splat_bgl: wgpu::BindGroupLayout,
    splat_pipe: wgpu::RenderPipeline,
}

#[derive(Default)]
pub(super) struct Height {
    maps: Option<Maps>,
    index: usize,
    valid: bool,
    ceiling_valid: bool,
    origin: [f32; 2],
    grid_index: usize,
    grid_consts: [[f32; 4]; 2],
    grid_stale: bool,
    shadow_stale: bool,
    shadow_sun: [f32; 3],
    photo: bool,
}

fn depth_view(device: &crate::dev::Dev) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("tmvs-height-depth"),
            size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

impl Height {
    pub(super) fn forget(&mut self) {
        self.valid = false;
        self.ceiling_valid = false;
    }

    /// Photo mode's larger map (pipeline.cpp:3363-3370); a change starts the maps again.
    pub(super) fn set_photo(&mut self, on: bool) {
        if on != self.photo {
            self.photo = on;
            self.valid = false;
            self.ceiling_valid = false;
        }
    }

    fn world(&self) -> f32 {
        if self.photo { WORLD_PHOTO } else { WORLD }
    }

    /// The height map's world placement (c35 xyz).
    pub(super) fn placement(&self) -> [f32; 3] {
        [self.origin[0], self.origin[1], self.world()]
    }

    /// pipeline.cpp:3473-3520 and 3596-3605: which parts run, the map's re-centring, c34.w, c35, c37.x, c47-c57.
    pub(super) fn plan(&mut self, s: &TmvsValues, c: &mut Regs, cam: Vec3, frame: u32, supported: bool, casters: Option<&CasterMaps>) -> Plan {
        let mut plan = Plan::default();
        let sun_known = c[6][3] > 0.5;
        let sun = [c[7][0], c[7][1], c[7][2]];
        let want_long = s.get("LongShadows") > 0.0 && s.get("ShadowStrength") > 0.0 && sun_known;
        let want_volume = s.get("VolumetricLight") > 0.0 && sun_known;
        // No respawn hold and no camera-cut detection: every frame splats (pipeline.cpp:3480-3484).
        let weather = s.get("Rain") > 0.0 || s.get("Snow") > 0.0 || s.get("SnowCover") > 0.0;
        let height_map = (want_long || want_volume || weather) && supported;
        let ceilings = s.get("WeatherShelter") > 0.5 && (s.get("Rain") > 0.0 || s.get("Snow") > 0.0);
        if height_map && (!self.valid || frame & 1 == 1) {
            let texel = self.world() / SIZE as f32;
            let snap = texel * 16.0;
            let (cx, cz) = (self.origin[0] + self.world() * 0.5, self.origin[1] + self.world() * 0.5);
            let mut shift = [0.0, 0.0];
            if !self.valid || (cam.x - cx).abs() > 40.0 || (cam.z - cz).abs() > 40.0 {
                let ox = ((cam.x - self.world() * 0.5) / snap).floor() * snap;
                let oz = ((cam.z - self.world() * 0.5) / snap).floor() * snap;
                shift = [(ox - self.origin[0]) / self.world(), (oz - self.origin[1]) / self.world()];
                self.origin = [ox, oz];
            }
            plan.update = Some((shift, !self.valid));
            plan.ceilings = ceilings;
            self.valid = true;
            self.shadow_stale = true;
            self.grid_stale = true;
        }
        if !ceilings {
            self.ceiling_valid = false;
        }
        plan.height = height_map && self.valid;
        let range = s.get("LongShadowRange");
        c[35] = [self.origin[0], self.origin[1], self.world(), range];
        plan.long = height_map && want_long;
        plan.volume = height_map && want_volume;

        let maps = casters.filter(|_| plan.long || plan.volume);
        plan.casters = maps.is_some_and(|m| m.near.is_some() || m.far.is_some());
        for (k, m) in [maps.and_then(|m| m.near.as_ref()), maps.and_then(|m| m.far.as_ref())].into_iter().enumerate() {
            let at = if k == 0 { 47 } else { 54 };
            match m {
                Some(m) => {
                    c[at..at + 3].copy_from_slice(&m.rows);
                    c[at + 3] = [1.0, m.texel, m.texel, m.bias];
                }
                None => c[at..at + 4].fill([0.0; 4]),
            }
        }

        plan.grid = plan.long && s.get("LongShadowQuality") > 0.0;
        if plan.grid {
            let grid = grid_constants(sun, self.origin, range, self.world());
            plan.grid_redo = self.grid_stale || grid != self.grid_consts;
            self.grid_consts = grid;
            self.grid_stale = false;
        }
        let grid = if plan.grid { self.grid_consts } else { [[0.0; 4]; 2] };
        c[52] = grid[0];
        c[53] = grid[1];
        c[34][3] = if plan.long { s.get("LongShadows") } else { 0.0 };
        c[37][0] = if plan.volume { s.get("VolumetricLight") } else { 0.0 };
        if plan.volume {
            let moved = (0..3).map(|j| (sun[j] - self.shadow_sun[j]).abs()).sum::<f32>() > 1e-4;
            plan.shadow_redo = self.shadow_stale || moved;
            if plan.shadow_redo {
                self.shadow_sun = sun;
                self.shadow_stale = false;
            }
        }
        plan
    }

    /// The height map now (s2 for the trace, s0 of the shadow heights).
    pub(super) fn map(&self) -> Option<&wgpu::TextureView> {
        self.maps.as_ref().map(|m| &m.maps[self.index])
    }

    /// The ceiling map, when it was built for this weather.
    pub(super) fn ceiling(&self) -> Option<&wgpu::TextureView> {
        self.maps.as_ref().filter(|_| self.ceiling_valid).map(|m| &m.ceil[self.index])
    }

    pub(super) fn grid(&self) -> Option<&wgpu::TextureView> {
        self.maps.as_ref().map(|m| &m.grid[self.grid_index])
    }

    pub(super) fn shadow_heights(&self) -> Option<&wgpu::TextureView> {
        self.maps.as_ref().map(|m| &m.shadow)
    }

    /// Splat and merge (pipeline.cpp:1023-1119), the light grid (1124-1195), the shadow heights (3601-3606).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode(&mut self, g: &mut Gpu, device: &crate::dev::Dev, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, plan: &Plan, lin_z: &wgpu::TextureView, size: (u32, u32), regs: &Regs) {
        if plan.update.is_none() && !plan.grid_redo && !plan.shadow_redo {
            return;
        }
        let world = self.world();
        let m = self.maps.get_or_insert_with(|| Maps::new(device, g));
        if let Some((shift, fresh)) = plan.update {
            if m.points.as_ref().is_none_or(|p| p.2 != size) {
                m.points = Some(points(device, size));
            }
            let (pc, tc) = (&regs[1], &regs[3..6]);
            let previous = self.index;
            self.index ^= 1;
            // Twice with shelter: the top surfaces, then the undersides of roofs and bridges (pipeline.cpp:1043-1113).
            for pass in 0..if plan.ceilings { 2 } else { 1 } {
                let splat: [[f32; 4]; 8] = [
                    *pc,
                    tc[0],
                    tc[1],
                    tc[2],
                    [self.origin[0], self.origin[1], 1.0 / world, tc[1][3]],
                    [-1.0 / SIZE as f32, 1.0 / SIZE as f32, 0.0, 0.0],
                    [1.0 / size.0 as f32, 1.0 / size.1 as f32, 0.0, 0.0],
                    // Beyond ~400 m the depth is too coarse; keep the car out. Photo mode: 1200 m, no car (pipeline.cpp:1088).
                    [pass as f32, if self.photo { 1200.0 } else { 400.0 }, if self.photo { 0.0 } else { 1.0 }, 0.0],
                ];
                queue.write_buffer(&m.splat_buf[pass], 0, bytemuck::cast_slice(&splat));
                g.splat(device, queue, encoder, m, pass, lin_z);
                let (map, fresh) = if pass == 1 { (&m.ceil, !self.ceiling_valid) } else { (&m.maps, fresh) };
                g.run(
                    device,
                    queue,
                    encoder,
                    Pass::new("PS_HeightMerge", &map[self.index], R32)
                        .s(0, &map[previous])
                        .s(1, &m.frame)
                        .p0([shift[0], shift[1], if fresh { 1.0 } else { 0.0 }, if pass == 1 { 0.0 } else { 0.08 }])
                        .p1([1.0 / SIZE as f32, self.origin[0], self.origin[1], world]),
                );
            }
            self.ceiling_valid = plan.ceilings;
        }
        if plan.grid_redo {
            let [[_, _, _, _], [_, ch, margin, range]] = self.grid_consts;
            let sy = regs[7][1];
            g.run(device, queue, encoder, Pass::new("PS_LightGridInit", &m.grid[0], RG32).s(0, &m.maps[self.index]).p0([0.5 / SIZE as f32, 0.0, 0.0, 0.0]));
            // Sweeps of four, the window x4 a sweep, the last one cut to the range; capped (pipeline.cpp:1174-1192).
            let texel = world / SIZE as f32;
            let wanted = (range * ch / texel).ceil();
            let cells = if wanted < 1_048_576.0 { wanted as i32 } else { 1_048_576 };
            let (mut window, mut index) = (1i32, 0usize);
            while window < cells {
                let next = if window * 4 < cells { window * 4 } else { cells };
                let offset: [f32; 3] = std::array::from_fn(|j| ((j as i32 + 1) * window).min(next - window) as f32 / SIZE as f32);
                let drop = (sy + margin) / ch * world;
                g.run(
                    device,
                    queue,
                    encoder,
                    Pass::new("PS_LightGridSweep", &m.grid[index ^ 1], RG32)
                        .s(0, &m.grid[index])
                        .p0([offset[0], offset[1], offset[2], drop])
                        .p1([world, 0.0, 0.0, 0.0]),
                );
                index ^= 1;
                window = next;
            }
            self.grid_index = index;
        }
        if plan.shadow_redo {
            g.run(device, queue, encoder, Pass::new("PS_ShadowHeight", &m.shadow, R32).s(0, &m.maps[self.index]));
        }
    }
}

/// pipeline.cpp:1148-1163: the grid's x along the light's horizontal direction, the corner in whole cells.
fn grid_constants(sun: [f32; 3], origin: [f32; 2], range: f32, world: f32) -> [[f32; 4]; 2] {
    let (sx, sy, sz) = (sun[0], sun[1], sun[2]);
    let horizontal = (sx * sx + sz * sz).sqrt();
    let (lx, lz) = if horizontal > 1e-3 { (sx / horizontal, sz / horizontal) } else { (1.0, 0.0) };
    let ch = horizontal.max(1e-3);
    let margin = 0.012 + 0.02 * (1.0 - sy * 3.0).clamp(0.0, 1.0);
    let texel = world / SIZE as f32;
    let (mx, mz) = (origin[0] + world * 0.5, origin[1] + world * 0.5);
    let along = ((mx * lx + mz * lz - world * 0.5) / texel).floor() * texel;
    let across = ((-mx * lz + mz * lx - world * 0.5) / texel).floor() * texel;
    [[lx, lz, along, across], [1.0 / world, ch, margin, range]]
}

/// pipeline.cpp:997-1010: a point per 5 x 5 pixels, at its centre.
fn points(device: &crate::dev::Dev, (w, h): (u32, u32)) -> (wgpu::Buffer, u32, (u32, u32)) {
    use wgpu::util::DeviceExt;
    let (cols, rows) = (w / 5, h / 5);
    let mut data = Vec::with_capacity((cols * rows * 2) as usize);
    for y in 0..rows {
        for x in 0..cols {
            data.push((x as f32 * 5.0 + 2.5) / w as f32);
            data.push((y as f32 * 5.0 + 2.5) / h as f32);
        }
    }
    if data.is_empty() {
        data.extend([0.0, 0.0]);
    }
    let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("tmvs-splat-points"),
        contents: bytemuck::cast_slice(&data),
        usage: wgpu::BufferUsages::VERTEX,
    });
    (buf, cols * rows, (w, h))
}

impl Maps {
    fn new(device: &crate::dev::Dev, g: &Gpu) -> Maps {
        let mk = |l, s, f| super::make_view(device, l, s, f);
        let full = (SIZE, SIZE);
        let splat_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmvs-splat"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmvs-splat"),
            bind_group_layouts: &[Some(&g.bgl0), Some(&g.bgl1), Some(&splat_bgl)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2];
        let splat_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("PS_HeightSplat"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &g.module,
                entry_point: Some("vs_splat"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Instance, attributes: &attrs })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &g.module,
                entry_point: Some("PS_HeightSplat"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: R32, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState::default(),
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
        });
        Maps {
            frame: mk("tmvs-height-frame", full, R32),
            depth: depth_view(device),
            maps: [mk("tmvs-height-map", full, R32), mk("tmvs-height-map", full, R32)],
            ceil: [mk("tmvs-ceiling-map", full, R32), mk("tmvs-ceiling-map", full, R32)],
            shadow: mk("tmvs-shadow-height", (SIZE / 2, SIZE / 2), R32),
            grid: [mk("tmvs-light-grid", full, RG32), mk("tmvs-light-grid", full, RG32)],
            points: None,
            splat_buf: [0, 1].map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tmvs-splat-regs"),
                    size: 128,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            }),
            splat_bgl,
            splat_pipe,
        }
    }
}

impl Gpu {
    /// kSplatVS + PS_HeightSplat: this frame's depth as points into the map's frame target (pipeline.cpp:1046-1098).
    fn splat(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, m: &Maps, pass: usize, lin_z: &wgpu::TextureView) {
        let Some((points, count, _)) = &m.points else { return };
        let (b0, b1) = self.bind_groups(device, queue, &Pass::new("PS_HeightSplat", &m.frame, R32).s(super::S_LIN_Z, lin_z));
        let b2 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmvs-splat"),
            layout: &m.splat_bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: m.splat_buf[pass].as_entire_binding() }],
        });
        let writes = self.prof.as_mut().and_then(|t| t.pass("PS_HeightSplat"));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("PS_HeightSplat"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &m.frame,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &m.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: writes,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&m.splat_pipe);
        pass.set_bind_group(0, &b0, &[]);
        pass.set_bind_group(1, &b1, &[]);
        pass.set_bind_group(2, &b2, &[]);
        pass.set_vertex_buffer(0, points.slice(..));
        pass.draw(0..6, 0..*count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_corner_in_whole_cells() {
        let g = grid_constants([0.6, 0.64, 0.48], [-320.0, 100.0], 120.0, WORLD);
        let texel = WORLD / SIZE as f32;
        assert!((g[0][0] - 0.78).abs() < 1e-3 && (g[0][1] - 0.62).abs() < 1e-2);
        assert!((g[0][2] / texel - (g[0][2] / texel).round()).abs() < 1e-3);
        assert!((g[0][3] / texel - (g[0][3] / texel).round()).abs() < 1e-3);
        assert_eq!(g[1][3], 120.0);
    }
}
