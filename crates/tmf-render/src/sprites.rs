//! Sprite visuals (`CPlugVisualSprite`, the leaves of the Rally trees): one instance per sprite, expanded
//! to a camera-facing quad in the vertex shader (`vs_sprite`). The per-batch data (placement, bounding box,
//! atlas, LOD range) lives in a storage buffer, so nothing is rebuilt per frame except the camera axes.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use tmf_scene::SpriteBatch;
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SpriteVertex {
    pos_size: [f32; 4],
    ids: [u32; 2],
}

const ATTRS: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![0 => Float32x4, 1 => Uint32x2];
/// vec4 per batch in the storage buffer, see `sprite_batches` in shader.wgsl.
const BATCH_VEC4: usize = 8;

pub(crate) struct Draw {
    pub material: u32,
    pub blend: bool,
    pub range: std::ops::Range<u32>,
}

#[derive(Clone)]
pub(crate) struct Target {
    pub format: wgpu::TextureFormat,
    pub samples: u32,
    pub alpha_to_coverage: bool,
}

type Pipes = (Vec<wgpu::RenderPipeline>, wgpu::RenderPipeline);

pub(crate) struct Sprites {
    bgl: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    /// With alpha-to-coverage two passes: depth of the covered samples, then colour at equal depth.
    cutout: Vec<wgpu::RenderPipeline>,
    blend: wgpu::RenderPipeline,
    target: Target,
    /// `cutout` and `blend` while the TMVS chain runs (`set_chain`), swapped in while `chain_on`.
    chain: Option<((wgpu::TextureFormat, bool), Pipes)>,
    chain_on: bool,
    cam: wgpu::Buffer,
    bind: Option<wgpu::BindGroup>,
    verts: Option<wgpu::Buffer>,
    pub draws: Vec<Draw>,
    /// The coarsest level of the cut-out batches for the water mirror: the original's mirror pictures set `TreeMipForceLowQ`,
    /// with which analysis of the original executable takes the last level at any distance.
    mirror: Option<(wgpu::Buffer, Vec<Draw>)>,
    /// Depth of the solid parts, then colour at equal depth.
    mirror_pipes: [wgpu::RenderPipeline; 2],
}

/// Bounding box of the batch's sprites in batch space, as scale and bias to [0, 1]
/// (`GbxVisualMadBBox01`). The sprite squares count with their size [V].
fn bbox_mad(b: &SpriteBatch) -> ([f32; 3], [f32; 3]) {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for s in &b.sprites {
        let p = Vec3::from_array(s.position);
        lo = lo.min(p - Vec3::splat(s.size * 0.5));
        hi = hi.max(p + Vec3::splat(s.size * 0.5));
    }
    if b.sprites.is_empty() {
        return ([0.0; 3], [0.0; 3]);
    }
    let scale = Vec3::ONE / (hi - lo).max(Vec3::splat(1e-3));
    (scale.to_array(), (-lo * scale).to_array())
}

impl Sprites {
    pub fn new(
        device: &crate::dev::Dev,
        bgl0: &wgpu::BindGroupLayout,
        bgl1: &wgpu::BindGroupLayout,
        shader: &wgpu::ShaderModule,
        t: &Target,
    ) -> Self {
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-sprites-g2"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-sprites"),
            bind_group_layouts: &[Some(bgl0), Some(bgl1), Some(&bgl)],
            immediate_size: 0,
        });
        let (cutout, blend) = Self::pipelines(device, &layout, shader, t);
        let mirror_pipes = Self::mirror_pipelines(device, &layout, shader, t.format);
        let cam = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-render-sprite-cam"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Sprites {
            bgl,
            layout,
            shader: shader.clone(),
            cutout,
            blend,
            target: t.clone(),
            chain: None,
            chain_on: false,
            cam,
            bind: None,
            verts: None,
            draws: Vec::new(),
            mirror: None,
            mirror_pipes,
        }
    }

    pub fn retarget(&mut self, device: &crate::dev::Dev, t: &Target) {
        (self.cutout, self.blend) = Self::pipelines(device, &self.layout, &self.shader, t);
        if t.format != self.target.format {
            self.mirror_pipes = Self::mirror_pipelines(device, &self.layout, &self.shader, t.format);
        }
        self.target = t.clone();
        self.chain = None;
        self.chain_on = false;
    }

    /// Drops the chain pipelines (the scene shader changed).
    pub fn reset_chain(&mut self) {
        if self.chain_on {
            self.set_chain_off();
        }
        self.chain = None;
    }

    fn set_chain_off(&mut self) {
        let h = &mut self.chain.as_mut().expect("swapped in").1;
        std::mem::swap(&mut self.cutout, &mut h.0);
        std::mem::swap(&mut self.blend, &mut h.1);
        self.chain_on = false;
    }

    /// While the TMVS chain runs: the main pass's format and the scene shader with tags (`crate::matmask`) when
    /// it has the tag target; `None`: the frame's pipelines again.
    pub fn set_chain(&mut self, device: &crate::dev::Dev, chain: Option<(wgpu::TextureFormat, Option<&wgpu::ShaderModule>)>) {
        if self.chain_on {
            let h = &mut self.chain.as_mut().expect("swapped in").1;
            std::mem::swap(&mut self.cutout, &mut h.0);
            std::mem::swap(&mut self.blend, &mut h.1);
            self.chain_on = false;
        }
        let Some((format, tag)) = chain else { return };
        let key = (format, tag.is_some());
        if self.chain.as_ref().is_none_or(|(k, _)| *k != key) {
            let t = Target { format, ..self.target.clone() };
            let pipes = Self::pipelines_tagged(device, &self.layout, tag.unwrap_or(&self.shader), &t, key.1);
            self.chain = Some((key, pipes));
        }
        let h = &mut self.chain.as_mut().expect("made above").1;
        std::mem::swap(&mut self.cutout, &mut h.0);
        std::mem::swap(&mut self.blend, &mut h.1);
        self.chain_on = true;
    }

    fn pipelines(
        device: &crate::dev::Dev,
        layout: &wgpu::PipelineLayout,
        module: &wgpu::ShaderModule,
        t: &Target,
    ) -> Pipes {
        Self::pipelines_tagged(device, layout, module, t, false)
    }

    fn pipelines_tagged(
        device: &crate::dev::Dev,
        layout: &wgpu::PipelineLayout,
        module: &wgpu::ShaderModule,
        t: &Target,
        tag: bool,
    ) -> Pipes {
        let make = |fs: &str| Self::pipeline(device, layout, module, t, "vs_sprite", fs, tag);
        let cutout: &[&str] =
            if t.alpha_to_coverage && t.samples > 1 { &["fs_sprite_depth_a2c", "fs_sprite_color"] } else { &["fs_sprite_cutout"] };
        (cutout.iter().map(|fs| make(fs)).collect(), make("fs_sprite_blend"))
    }

    fn mirror_pipelines(device: &crate::dev::Dev, layout: &wgpu::PipelineLayout, module: &wgpu::ShaderModule, format: wgpu::TextureFormat) -> [wgpu::RenderPipeline; 2] {
        let t = Target { format, samples: 1, alpha_to_coverage: false };
        ["fs_sprite_refl_depth", "fs_sprite_color"].map(|fs| Self::pipeline(device, layout, module, &t, "vs_sprite_refl", fs, false))
    }

    fn pipeline(
        device: &crate::dev::Dev,
        layout: &wgpu::PipelineLayout,
        module: &wgpu::ShaderModule,
        t: &Target,
        vs: &str,
        fs: &str,
        tag: bool,
    ) -> wgpu::RenderPipeline {
        let blend = fs == "fs_sprite_blend";
        let (a2c, equal) = (fs == "fs_sprite_depth_a2c", fs == "fs_sprite_color");
        let depth_only = a2c || fs == "fs_sprite_refl_depth";
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fs),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<SpriteVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &ATTRS,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: t.format,
                        blend: blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: if depth_only { wgpu::ColorWrites::empty() } else { wgpu::ColorWrites::ALL },
                    }),
                    Some(crate::matmask::tag_of(fs).target()),
                ][..if tag { 2 } else { 1 }],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::DEPTH_FORMAT,
                depth_write_enabled: Some(!blend && !equal),
                depth_compare: Some(if equal {
                    wgpu::CompareFunction::Equal
                } else if blend {
                    wgpu::CompareFunction::GreaterEqual
                } else {
                    wgpu::CompareFunction::Greater
                }),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: t.samples,
                mask: !0,
                alpha_to_coverage_enabled: a2c,
            },
            multiview_mask: None,
            cache: None,
        })
    }

    pub fn clear(&mut self) {
        self.mirror = None;
        self.draws.clear();
        self.verts = None;
        self.bind = None;
    }

    /// `near[i]`: camera distance from which batch `i` is drawn (end of the next finer level), 0 = from the camera.
    /// `blend[mi]`/`drawn[mi]`: class and visibility of scene material `mi`.
    pub fn load(
        &mut self,
        device: &crate::dev::Dev,
        batches: &[SpriteBatch],
        near: &[f32],
        blend: &[bool],
        drawn: &[bool],
    ) {
        self.clear();
        let mut order: Vec<usize> = (0..batches.len())
            .filter(|&bi| {
                let b = &batches[bi];
                b.visible && !b.sprites.is_empty() && drawn.get(b.material as usize).copied().unwrap_or(false)
            })
            .collect();
        order.sort_by_key(|&bi| batches[bi].material);
        if order.is_empty() {
            return;
        }
        let mut table: Vec<[f32; 4]> = Vec::with_capacity(order.len() * BATCH_VEC4);
        let mut verts: Vec<SpriteVertex> = Vec::new();
        let last = lod_last(batches.iter().map(|b| (key_of(b), b.lod_level)));
        let (mut mirror_verts, mut mirror_draws): (Vec<SpriteVertex>, Vec<Draw>) = Default::default();
        for (k, &bi) in order.iter().enumerate() {
            let b = &batches[bi];
            let m = Mat4::from_cols_array_2d(&b.transform);
            let rows = m.transpose().to_cols_array_2d();
            let (scale, bias) = bbox_mad(b);
            table.extend([
                rows[0],
                rows[1],
                rows[2],
                [scale[0], scale[1], scale[2], 0.0],
                [bias[0], bias[1], bias[2], 0.0],
                [b.atlas_columns as f32, b.atlas_rows as f32, near.get(bi).copied().unwrap_or(0.0), b.lod_far_distance],
                [b.material as f32, 0.0, 0.0, 0.0],
                [0.0; 4],
            ]);
            let first = verts.len() as u32;
            verts.extend(b.sprites.iter().map(|s| SpriteVertex {
                pos_size: [s.position[0], s.position[1], s.position[2], s.size],
                ids: [k as u32, s.frame],
            }));
            let blend = blend.get(b.material as usize).copied().unwrap_or(false);
            add_draw(&mut self.draws, b.material, blend, first..verts.len() as u32);
            if last[bi] && !blend {
                let from = mirror_verts.len() as u32;
                mirror_verts.extend_from_slice(&verts[first as usize..]);
                add_draw(&mut mirror_draws, b.material, false, from..mirror_verts.len() as u32);
            }
        }
        let table_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("tmf-render-sprite-batches"),
            contents: bytemuck::cast_slice(&table),
            usage: wgpu::BufferUsages::STORAGE,
        });
        self.bind = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmf-render-sprites-g2"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.cam.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: table_buf.as_entire_binding() },
            ],
        }));
        let buffer = |verts: &[SpriteVertex]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("tmf-render-sprite-vertices"),
                contents: bytemuck::cast_slice(verts),
                usage: wgpu::BufferUsages::VERTEX,
            })
        };
        self.verts = Some(buffer(&verts));
        self.mirror = (!mirror_draws.is_empty()).then(|| (buffer(&mirror_verts), mirror_draws));
    }

    /// Camera right and up axes in world space (rows of the view matrix).
    pub fn set_camera(&self, queue: &wgpu::Queue, view: &Mat4) {
        if self.draws.is_empty() {
            return;
        }
        let right = [view.x_axis.x, view.y_axis.x, view.z_axis.x, 0.0];
        let up = [view.x_axis.y, view.y_axis.y, view.z_axis.y, 0.0];
        queue.write_buffer(&self.cam, 0, bytemuck::cast_slice(&[right, up]));
    }

    pub fn is_empty(&self) -> bool {
        self.draws.is_empty()
    }

    /// Draws the leaves into the water mirror.
    pub fn encode_mirror<'b>(&self, pass: &mut wgpu::RenderPass<'_>, bind0: &wgpu::BindGroup, mut bind_for: impl FnMut(u32) -> &'b wgpu::BindGroup) -> u32 {
        let (Some((verts, draws)), Some(bind)) = (&self.mirror, &self.bind) else { return 0 };
        for pipe in &self.mirror_pipes {
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bind0, &[]);
            pass.set_bind_group(2, bind, &[]);
            pass.set_vertex_buffer(0, verts.slice(..));
            for d in draws {
                pass.set_bind_group(1, bind_for(d.material), &[]);
                pass.draw(0..4, d.range.clone());
            }
        }
        2 * draws.len() as u32
    }

    /// Draws the cut-out (`blend == false`) or the blended batches; `bind_for` gives the texture bind group
    /// (group 1) of a scene material.
    pub fn encode<'b>(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        bind0: &wgpu::BindGroup,
        blend: bool,
        mut bind_for: impl FnMut(u32) -> &'b wgpu::BindGroup,
    ) -> u32 {
        let (Some(verts), Some(bind)) = (&self.verts, &self.bind) else { return 0 };
        let mut n = 0;
        let pipes = if blend { std::slice::from_ref(&self.blend) } else { &self.cutout[..] };
        for pipe in pipes {
            let mut first = true;
            for d in self.draws.iter().filter(|d| d.blend == blend) {
                if first {
                    pass.set_pipeline(pipe);
                    pass.set_bind_group(0, bind0, &[]);
                    pass.set_bind_group(2, bind, &[]);
                    pass.set_vertex_buffer(0, verts.slice(..));
                    first = false;
                }
                pass.set_bind_group(1, bind_for(d.material), &[]);
                pass.draw(0..4, d.range.clone());
                n += 1;
            }
        }
        n
    }
}

fn add_draw(draws: &mut Vec<Draw>, material: u32, blend: bool, range: std::ops::Range<u32>) {
    match draws.last_mut() {
        Some(d) if d.material == material => d.range.end = range.end,
        _ => draws.push(Draw { material, blend, range }),
    }
}

type Place = [i32; 3];

fn place(p: [f32; 3]) -> Place {
    p.map(|v| (v * 100.0).round() as i32)
}

fn key_of(b: &SpriteBatch) -> Place {
    let t = b.transform[3];
    place([t[0], t[1], t[2]])
}

/// Whether each LOD entry is the coarsest level of its placement (matched as in `lod_near`).
fn lod_last(entries: impl Iterator<Item = (Place, u32)> + Clone) -> Vec<bool> {
    let mut last: std::collections::HashMap<Place, u32> = Default::default();
    for (p, level) in entries.clone() {
        let l = last.entry(p).or_default();
        *l = level.max(*l);
    }
    entries.map(|(p, level)| last[&p] == level).collect()
}

/// Camera distance from which each LOD entry is drawn: the far limit of the next finer level of the same
/// placement (translation matched to 1 cm), 0 for level 0 or an unmatched level (docs 13.15: level n
/// runs from the far limit of level n-1 to its own).
pub(crate) fn lod_near(entries: impl Iterator<Item = ([f32; 3], u32, f32)> + Clone) -> Vec<f32> {
    use std::collections::HashMap;
    let mut far: HashMap<(Place, u32), f32> = HashMap::new();
    for (p, level, f) in entries.clone() {
        far.insert((place(p), level), f);
    }
    entries
        .map(|(p, level, _)| {
            if level == 0 {
                return 0.0;
            }
            far.get(&(place(p), level - 1)).copied().unwrap_or(0.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{lod_last, lod_near};

    #[test]
    fn the_mirror_takes_the_coarsest_level() {
        let e = [([1, 2, 3], 0), ([1, 2, 3], 2), ([1, 2, 3], 1), ([5, 0, 0], 0)];
        assert_eq!(lod_last(e.into_iter()), vec![false, true, false, true]);
    }

    #[test]
    fn near_is_far_of_previous_level() {
        let e = [([1.0, 2.0, 3.0], 0, 32.0), ([1.0, 2.0, 3.0], 1, 0.0), ([5.0, 0.0, 0.0], 1, 0.0), ([1.0, 2.0, 3.0], 0, 64.0)];
        assert_eq!(lod_near(e.iter().copied()), vec![0.0, 64.0, 0.0, 0.0]);
    }
}
