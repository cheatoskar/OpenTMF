//! The frame under the plugin host's Dear ImGui as a texture: while something needs it, scene, original menus, HUD
//! and tmf-ui are drawn into an own target first and copied to the window afterwards. The swapchain image itself is
//! never read, so frames without the plugin menu cost nothing.
//!
//! Pictures of the 3D view (`capture_view`): the target before menus and HUD go on it, cut to the asked aspect and
//! scaled on the GPU, read back without waiting ([`PluginView::deliver`]).
//!
//! Menu glass: Horizon's blur (`src/host/ui/ui_blur.cpp`, `blur.hlsl`): half and quarter size, then a 9-tap Gaussian
//! twice per direction at quarter size, on the sRGB-encoded values like its D3D9 surfaces.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use tmf_plugins::abi::ERR_FAILED;
use tmf_plugins::gfx::{self, ViewRequest};

const SHADER: &str = r#"
// step: blur direction in uv; cut: uv offset and size of the part; taps: texels of the part per output pixel
struct Params { step: vec4<f32>, cut: vec4<f32>, taps: vec4<f32> };
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var t: texture_2d<f32>;
@group(0) @binding(2) var s: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VsOut;
    o.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}

@fragment
fn fs_copy(i: VsOut) -> @location(0) vec4<f32> {
    return textureLoad(t, vec2<i32>(i.pos.xy), 0);
}

@fragment
fn fs_scale(i: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSampleLevel(t, s, i.uv, 0.0).rgb, 1.0);
}

// Every texel under the output pixel weighs in: a grid of bilinear reads, each between two texels.
@fragment
fn fs_part(i: VsOut) -> @location(0) vec4<f32> {
    let n = clamp(vec2<i32>(ceil(p.taps.xy * 0.5)), vec2<i32>(1), vec2<i32>(16));
    let px = vec2<f32>(dpdx(i.uv.x), dpdy(i.uv.y));
    var c = vec3<f32>(0.0);
    for (var y = 0; y < n.y; y++) {
        for (var x = 0; x < n.x; x++) {
            let o = (vec2<f32>(f32(x), f32(y)) + 0.5) / vec2<f32>(n) - 0.5;
            c += textureSampleLevel(t, s, p.cut.xy + (i.uv + o * px) * p.cut.zw, 0.0).rgb;
        }
    }
    return vec4<f32>(c / f32(n.x * n.y), 1.0);
}

@fragment
fn fs_blur(i: VsOut) -> @location(0) vec4<f32> {
    let d1 = p.step.xy * 1.3846153846;
    let d2 = p.step.xy * 3.2307692308;
    var c = textureSampleLevel(t, s, i.uv, 0.0).rgb * 0.2270270270;
    c += (textureSampleLevel(t, s, i.uv + d1, 0.0).rgb + textureSampleLevel(t, s, i.uv - d1, 0.0).rgb) * 0.3162162162;
    c += (textureSampleLevel(t, s, i.uv + d2, 0.0).rgb + textureSampleLevel(t, s, i.uv - d2, 0.0).rgb) * 0.0702702703;
    return vec4<f32>(c, 1.0);
}
"#;

/// Holds sRGB-encoded values, as the ImGui painter's textures do.
const ENCODED: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Quarter size of the frame (`ui_blur.cpp` make).
pub fn blur_size((w, h): (u32, u32)) -> (u32, u32) {
    ((w / 4).max(1), (h / 4).max(1))
}

/// Largest part in the middle of `size` with the aspect ratio of `want` (thumbnails.cpp:191 savePicture): x, y, w, h.
fn middle((w, h): (u32, u32), want: (u32, u32)) -> [f32; 4] {
    let (w, h) = (w as f32, h as f32);
    let aspect = want.0 as f32 / want.1 as f32;
    let (pw, ph) = if w > h * aspect { (h * aspect, h) } else { (w, w / aspect) };
    [(w - pw) / 2.0, (h - ph) / 2.0, pw, ph]
}

/// A picture on its way back from the GPU.
struct Shot {
    id: u64,
    row_bytes: u32,
    buf: wgpu::Buffer,
    /// 0 drawn, 1 being mapped, 2 mapped, 3 failed.
    state: Arc<AtomicU8>,
}

struct Step {
    pipeline: Pipe,
    bind: wgpu::BindGroup,
    out: wgpu::TextureView,
}

#[derive(Clone, Copy)]
enum Pipe {
    Scale,
    Blur,
}

struct Frame {
    size: (u32, u32),
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// The same pixels without the sRGB conversion, to read and to draw on.
    encoded: wgpu::TextureView,
    paint: wgpu::TextureView,
    to_window: wgpu::BindGroup,
}

struct Glass {
    steps: Vec<Step>,
    result: wgpu::TextureView,
}

pub struct PluginView {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    copy: wgpu::RenderPipeline,
    scale: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    part: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    no_params: wgpu::Buffer,
    frame: Option<Frame>,
    glass: Option<Glass>,
    shots: Vec<Shot>,
}

impl PluginView {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> PluginView {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("plugin view"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("plugin view"),
            entries: &[
                entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("plugin view"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipe = |entry: &str, target| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: target, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let no_params = params(device, queue, [[0.0; 4]; 3]);
        PluginView {
            copy: pipe("fs_copy", format),
            scale: pipe("fs_scale", ENCODED),
            blur: pipe("fs_blur", ENCODED),
            part: pipe("fs_part", ENCODED),
            device: device.clone(),
            queue: queue.clone(),
            format,
            layout,
            sampler,
            no_params,
            frame: None,
            glass: None,
            shots: Vec::new(),
        }
    }

    fn bind(&self, params: &wgpu::Buffer, src: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("plugin view"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(src) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        })
    }

    fn target(&self, label: &str, size: (u32, u32)) -> wgpu::TextureView {
        self.texture(label, size).create_view(&wgpu::TextureViewDescriptor::default())
    }

    fn texture(&self, label: &str, (w, h): (u32, u32)) -> wgpu::Texture {
        self.device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: ENCODED,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
    }

    /// The target the frame is drawn into instead of the window's image (texture for copies, view for passes).
    pub fn begin(&mut self, size: (u32, u32)) -> (wgpu::Texture, wgpu::TextureView) {
        let size = (size.0.max(1), size.1.max(1));
        if self.frame.as_ref().is_none_or(|f| f.size != size) {
            self.glass = None;
            let plain = self.format.remove_srgb_suffix();
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("plugin view frame"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[plain],
                texture_binding_view_dimension: None,
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let plain_view = |usage| texture.create_view(&wgpu::TextureViewDescriptor { format: Some(plain), usage: Some(usage), ..Default::default() });
            let encoded = plain_view(wgpu::TextureUsages::TEXTURE_BINDING);
            let paint = plain_view(wgpu::TextureUsages::RENDER_ATTACHMENT);
            let to_window = self.bind(&self.no_params, &view);
            self.frame = Some(Frame { size, texture, view, encoded, paint, to_window });
        }
        let f = self.frame.as_ref().expect("just made");
        (f.texture.clone(), f.view.clone())
    }

    /// Frees the targets once nothing reads the frame any more.
    pub fn idle(&mut self) {
        self.frame = None;
        self.glass = None;
    }

    /// The frame shows no glass.
    pub fn drop_glass(&mut self) {
        self.glass = None;
    }

    /// The frame's target for the plugin ImGui, which blends sRGB-encoded values.
    pub fn paint(&self) -> Option<&wgpu::TextureView> {
        self.frame.as_ref().map(|f| &f.paint)
    }

    /// The blurred copy, filled by [`Self::draw_glass`]; `Some` when it was made anew and needs a new bind group.
    pub fn ensure_glass(&mut self) -> Option<wgpu::TextureView> {
        let f = self.frame.as_ref()?;
        if self.glass.is_some() {
            return None;
        }
        let q = blur_size(f.size);
        let half = self.target("plugin glass half", ((f.size.0 / 2).max(1), (f.size.1 / 2).max(1)));
        let a = self.target("plugin glass a", q);
        let b = self.target("plugin glass b", q);
        let mut steps = vec![
            Step { pipeline: Pipe::Scale, bind: self.bind(&self.no_params, &f.encoded), out: half.clone() },
            Step { pipeline: Pipe::Scale, bind: self.bind(&self.no_params, &half), out: a.clone() },
        ];
        // The second round reads twice as far: a wider blur at the same cost (ui_blur.cpp).
        for reach in [1.0, 2.0] {
            let h = params(&self.device, &self.queue, [[reach / q.0 as f32, 0.0, 0.0, 0.0], [0.0; 4], [0.0; 4]]);
            let v = params(&self.device, &self.queue, [[0.0, reach / q.1 as f32, 0.0, 0.0], [0.0; 4], [0.0; 4]]);
            steps.push(Step { pipeline: Pipe::Blur, bind: self.bind(&h, &a), out: b.clone() });
            steps.push(Step { pipeline: Pipe::Blur, bind: self.bind(&v, &b), out: a.clone() });
        }
        self.glass = Some(Glass { steps, result: a.clone() });
        self.glass.as_ref().map(|g| g.result.clone())
    }

    pub fn draw_glass(&self, enc: &mut wgpu::CommandEncoder) {
        for s in self.glass.iter().flat_map(|g| &g.steps) {
            let pipe = match s.pipeline {
                Pipe::Scale => &self.scale,
                Pipe::Blur => &self.blur,
            };
            fullscreen(enc, "plugin glass", pipe, &s.bind, &s.out);
        }
    }

    /// Draws one request from the frame as it is now (3D view, nothing on it yet).
    pub fn shoot(&mut self, enc: &mut wgpu::CommandEncoder, r: ViewRequest) {
        let Some(f) = &self.frame else { return };
        let (fw, fh) = (f.size.0 as f32, f.size.1 as f32);
        let [x, y, w, h] = middle(f.size, (r.width, r.height));
        let p = params(
            &self.device,
            &self.queue,
            [[0.0; 4], [x / fw, y / fh, w / fw, h / fh], [w / r.width as f32, h / r.height as f32, 0.0, 0.0]],
        );
        let tex = self.texture("plugin view picture", (r.width, r.height));
        fullscreen(enc, "plugin view picture", &self.part, &self.bind(&p, &f.encoded), &tex.create_view(&wgpu::TextureViewDescriptor::default()));
        let row_bytes = (r.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("plugin view picture"),
            size: u64::from(row_bytes) * u64::from(r.height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row_bytes), rows_per_image: Some(r.height) },
            },
            tex.size(),
        );
        self.shots.push(Shot { id: r.id, row_bytes, buf, state: Arc::new(AtomicU8::new(0)) });
    }

    /// After the frame's submit: maps what was drawn and hands finished pictures to their plugins. Never waits.
    pub fn deliver(&mut self) {
        if self.shots.is_empty() {
            return;
        }
        for s in &self.shots {
            if s.state.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                let state = s.state.clone();
                s.buf.slice(..).map_async(wgpu::MapMode::Read, move |r| state.store(if r.is_ok() { 2 } else { 3 }, Ordering::Release));
            }
        }
        let _ = self.device.poll(wgpu::PollType::Poll);
        self.shots.retain(|s| match s.state.load(Ordering::Acquire) {
            2 => {
                match s.buf.slice(..).get_mapped_range() {
                    Ok(v) => gfx::finish_view(s.id, Ok(gfx::ViewPixels { row_bytes: s.row_bytes, rgba: &v })),
                    Err(_) => gfx::finish_view(s.id, Err(ERR_FAILED)),
                }
                false
            }
            3 => {
                gfx::finish_view(s.id, Err(ERR_FAILED));
                false
            }
            _ => true,
        });
    }

    /// The frame, pixel for pixel, into the window's image.
    pub fn to_window(&self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        if let Some(f) = &self.frame {
            fullscreen(enc, "plugin view to window", &self.copy, &f.to_window, view);
        }
    }
}

fn params(device: &wgpu::Device, queue: &wgpu::Queue, v: [[f32; 4]; 3]) -> wgpu::Buffer {
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("plugin view params"),
        size: 48,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&buf, 0, bytemuck::cast_slice(&v));
    buf
}

fn fullscreen(enc: &mut wgpu::CommandEncoder, label: &str, pipe: &wgpu::RenderPipeline, bind: &wgpu::BindGroup, out: &wgpu::TextureView) {
    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: out,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipe);
    pass.set_bind_group(0, bind, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_part_has_the_asked_aspect() {
        assert_eq!(middle((1920, 1080), (640, 360)), [0.0, 0.0, 1920.0, 1080.0]);
        assert_eq!(middle((2400, 1080), (640, 360)), [240.0, 0.0, 1920.0, 1080.0]);
        assert_eq!(middle((1080, 1920), (100, 100)), [0.0, 420.0, 1080.0, 1080.0]);
        assert_eq!((blur_size((1920, 1080)), blur_size((3, 3))), ((480, 270), (1, 1)));
    }

    fn read(device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture) -> Vec<u8> {
        let (w, h) = (tex.width(), tex.height());
        let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) };
        enc.copy_texture_to_buffer(tex.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buf, layout }, tex.size());
        queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let v = buf.slice(..).get_mapped_range().unwrap();
        (0..h).flat_map(|y| v[(y * row) as usize..(y * row + w * 4) as usize].to_vec()).collect()
    }

    /// ui_blur.cpp / blur.hlsl on the CPU: linear halving twice, then the 9-tap Gaussian with clamped bilinear reads.
    fn glass_on_cpu(src: &[f32], (w, h): (usize, usize)) -> Vec<f32> {
        let halve = |s: &[f32], w: usize, h: usize| -> Vec<f32> {
            let at = |x: usize, y: usize| s[y * w + x];
            (0..h / 2 * (w / 2))
                .map(|i| {
                    let (x, y) = (i % (w / 2) * 2, i / (w / 2) * 2);
                    ((at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1)) / 4.0).round()
                })
                .collect()
        };
        let mut a = halve(&halve(src, w, h), w / 2, h / 2);
        let (w, h) = (w / 4, h / 4);
        for reach in [1.0f32, 2.0] {
            for (dx, dy) in [(1usize, 0usize), (0, 1)] {
                let n = if dx == 1 { w } else { h };
                let line = |i: usize, p: f32| {
                    let p = p.clamp(0.0, (n - 1) as f32);
                    let (k, f) = (p.floor() as usize, p.fract());
                    let at = |k: usize| if dx == 1 { a[i / w * w + k] } else { a[k * w + i % w] };
                    at(k) * (1.0 - f) + at((k + 1).min(n - 1)) * f
                };
                a = (0..w * h)
                    .map(|i| {
                        let p = (i % w * dx + i / w * dy) as f32;
                        let pair = |o: f32| line(i, p + o * reach) + line(i, p - o * reach);
                        (line(i, p) * 0.227_027_03 + pair(1.384_615_4) * 0.316_216_22 + pair(3.230_769_2) * 0.070_270_27).round()
                    })
                    .collect();
            }
        }
        a
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn window_copy_is_exact_and_the_glass_is_horizons() {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        const SIZE: (u32, u32) = (256, 128);
        let mut seed = 1u32;
        // Noise with coarse blocks under it, every byte value present.
        let pixels: Vec<u8> = (0..SIZE.0 * SIZE.1)
            .flat_map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let block = (i % SIZE.0 / 32 + i / SIZE.0 / 32) % 2 * 120;
                [(seed >> 24) as u8, (block + (seed >> 16) % 100) as u8, (i % 256) as u8, 255]
            })
            .collect();
        for format in [wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Rgba8Unorm] {
            let mut pv = PluginView::new(&device, &queue, format);
            let (tex, _) = pv.begin(SIZE);
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE.0 * 4), rows_per_image: Some(SIZE.1) };
            queue.write_texture(tex.as_image_copy(), &pixels, layout, tex.size());
            let window = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: tex.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let glass = pv.ensure_glass().unwrap();
            assert!(pv.ensure_glass().is_none(), "kept while the size stays");
            let mut enc = device.create_command_encoder(&Default::default());
            pv.draw_glass(&mut enc);
            pv.to_window(&mut enc, &window.create_view(&Default::default()));
            queue.submit([enc.finish()]);
            assert!(read(&device, &queue, &window) == pixels, "{format:?}: the window gets the frame unchanged");

            let got = read(&device, &queue, glass.texture());
            for c in 0..3 {
                let src: Vec<f32> = pixels.iter().skip(c).step_by(4).map(|v| f32::from(*v)).collect();
                let want = glass_on_cpu(&src, (SIZE.0 as usize, SIZE.1 as usize));
                let worst = want.iter().zip(got.iter().skip(c).step_by(4)).map(|(w, g)| (w - f32::from(*g)).abs()).fold(0.0, f32::max);
                assert!(worst <= 2.0, "{format:?} channel {c}: off by {worst}");
            }
        }
    }

    #[test]
    #[ignore = "needs a GPU; prints the cost of the glass and the window copy"]
    fn cost_at_1440p() {
        let instance = wgpu::Instance::default();
        let options = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() };
        let adapter = pollster::block_on(instance.request_adapter(&options)).unwrap();
        let required_features = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_features, ..Default::default() })).unwrap();
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut pv = PluginView::new(&device, &queue, format);
        pv.begin((2560, 1440));
        pv.ensure_glass();
        let window = PluginView::new(&device, &queue, format).begin((2560, 1440)).1;
        let queries = device.create_query_set(&wgpu::QuerySetDescriptor { label: None, ty: wgpu::QueryType::Timestamp, count: 3 });
        let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 24, usage, mapped_at_creation: false });
        let resolve = buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
        let (mut glass, mut copy) = (Vec::new(), Vec::new());
        for _ in 0..200 {
            let mut enc = device.create_command_encoder(&Default::default());
            enc.write_timestamp(&queries, 0);
            pv.draw_glass(&mut enc);
            enc.write_timestamp(&queries, 1);
            pv.to_window(&mut enc, &window);
            enc.write_timestamp(&queries, 2);
            enc.resolve_query_set(&queries, 0..3, &resolve, 0);
            let read = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
            enc.copy_buffer_to_buffer(&resolve, 0, &read, 0, 24);
            queue.submit([enc.finish()]);
            read.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let t: Vec<u64> = bytemuck::pod_collect_to_vec(&read.slice(..).get_mapped_range().unwrap());
            let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * f64::from(queue.get_timestamp_period()) / 1e6;
            glass.push(ms(t[0], t[1]));
            copy.push(ms(t[1], t[2]));
        }
        for v in [&mut glass, &mut copy] {
            v.sort_by(f64::total_cmp);
        }
        println!("{}: glass {:.3} ms, window copy {:.3} ms (medians)", adapter.get_info().name, glass[100], copy[100]);
    }
}
