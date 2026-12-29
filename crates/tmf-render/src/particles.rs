//! Particle and billboard batches (instanced, textured, unlit quads) and flat ribbons (triangle
//! lists, e.g. skid marks), drawn after the transparent scene geometry: ribbons first, then
//! particles.
//!
//! Use:
//! 1. register textures once with [`SceneRenderer::add_particle_texture`] (decoded image) or
//!    [`SceneRenderer::load_particle_texture`] (game path through the scene's texture source);
//! 2. every frame, before [`SceneRenderer::render`], hand over the frame's particles with
//!    [`SceneRenderer::set_particles`] and ribbons with [`SceneRenderer::set_ribbons`]; they stay
//!    until the next call (`&[]` clears them).
//!
//! Batches are drawn in the given order, each with one draw call. Particles inside an
//! [`ParticleBlend::Alpha`] batch are drawn in slice order, so sort them back to front. Particles
//! test depth against the scene but do not write it. They are not lit. Fog: alpha batches blend
//! into the fog colour, additive batches fade out with the fog. Ribbons behave the same, with a
//! small depth bias towards the camera. Textures repeat in u and v (anisotropic filtering).
//!
//! [`SceneRenderer::add_particle_texture`]: crate::SceneRenderer::add_particle_texture
//! [`SceneRenderer::load_particle_texture`]: crate::SceneRenderer::load_particle_texture
//! [`SceneRenderer::set_particles`]: crate::SceneRenderer::set_particles
//! [`SceneRenderer::set_ribbons`]: crate::SceneRenderer::set_ribbons
//! [`SceneRenderer::render`]: crate::SceneRenderer::render

use bytemuck::{Pod, Zeroable};

/// A particle texture. Ids stay valid for the renderer's lifetime (scene changes included).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParticleTextureId(pub u32);

impl ParticleTextureId {
    /// Plain white (1, 1, 1, 1): the particle colour alone.
    pub const WHITE: ParticleTextureId = ParticleTextureId(0);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParticleBlend {
    /// `src · a + dst · (1 − a)`.
    Alpha,
    /// `src · a + dst`.
    Additive,
}

/// One quad. Colours are in the game's colour space like texture texels (TM lights in gamma
/// space); the texture is multiplied with `color`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Particle {
    /// Centre in world space (metres, Y up).
    pub position: [f32; 3],
    /// Rotation around the view axis in radians (camera-facing quads only).
    pub rotation: f32,
    /// Full width and height in metres.
    pub size: [f32; 2],
    /// RGBA multiplier; alpha scales the coverage (both blend modes).
    pub color: [f32; 4],
    /// Texture rectangle `[u0, v0, u1, v1]` (atlas cell); `[0, 0, 1, 1]` for the whole texture.
    pub uv_rect: [f32; 4],
    /// Zero: the quad faces the camera. Otherwise the quad's height runs along this world
    /// direction and it turns around it towards the camera (sparks, streaks, rain).
    pub axis: [f32; 3],
}

/// The particles of one draw call.
#[derive(Clone, Copy, Debug)]
pub struct ParticleBatch<'a> {
    pub texture: ParticleTextureId,
    pub blend: ParticleBlend,
    pub particles: &'a [Particle],
}

/// One ribbon vertex (triangle lists: three vertices per triangle, either winding).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct RibbonVertex {
    /// World space (metres, Y up).
    pub position: [f32; 3],
    pub uv: [f32; 2],
    /// RGBA multiplier like [`Particle::color`].
    pub color: [f32; 4],
}

/// The triangles of one draw call.
#[derive(Clone, Copy, Debug)]
pub struct RibbonBatch<'a> {
    pub texture: ParticleTextureId,
    pub blend: ParticleBlend,
    pub vertices: &'a [RibbonVertex],
}

// position + rotation, size, color, uv_rect, axis
const PARTICLE_ATTRS: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4, 4 => Float32x3];
const RIBBON_ATTRS: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4];

/// A growing vertex buffer and its draws (texture, blend, element range).
#[derive(Default)]
struct Stream {
    buf: Option<wgpu::Buffer>,
    draws: Vec<(u32, ParticleBlend, std::ops::Range<u32>)>,
}

impl Stream {
    fn set<'a, T: Pod>(
        &mut self,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        textures: usize,
        batches: impl Iterator<Item = (ParticleTextureId, ParticleBlend, &'a [T])> + Clone,
    ) {
        self.draws.clear();
        let total: usize = batches.clone().map(|b| b.2.len()).sum();
        if total == 0 {
            return;
        }
        let bytes = (total * std::mem::size_of::<T>()) as u64;
        if self.buf.as_ref().is_none_or(|b| b.size() < bytes) {
            crate::activity::buffer();
            self.buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tmf-render-particles"),
                size: bytes.next_power_of_two().max(4096),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let buf = self.buf.as_ref().expect("just created");
        let mut nonempty = batches.clone().filter(|b| !b.2.is_empty());
        if let (Some((tex, blend, items)), None) = (nonempty.next(), nonempty.next()) {
            // One batch (clouds: 13k sprites, 1 MB): no gathering copy.
            let tex = if (tex.0 as usize) < textures { tex.0 } else { 0 };
            self.draws.push((tex, blend, 0..items.len() as u32));
            queue.write_buffer(buf, 0, bytemuck::cast_slice(items));
            return;
        }
        let mut data: Vec<T> = Vec::with_capacity(total);
        for (tex, blend, items) in batches.filter(|b| !b.2.is_empty()) {
            let first = data.len() as u32;
            data.extend_from_slice(items);
            let tex = if (tex.0 as usize) < textures { tex.0 } else { 0 };
            self.draws.push((tex, blend, first..data.len() as u32));
        }
        queue.write_buffer(buf, 0, bytemuck::cast_slice(&data));
    }
}

/// Index 0 alpha, 1 additive.
struct Pipes {
    particle: [wgpu::RenderPipeline; 2],
    ribbon: [wgpu::RenderPipeline; 2],
    /// Alpha blended without distance fog (the sky clouds).
    cloud: wgpu::RenderPipeline,
    /// Additive, no fog, forced to the far plane (the sun flare).
    sun: wgpu::RenderPipeline,
    /// Additive without depth test: lens flares of lights are screen quads whose visibility the original decides
    /// with a ray test (`LensFlareOccIsVisible` 00957380), not per pixel.
    lamp: wgpu::RenderPipeline,
}

/// Blending of the particles, trails and lens flares. The target's alpha holds what shines by itself (improved.wgsl
/// `imp_em`): added light leaves it alone, else a lamp's flare puts out the glow of the neon strips behind its whole quad.
fn particle_blend(additive: bool) -> wgpu::BlendState {
    use wgpu::{BlendComponent, BlendFactor, BlendOperation};
    let add = |src_factor, dst_factor| BlendComponent { src_factor, dst_factor, operation: BlendOperation::Add };
    if additive {
        wgpu::BlendState { color: add(BlendFactor::SrcAlpha, BlendFactor::One), alpha: add(BlendFactor::Zero, BlendFactor::One) }
    } else {
        wgpu::BlendState { color: add(BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha), alpha: BlendComponent::OVER }
    }
}

/// The particle shader: the scene shader's globals block (same uniform buffer) and particles.wgsl.
pub(crate) fn source() -> String {
    let scene = include_str!("shader.wgsl");
    let globals = &scene[..scene.find("struct Material").expect("Globals vor Material")];
    format!("{globals}\n{}", include_str!("particles.wgsl"))
}

pub(crate) struct Particles {
    bgl: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    pipes: Pipes,
    /// Additive pipelines into the TMVS added-light target (`Rgba16Float`, one sample), made on first use.
    added: Option<Pipes>,
    /// The main-pass pipelines while the TMVS chain runs (`set_chain`: float scene, tag target), made on first use
    /// and swapped with `pipes` while `chain_on`.
    chain: Option<((wgpu::TextureFormat, bool), Pipes)>,
    chain_on: bool,
    target: Target,
    textures: Vec<wgpu::BindGroup>,
    particles: Stream,
    ribbons: Stream,
    clouds: Stream,
    sun: Stream,
    /// The car's flare lights (`SceneRenderer::update_lamps`), drawn with the particles.
    lamps: Stream,
    /// Depth-tested black quads at the block light flares, one occlusion query each (`sunocc`).
    flare_probes: Stream,
    /// Invisible quad at the sun inside the occlusion query (`crate::sunocc`).
    sun_probe: Stream,
}

#[derive(Clone)]
pub(crate) struct Target {
    pub format: wgpu::TextureFormat,
    pub samples: u32,
    pub depth_compare: wgpu::CompareFunction,
    /// Constant depth bias of ribbons towards the camera (sign follows the depth direction).
    pub ribbon_bias: i32,
    /// The TMVS tag target as a second attachment (`crate::matmask`).
    pub tag: bool,
}

impl Particles {
    pub fn new(
        device: &crate::dev::Dev,
        bgl0: &wgpu::BindGroupLayout,
        white: &wgpu::TextureView,
        target: &Target,
    ) -> Self {
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-particles-g1"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-particles"),
            bind_group_layouts: &[Some(bgl0), Some(&bgl)],
            immediate_size: 0,
        });
        let src = source();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-particles"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let pipes = Self::pipelines(device, &layout, &module, target);
        let mut p = Particles {
            bgl,
            layout,
            module,
            pipes,
            added: None,
            chain: None,
            chain_on: false,
            target: target.clone(),
            textures: Vec::new(),
            particles: Stream::default(),
            ribbons: Stream::default(),
            clouds: Stream::default(),
            sun: Stream::default(),
            lamps: Stream::default(),
            flare_probes: Stream::default(),
            sun_probe: Stream::default(),
        };
        p.add_view(device, white);
        p
    }

    pub fn retarget(&mut self, device: &crate::dev::Dev, target: &Target) {
        self.pipes = Self::pipelines(device, &self.layout, &self.module, target);
        self.target = target.clone();
        self.added = None;
        self.chain = None;
        self.chain_on = false;
    }

    /// While the TMVS chain runs: the main pass's format and whether it has the tag target (`crate::matmask`);
    /// `None`: the frame's pipelines again.
    pub fn set_chain(&mut self, device: &crate::dev::Dev, chain: Option<(wgpu::TextureFormat, bool)>) {
        if self.chain_on {
            std::mem::swap(&mut self.pipes, &mut self.chain.as_mut().expect("swapped in").1);
            self.chain_on = false;
        }
        let Some(key) = chain else { return };
        if self.chain.as_ref().is_none_or(|(k, _)| *k != key) {
            let t = Target { format: key.0, tag: key.1, ..self.target.clone() };
            let tagged = key.1.then(|| {
                let src = crate::matmask::tag_source(&source(), &crate::matmask::PARTICLE_TAGS, "");
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("tmf-render-particles-tag"),
                    source: wgpu::ShaderSource::Wgsl(src.into()),
                })
            });
            self.chain = Some((key, Self::pipelines(device, &self.layout, tagged.as_ref().unwrap_or(&self.module), &t)));
        }
        std::mem::swap(&mut self.pipes, &mut self.chain.as_mut().expect("made above").1);
        self.chain_on = true;
    }

    /// Makes the pipelines of `encode_added`.
    pub fn ensure_added(&mut self, device: &crate::dev::Dev) {
        if self.added.is_none() {
            let t = Target { format: crate::added::FORMAT, samples: 1, tag: false, ..self.target.clone() };
            self.added = Some(Self::pipelines(device, &self.layout, &self.module, &t));
        }
    }

    /// The additive ribbons, particles and lamp flares of `encode` again, into the added-light target (after
    /// `ensure_added`). Returns the number of draw calls.
    pub fn encode_added(&self, pass: &mut wgpu::RenderPass<'_>, bind0: &wgpu::BindGroup) -> u32 {
        let Some(p) = &self.added else { return 0 };
        let streams = [
            (&self.ribbons, &p.ribbon[..], true),
            (&self.particles, &p.particle[..], false),
            (&self.lamps, std::slice::from_ref(&p.lamp), false),
        ];
        let mut n = 0;
        for (stream, pipes, ribbon) in streams {
            let Some(buf) = &stream.buf else { continue };
            pass.set_bind_group(0, bind0, &[]);
            pass.set_vertex_buffer(0, buf.slice(..));
            for (tex, blend, range) in stream.draws.iter().filter(|d| d.1 == ParticleBlend::Additive) {
                let _ = blend;
                pass.set_pipeline(&pipes[pipes.len() - 1]);
                pass.set_bind_group(1, &self.textures[*tex as usize], &[]);
                if ribbon {
                    pass.draw(range.clone(), 0..1);
                } else {
                    pass.draw(0..4, range.clone());
                }
                n += 1;
            }
        }
        n
    }

    fn pipelines(
        device: &crate::dev::Dev,
        layout: &wgpu::PipelineLayout,
        module: &wgpu::ShaderModule,
        t: &Target,
    ) -> Pipes {
        let make = |ribbon: bool, additive: bool, nofog: bool, entry: &'static str, on_top: bool| {
            let (vs, stride, step, attrs, topology): (_, _, _, &[wgpu::VertexAttribute], _) =
                if ribbon {
                    (
                        "vs_ribbon",
                        std::mem::size_of::<RibbonVertex>(),
                        wgpu::VertexStepMode::Vertex,
                        &RIBBON_ATTRS,
                        wgpu::PrimitiveTopology::TriangleList,
                    )
                } else {
                    (
                        entry,
                        std::mem::size_of::<Particle>(),
                        wgpu::VertexStepMode::Instance,
                        &PARTICLE_ATTRS,
                        wgpu::PrimitiveTopology::TriangleStrip,
                    )
                };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: stride as u64,
                        step_mode: step,
                        attributes: attrs,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(if nofog {
                        "fs_particle_nofog"
                    } else if on_top {
                        "fs_particle_lamp"
                    } else if additive {
                        "fs_particle_add"
                    } else {
                        "fs_particle"
                    }),
                    compilation_options: Default::default(),
                    targets: &[
                        Some(wgpu::ColorTargetState {
                            format: t.format,
                            blend: Some(particle_blend(additive)),
                            write_mask: wgpu::ColorWrites::ALL,
                        }),
                        // Additive with the depth test marks added light (plugin.cpp:7020); the lens flares
                        // without it and the blended ones leave the tag.
                        Some(if additive && !on_top { crate::matmask::Tag::Added } else { crate::matmask::Tag::None }.target()),
                    ][..if t.tag { 2 } else { 1 }],
                }),
                primitive: wgpu::PrimitiveState {
                    topology,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: crate::DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(if on_top { wgpu::CompareFunction::Always } else { t.depth_compare }),
                    stencil: wgpu::StencilState::default(),
                    bias: if ribbon {
                        wgpu::DepthBiasState {
                            constant: t.ribbon_bias,
                            slope_scale: t.ribbon_bias.signum() as f32,
                            clamp: 0.0,
                        }
                    } else {
                        wgpu::DepthBiasState::default()
                    },
                }),
                multisample: wgpu::MultisampleState {
                    count: t.samples,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            })
        };
        Pipes {
            particle: [make(false, false, false, "vs_particle", false), make(false, true, false, "vs_particle", false)],
            ribbon: [make(true, false, false, "vs_particle", false), make(true, true, false, "vs_particle", false)],
            cloud: make(false, false, true, "vs_cloud", false),
            sun: make(false, true, true, "vs_sun", false),
            lamp: make(false, true, false, "vs_particle", true),
        }
    }

    pub fn add_view(&mut self, device: &crate::dev::Dev, view: &wgpu::TextureView) -> ParticleTextureId {
        self.textures.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmf-render-particle-tex"),
            layout: &self.bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            }],
        }));
        ParticleTextureId(self.textures.len() as u32 - 1)
    }

    pub fn set(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, batches: &[ParticleBatch<'_>]) {
        let it = batches.iter().map(|b| (b.texture, b.blend, b.particles));
        self.particles.set(device, queue, self.textures.len(), it);
    }

    /// The sky clouds (`encode_sky`).
    pub fn set_clouds(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, batches: &[ParticleBatch<'_>]) {
        let it = batches.iter().map(|b| (b.texture, b.blend, b.particles));
        self.clouds.set(device, queue, self.textures.len(), it);
    }

    /// The sun or moon flare, drawn after the clouds.
    pub fn set_sun(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, batches: &[ParticleBatch<'_>]) {
        let it = batches.iter().map(|b| (b.texture, b.blend, b.particles));
        self.sun.set(device, queue, self.textures.len(), it);
    }

    pub fn set_sun_probe(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, batches: &[ParticleBatch<'_>]) {
        let it = batches.iter().map(|b| (b.texture, b.blend, b.particles));
        self.sun_probe.set(device, queue, self.textures.len(), it);
    }

    /// The sun probe with the flare pipeline (additive, far plane). Returns the number of draw calls.
    pub fn encode_sun_probe(&self, pass: &mut wgpu::RenderPass<'_>, bind0: &wgpu::BindGroup) -> u32 {
        self.encode_streams(pass, bind0, &[(&self.sun_probe, std::slice::from_ref(&self.pipes.sun), false)])
    }

    pub fn set_lamps(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, batches: &[ParticleBatch<'_>]) {
        let it = batches.iter().map(|b| (b.texture, b.blend, b.particles));
        self.lamps.set(device, queue, self.textures.len(), it);
    }

    /// One white-texture particle per queued flare, in query order.
    pub fn set_flare_probes(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, probes: &[Particle]) {
        let it = std::iter::once((ParticleTextureId::WHITE, ParticleBlend::Additive, probes));
        self.flare_probes.set(device, queue, self.textures.len(), it);
    }

    /// Draws flare probe `k` inside occlusion query `query(k)` for every probe; the queries are written even when
    /// there is nothing to draw. Returns the number of draw calls.
    pub fn encode_flare_probes(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        bind0: &wgpu::BindGroup,
        count: usize,
        query: impl Fn(usize) -> Option<u32>,
    ) -> u32 {
        let buf = self.flare_probes.buf.as_ref().filter(|_| !self.flare_probes.draws.is_empty());
        if let Some(buf) = buf {
            pass.set_pipeline(&self.pipes.particle[1]);
            pass.set_bind_group(0, bind0, &[]);
            pass.set_bind_group(1, &self.textures[ParticleTextureId::WHITE.0 as usize], &[]);
            pass.set_vertex_buffer(0, buf.slice(..));
        }
        let drawn = self.flare_probes.draws.first().map_or(0, |d| d.2.end as usize);
        let mut n = 0;
        for k in 0..count {
            let Some(q) = query(k) else { continue };
            pass.begin_occlusion_query(q);
            if buf.is_some() && k < drawn {
                pass.draw(0..4, k as u32..k as u32 + 1);
                n += 1;
            }
            pass.end_occlusion_query();
        }
        n
    }

    pub fn set_ribbons(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, batches: &[RibbonBatch<'_>]) {
        let it = batches.iter().map(|b| (b.texture, b.blend, b.vertices));
        self.ribbons.set(device, queue, self.textures.len(), it);
    }

    /// Clouds and sun flare: sky layers at the far plane, drawn before the blended scene so that glass and
    /// other transparent surfaces tint them. Returns the number of draw calls.
    pub fn encode_sky(&self, pass: &mut wgpu::RenderPass<'_>, bind0: &wgpu::BindGroup) -> u32 {
        self.encode_streams(
            pass,
            bind0,
            &[
                (&self.clouds, std::slice::from_ref(&self.pipes.cloud), false),
                (&self.sun, std::slice::from_ref(&self.pipes.sun), false),
            ],
        )
    }

    /// Ribbons, then particles. Returns the number of draw calls.
    pub fn encode(&self, pass: &mut wgpu::RenderPass<'_>, bind0: &wgpu::BindGroup) -> u32 {
        self.encode_streams(
            pass,
            bind0,
            &[
                (&self.ribbons, &self.pipes.ribbon[..], true),
                (&self.particles, &self.pipes.particle[..], false),
                (&self.lamps, std::slice::from_ref(&self.pipes.lamp), false),
            ],
        )
    }

    fn encode_streams(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        bind0: &wgpu::BindGroup,
        streams: &[(&Stream, &[wgpu::RenderPipeline], bool)],
    ) -> u32 {
        let mut n = 0;
        for &(stream, pipes, ribbon) in streams {
            let Some(buf) = &stream.buf else { continue };
            if stream.draws.is_empty() {
                continue;
            }
            pass.set_bind_group(0, bind0, &[]);
            pass.set_vertex_buffer(0, buf.slice(..));
            for (tex, blend, range) in &stream.draws {
                pass.set_pipeline(&pipes[((*blend == ParticleBlend::Additive) as usize).min(pipes.len() - 1)]);
                pass.set_bind_group(1, &self.textures[*tex as usize], &[]);
                if ribbon {
                    pass.draw(range.clone(), 0..1);
                } else {
                    pass.draw(0..4, range.clone());
                }
                n += 1;
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_light_keeps_the_glow_behind_it() {
        let keep = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
        assert_eq!(particle_blend(true).alpha, keep);
        // Smoke in front of a strip covers its glow by its own share.
        assert_eq!(particle_blend(false).alpha, wgpu::BlendComponent::OVER);
    }
}
