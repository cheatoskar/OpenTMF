//! MediaTracker effects on the renderer side (docs/befund-mediatracker.md):
//! fade, `FxColors` colour correction, bloom strength, camera shake and 2D overlays (images, triangles).
//! [`MediaFx`] is plain data; `SceneRenderer::set_media_fx` / `set_media_frame` hand it to the frame.
//!
//! Not drawn: depth of field (`FxBlurDepth`), motion blur (`FxBlurMotion`) and trails. The original's shaders
//! for them are not in the extracted sources and the renderer has no resolved depth to sample; the flags are
//! carried in [`MediaFx`] so a host can show that they are requested. `FxColors`' far set is not used either
//! (it blends by depth): the near set applies to the whole image.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use crate::Camera;

/// Neutral values of analysis of the original executable.
const NEUTRAL_MODULATE: f32 = 1.0;
const NEUTRAL_BLEND: f32 = 1.0;

/// `ComputeShaderConstantsFromParam` result: the rows of `rgb' = M * (c', 1)` and the contrast exponent
/// (docs/befund-postfx.md 4.1/4.3; the structure is [B], the order of hue/saturation/brightness [V]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grade {
    pub rows: [[f32; 4]; 3],
    pub power: f32,
}

impl Grade {
    pub const IDENTITY: Grade = Grade { rows: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], power: 1.0 };

    pub fn is_identity(&self) -> bool {
        self.power == 1.0 && self.rows == Self::IDENTITY.rows
    }

    /// From one `ColorParams` set and the key's intensity (the weight towards the neutral values).
    pub fn from_params(p: &tmf_media::mediatracker::ColorParams, weight: f32) -> Grade {
        let k = weight.clamp(0.0, 1.0);
        let lerp = |n: f32, v: f32| n + (v - n) * k;
        let (inverse, hue, sat, bright, contrast) =
            (lerp(0.0, p.inverse), lerp(0.0, p.hue), lerp(0.0, p.saturation), lerp(0.0, p.brightness), lerp(0.0, p.contrast));
        let modulate = p.rgb.map(|v| lerp(NEUTRAL_MODULATE, v));
        let blend = [p.unknown[0], p.unknown[1], p.unknown[2]].map(|v| lerp(NEUTRAL_BLEND, v));
        let blend_alpha = lerp(0.0, p.unknown[3]);

        // hue: rotation about the grey axis by 2 pi hue
        let a = std::f32::consts::TAU * hue;
        let hue_m = glam::Mat3::from_axis_angle(Vec3::ONE.normalize(), a);
        // saturation (equal-weight grey, not Rec.709)
        let sat_m = if sat < 0.0 {
            let g = -sat / 3.0;
            glam::Mat3::from_cols_array(&[1.0 + sat + g, g, g, g, 1.0 + sat + g, g, g, g, 1.0 + sat + g])
        } else {
            let d = 1.0 + 2.0 * sat;
            glam::Mat3::from_cols_array(&[d, -sat, -sat, -sat, d, -sat, -sat, -sat, d])
        };
        let m = sat_m * hue_m;
        // rows (output channels), normalised to a sum of 1
        let mut rows = [[0.0f32; 4]; 3];
        for (r, row) in rows.iter_mut().enumerate() {
            let v = [m.x_axis[r], m.y_axis[r], m.z_axis[r]];
            let s: f32 = v.iter().sum();
            let n = if s.abs() > 1e-6 { 1.0 / s } else { 1.0 };
            for c in 0..3 {
                row[c] = v[c] * n;
            }
        }
        for (r, row) in rows.iter_mut().enumerate() {
            // brightness
            let (scale, add) = if bright >= 0.0 { (1.0 - bright, bright) } else { (1.0 + bright, 0.0) };
            for v in row.iter_mut().take(3) {
                *v *= scale;
            }
            row[3] += add;
            // modulate scales the output channel
            for v in row.iter_mut() {
                *v *= modulate[r];
            }
            // blend towards BlendRGB by BlendAlpha
            for v in row.iter_mut() {
                *v *= 1.0 - blend_alpha;
            }
            row[3] += blend_alpha * blend[r];
            // invert: row * (1 - 2 I), offset + I * row sum
            let sum: f32 = row.iter().take(3).sum();
            for v in row.iter_mut().take(3) {
                *v *= 1.0 - 2.0 * inverse;
            }
            row[3] += inverse * sum;
        }
        let power = if contrast >= 0.0 { 1.0 / (1.0 - contrast).max(1.0 / 127.0) } else { 1.0 + contrast };
        Grade { rows, power }
    }
}

/// A 2D overlay that is not text (text belongs to the UI layer).
#[derive(Clone, Debug, PartialEq)]
pub struct MediaOverlay {
    pub kind: MediaOverlayKind,
    /// Screen units: x right, y up, the screen height is 2 (`CControlEffectSimi`).
    pub position: [f32; 2],
    pub rotation: f32,
    pub scale: [f32; 2],
    pub opacity: f32,
    /// 0 front .. 1 back.
    pub depth: f32,
    pub centered: bool,
    pub track: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MediaOverlayKind {
    /// Image file as stored in the clip, resolved by the texture source; a unit square scaled by `scale`.
    Image { path: String },
    Triangles { positions: Vec<[f32; 2]>, colors: Vec<[f32; 4]>, triangles: Vec<[u32; 3]> },
}

/// Everything of one MediaTracker frame that the renderer draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaFx {
    /// Fade colour (0..1 gamma values) and coverage; composed over the image after bloom and colours.
    pub fade: Option<([f32; 3], f32)>,
    /// Near set of `FxColors`; `None` = off.
    pub grade: Option<Grade>,
    /// Bloom `Intensity` of the clip (0..1); `None` keeps the setting's bloom.
    pub bloom: Option<f32>,
    pub overlays: Vec<MediaOverlay>,
    /// Requested but not drawn, see the module docs.
    pub depth_of_field: bool,
    pub motion_blur: bool,
    pub trails: bool,
}

impl MediaFx {
    pub fn from_frame(f: &tmf_media::Frame<'_>) -> MediaFx {
        use tmf_media::OverlayContent;
        let mut overlays: Vec<MediaOverlay> = f
            .overlays
            .iter()
            .filter_map(|o| {
                let kind = match &o.content {
                    OverlayContent::Text { .. } => return None,
                    OverlayContent::Image { path } if path.is_empty() => return None,
                    OverlayContent::Image { path } => MediaOverlayKind::Image { path: (*path).to_string() },
                    OverlayContent::Triangles { positions, colors, triangles } => MediaOverlayKind::Triangles {
                        positions: positions.iter().map(|p| [p[0], p[1]]).collect(),
                        colors: colors.to_vec(),
                        triangles: triangles.to_vec(),
                    },
                };
                Some(MediaOverlay {
                    kind,
                    position: o.position,
                    rotation: o.rotation,
                    scale: o.scale,
                    opacity: o.opacity,
                    depth: o.depth,
                    centered: o.centered,
                    track: o.track,
                })
            })
            .collect();
        // back to front, later tracks on top at equal depth
        overlays.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.track.cmp(&b.track)));
        MediaFx {
            fade: f.fade.filter(|x| x.alpha > 0.0).map(|x| (x.color, x.alpha.clamp(0.0, 1.0))),
            grade: f.colors.map(|k| Grade::from_params(&k.near, k.intensity)).filter(|g| !g.is_identity()),
            bloom: f.bloom.map(|b| b.intensity.clamp(0.0, 1.0)),
            overlays,
            depth_of_field: f.blur_depth.is_some(),
            motion_blur: f.motion_blur,
            trails: f.trails,
        }
    }

    /// The post chain (bloom composite) has to run for this frame.
    pub fn needs_post(&self) -> bool {
        self.fade.is_some() || self.grade.is_some() || self.bloom.is_some()
    }
}

impl Camera {
    /// The camera with a `tmf_media::Shake` applied: `offset` in metres moves the eye, `angles` (pitch, yaw, roll in
    /// radians) turn the view in camera space.
    pub fn shaken(&self, offset: [f32; 3], angles: [f32; 3]) -> Camera {
        let rot = Mat4::from_euler(glam::EulerRot::YXZ, angles[1], angles[0], angles[2]);
        let off = Vec3::from_array(offset);
        Camera { view: rot * self.view * Mat4::from_translation(-off), proj: self.proj, position: self.position + off }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct OverlayVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

/// One draw: vertices `first..first + count` with the white texture (`None`) or an image.
pub(crate) struct OverlayDraw {
    pub image: Option<String>,
    pub first: u32,
    pub count: u32,
}

/// Overlay geometry in NDC for a screen of `aspect` (width / height).
pub(crate) fn overlay_vertices(overlays: &[MediaOverlay], aspect: f32) -> (Vec<OverlayVertex>, Vec<OverlayDraw>) {
    let mut verts = Vec::new();
    let mut draws = Vec::new();
    for o in overlays {
        let (s, c) = o.rotation.sin_cos();
        let place = |p: [f32; 2]| -> [f32; 2] {
            let (x, y) = (p[0] * o.scale[0], p[1] * o.scale[1]);
            let (x, y) = (x * c - y * s + o.position[0], x * s + y * c + o.position[1]);
            [x / aspect, y]
        };
        let first = verts.len() as u32;
        match &o.kind {
            MediaOverlayKind::Image { path } => {
                let (ox, oy) = if o.centered { (0.0, 0.0) } else { (1.0, -1.0) };
                let corner = |x: f32, y: f32| ([x + ox, y + oy], [(x + 1.0) * 0.5, (1.0 - y) * 0.5]);
                let quad = [corner(-1.0, 1.0), corner(1.0, 1.0), corner(1.0, -1.0), corner(-1.0, -1.0)];
                for i in [0usize, 1, 2, 0, 2, 3] {
                    let (p, uv) = quad[i];
                    verts.push(OverlayVertex { pos: place(p), uv, color: [1.0, 1.0, 1.0, o.opacity] });
                }
                draws.push(OverlayDraw { image: Some(path.clone()), first, count: 6 });
            }
            MediaOverlayKind::Triangles { positions, colors, triangles } => {
                for t in triangles {
                    for &i in t {
                        let i = i as usize;
                        let (Some(p), c) = (positions.get(i), colors.get(i).copied().unwrap_or([1.0; 4])) else { continue };
                        verts.push(OverlayVertex { pos: place(*p), uv: [0.0; 2], color: [c[0], c[1], c[2], c[3] * o.opacity] });
                    }
                }
                let count = verts.len() as u32 - first;
                if count > 0 {
                    draws.push(OverlayDraw { image: None, first, count: count - count % 3 });
                }
            }
        }
    }
    (verts, draws)
}

const MAX_VERTS: usize = 16384;

/// Pipeline, vertex buffer and image cache of the overlay pass.
pub(crate) struct Overlays {
    pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    vbuf: wgpu::Buffer,
    white: wgpu::BindGroup,
    images: std::collections::HashMap<String, Option<wgpu::BindGroup>>,
    draws: Vec<OverlayDraw>,
}

impl Overlays {
    pub(crate) fn new(device: &crate::dev::Dev, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-media"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-media"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-media"),
            source: wgpu::ShaderSource::Wgsl(include_str!("media.wgsl").into()),
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tmf-render-media"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<OverlayVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(if crate::renderer::linear_target(format) { "fs_linear" } else { "fs" }),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tmf-render-media"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-render-media"),
            size: (MAX_VERTS * std::mem::size_of::<OverlayVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let white_tex = crate::renderer::upload_texture(
            device,
            queue,
            &crate::texture::PreparedTexture {
                format: crate::texture::TexFormat::Rgba8,
                width: 1,
                height: 1,
                mips: vec![vec![255; 4]],
            },
            "tmf-render-media-white",
        );
        let white = Self::bind(device, &layout, &sampler, &white_tex.create_view(&Default::default()));
        Overlays { pipe, layout, sampler, vbuf, white, images: Default::default(), draws: Vec::new() }
    }

    fn bind(device: &crate::dev::Dev, layout: &wgpu::BindGroupLayout, sampler: &wgpu::Sampler, view: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmf-render-media"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        })
    }

    /// Uploads the frame's geometry and loads images not seen before through `load` (`None` = not loadable, remembered).
    pub(crate) fn prepare(
        &mut self,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        overlays: &[MediaOverlay],
        aspect: f32,
        load: &dyn Fn(&str) -> Option<crate::texture::PreparedTexture>,
    ) {
        let (mut verts, mut draws) = overlay_vertices(overlays, aspect);
        if verts.len() > MAX_VERTS {
            verts.truncate(MAX_VERTS - MAX_VERTS % 3);
            draws.retain(|d| (d.first + d.count) as usize <= verts.len());
        }
        for d in &draws {
            if let Some(path) = &d.image
                && !self.images.contains_key(path)
            {
                let bind = load(path).map(|p| {
                    let tex = crate::renderer::upload_texture(device, queue, &p, "tmf-render-media-image");
                    Self::bind(device, &self.layout, &self.sampler, &tex.create_view(&Default::default()))
                });
                self.images.insert(path.clone(), bind);
            }
        }
        draws.retain(|d| d.image.as_ref().is_none_or(|p| self.images.get(p).is_some_and(Option::is_some)));
        if !verts.is_empty() {
            queue.write_buffer(&self.vbuf, 0, bytemuck::cast_slice(&verts));
        }
        self.draws = draws;
    }

    /// Draws the prepared overlays over `target` (kept), inside `viewport` (x, y, width, height in pixels) when
    /// the scene covers only part of the target.
    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, viewport: Option<[u32; 4]>) {
        if self.draws.is_empty() {
            return;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tmf-render-media"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some([x, y, w, h]) = viewport {
            pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
            pass.set_scissor_rect(x, y, w, h);
        }
        pass.set_pipeline(&self.pipe);
        pass.set_vertex_buffer(0, self.vbuf.slice(..));
        for d in &self.draws {
            let bind = d.image.as_ref().and_then(|p| self.images.get(p)).and_then(Option::as_ref).unwrap_or(&self.white);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(d.first..d.first + d.count, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_media::mediatracker::ColorParams;

    fn neutral() -> ColorParams {
        ColorParams { rgb: [1.0; 3], unknown: [1.0, 1.0, 1.0, 0.0], ..Default::default() }
    }

    fn apply(g: &Grade, c: [f32; 3]) -> [f32; 3] {
        let x = c.map(|x| if x > 0.5 { 1.0 - 0.5 * (2.0 * (1.0 - x)).powf(g.power) } else { 0.5 * (2.0 * x).powf(g.power) });
        std::array::from_fn(|r| g.rows[r][0] * x[0] + g.rows[r][1] * x[1] + g.rows[r][2] * x[2] + g.rows[r][3])
    }

    #[test]
    fn neutral_set_is_identity() {
        assert!(Grade::from_params(&neutral(), 1.0).is_identity());
        let p = ColorParams { saturation: -1.0, contrast: 0.5, hue: 0.2, ..neutral() };
        assert!(Grade::from_params(&p, 0.0).is_identity());
    }

    #[test]
    fn full_desaturation_is_grey() {
        let g = Grade::from_params(&ColorParams { saturation: -1.0, ..neutral() }, 1.0);
        let o = apply(&g, [0.9, 0.3, 0.1]);
        let m = (0.9 + 0.3 + 0.1) / 3.0;
        assert!(o.iter().all(|v| (v - m).abs() < 1e-4), "{o:?}");
    }

    #[test]
    fn invert_and_blend() {
        let inv = Grade::from_params(&ColorParams { inverse: 1.0, ..neutral() }, 1.0);
        let o = apply(&inv, [0.2, 0.5, 0.9]);
        for (a, b) in o.iter().zip([0.8, 0.5, 0.1]) {
            assert!((a - b).abs() < 1e-4, "{o:?}");
        }
        let blend = Grade::from_params(&ColorParams { unknown: [0.0, 0.0, 0.0, 0.5], ..neutral() }, 1.0);
        let o = apply(&blend, [1.0, 0.6, 0.2]);
        for (a, b) in o.iter().zip([0.5, 0.3, 0.1]) {
            assert!((a - b).abs() < 1e-4, "{o:?}");
        }
    }

    #[test]
    fn contrast_exponent() {
        assert!((Grade::from_params(&ColorParams { contrast: 0.5, ..neutral() }, 1.0).power - 2.0).abs() < 1e-5);
        assert!((Grade::from_params(&ColorParams { contrast: -0.5, ..neutral() }, 1.0).power - 0.5).abs() < 1e-5);
    }

    #[test]
    fn overlay_geometry() {
        let tri = MediaOverlay {
            kind: MediaOverlayKind::Triangles {
                positions: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                colors: vec![[1.0, 0.0, 0.0, 1.0]; 3],
                triangles: vec![[0, 1, 2]],
            },
            position: [0.5, 0.0],
            rotation: 0.0,
            scale: [1.0, 1.0],
            opacity: 0.5,
            depth: 0.0,
            centered: true,
            track: 0,
        };
        let (v, d) = overlay_vertices(&[tri], 2.0);
        assert_eq!((v.len(), d.len(), d[0].count), (3, 1, 3));
        assert_eq!(v[0].pos, [0.25, 0.0]);
        assert_eq!(v[1].pos, [0.75, 0.0]);
        assert_eq!(v[2].color[3], 0.5);
    }

    #[test]
    fn shake_moves_the_eye() {
        let cam = Camera::look_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 5.0), 1.0, 1.5, 0.1, 100.0);
        let s = cam.shaken([0.0, 0.5, 0.0], [0.0; 3]);
        assert_eq!(s.position, Vec3::new(0.0, 1.5, 0.0));
        let eye_in_view = s.view.transform_point3(s.position);
        assert!(eye_in_view.length() < 1e-5);
    }
}
