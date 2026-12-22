//! Draws the touch buttons (touch.rs) over the finished frame: one instanced quad per circle, icons as distance
//! functions in the shader, no textures or fonts.

use std::sync::Mutex;

const MAX: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Inst {
    center: [f32; 2],
    radius: f32,
    icon: u32,
    flags: u32,
}

struct Gpu {
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    instances: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

static GPU: Mutex<Option<Gpu>> = Mutex::new(None);

const SHADER: &str = r#"
struct U { size: vec2<f32>, pad: vec2<f32> };
@group(0) @binding(0) var<uniform> u: U;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) icon: u32,
    @location(2) @interpolate(flat) flags: u32,
    @location(3) radius: f32,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32, @location(0) center: vec2<f32>, @location(1) radius: f32,
      @location(2) icon: u32, @location(3) flags: u32) -> VOut {
    var corners = array<vec2<f32>, 4>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(1.0, 1.0));
    let c = corners[vi];
    var p = center + c * radius;
    if icon == 255u {
        p = (c * 0.5 + 0.5) * u.size;
    }
    var o: VOut;
    o.pos = vec4(p.x / u.size.x * 2.0 - 1.0, 1.0 - p.y / u.size.y * 2.0, 0.0, 1.0);
    o.local = c;
    o.icon = icon;
    o.flags = flags;
    o.radius = max(radius, 1.0);
    return o;
}

fn seg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}

fn box(p: vec2<f32>, c: vec2<f32>, h: vec2<f32>) -> f32 {
    let d = abs(p - c) - h;
    return length(max(d, vec2(0.0))) + min(max(d.x, d.y), 0.0);
}

// Triangle pointing to -y (up on screen), tip at y = -0.45.
fn tri_up(p: vec2<f32>) -> f32 {
    let q = vec2(abs(p.x), p.y);
    let edge = dot(q - vec2(0.0, -0.45), normalize(vec2(0.75, -0.4)));
    return max(edge, q.y - 0.3);
}

fn rot(p: vec2<f32>, k: u32) -> vec2<f32> {
    switch k {
        case 1u: { return vec2(-p.x, -p.y); }
        case 2u: { return vec2(-p.y, p.x); }
        case 3u: { return vec2(p.y, -p.x); }
        default: { return p; }
    }
}

// Clockwise arrow: a ring open at the upper right, the head at its top end.
fn turn_cw(p: vec2<f32>) -> f32 {
    let ring = max(abs(length(p) - 0.3) - 0.06, -box(p, vec2(0.25, -0.25), vec2(0.22, 0.22)));
    let head = tri_up(rot((p - vec2(0.1, -0.3)) * 2.2, 3u)) / 2.2;
    return min(ring, head);
}

fn seam_dots(p: vec2<f32>) -> f32 {
    return min(length(p - vec2(-0.3, 0.0)), length(p - vec2(0.3, 0.0))) - 0.2;
}

// Seven-segment digit centred at the origin, 0.18 wide and 0.36 high (-y is up on screen).
fn digit(p: vec2<f32>, n: u32) -> f32 {
    var masks = array<u32, 10>(0x3Fu, 0x06u, 0x5Bu, 0x4Fu, 0x66u, 0x6Du, 0x7Du, 0x07u, 0x7Fu, 0x6Fu);
    let m = masks[min(n, 9u)];
    let w = 0.09;
    let h = 0.18;
    var d = 1.0;
    if (m & 1u) != 0u { d = min(d, seg(p, vec2(-w, -h), vec2(w, -h))); }
    if (m & 2u) != 0u { d = min(d, seg(p, vec2(w, -h), vec2(w, 0.0))); }
    if (m & 4u) != 0u { d = min(d, seg(p, vec2(w, 0.0), vec2(w, h))); }
    if (m & 8u) != 0u { d = min(d, seg(p, vec2(-w, h), vec2(w, h))); }
    if (m & 16u) != 0u { d = min(d, seg(p, vec2(-w, 0.0), vec2(-w, h))); }
    if (m & 32u) != 0u { d = min(d, seg(p, vec2(-w, -h), vec2(-w, 0.0))); }
    if (m & 64u) != 0u { d = min(d, seg(p, vec2(-w, 0.0), vec2(w, 0.0))); }
    return d - 0.04;
}

fn two_digits(p: vec2<f32>, a: u32, b: u32) -> f32 {
    return min(digit(p + vec2(0.15, 0.0), a), digit(p - vec2(0.15, 0.0), b));
}

// Distance to the arc of circle (c, r) from angle a0 to a1 (counter-clockwise, a1 - a0 < 2 pi).
fn arc(p: vec2<f32>, c: vec2<f32>, r: f32, a0: f32, a1: f32) -> f32 {
    let q = p - c;
    let rel = atan2(q.y, q.x) - 0.5 * (a0 + a1);
    let wrapped = rel - 6.2831853 * floor((rel + 3.1415927) / 6.2831853);
    if abs(wrapped) <= 0.5 * (a1 - a0) {
        return abs(length(q) - r);
    }
    return min(length(p - c - r * vec2(cos(a0), sin(a0))), length(p - c - r * vec2(cos(a1), sin(a1))));
}

// Lucide "puzzle" (horizon-ui-core's Mods tab, HZ_ICON_PUZZLE), rebuilt from its 24-unit path as an outline: a
// diamond (edges 7.778 from the centre, corners rounded by 2.414), knobs of radius 2.5 on the upper right and lower
// left edges, notches of radius 2.5 in the other two, joined by fillets of radius 1. The path is symmetric to both
// diagonals, so one quadrant of the folded diagonal frame holds every piece. Stroke 2.4 units instead of Lucide's 2,
// as heavy as the other icons here.
fn puzzle(p: vec2<f32>) -> f32 {
    let k = 0.038;
    let q = p / k;
    let f = abs(vec2(q.x - q.y, q.x + q.y)) * 0.70710678;
    let e = 7.7782;
    let c = 5.3642;
    let t = 2.9844;
    var d = seg(f, vec2(e, t), vec2(e, c));
    d = min(d, seg(f, vec2(c, e), vec2(t, e)));
    d = min(d, arc(f, vec2(c, c), 2.414, 0.0, 1.5707963));
    d = min(d, arc(f, vec2(e + 1.0, t), 1.0, 3.1415927, 5.2621));
    d = min(d, arc(f, vec2(10.6066, 0.0), 2.5, 0.0, 2.1205));
    d = min(d, arc(f, vec2(t, e - 1.0), 1.0, 1.5707963, 3.6913));
    d = min(d, arc(f, vec2(0.0, 4.9497), 2.5, -1.5707963, 0.5497));
    return (d - 1.2) * k;
}

// Signed distance of the icon (negative inside), in units of the button radius.
fn icon_d(icon: u32, p: vec2<f32>) -> f32 {
    switch icon {
        case 0u: { return tri_up(p); }
        case 1u: { return tri_up(rot(p, 1u)); }
        case 2u: { return tri_up(rot(p, 2u)); }
        case 3u: { return tri_up(rot(p, 3u)); }
        case 4u: { return min(abs(length(p) - 0.32) - 0.07, length(p) - 0.1); }
        case 5u: { return min(tri_up(rot(p * 1.3 + vec2(0.12, 0.0), 2u)), box(p, vec2(-0.38, 0.0), vec2(0.06, 0.3))); }
        case 6u: { return min(box(p, vec2(-0.17, 0.0), vec2(0.08, 0.32)), box(p, vec2(0.17, 0.0), vec2(0.08, 0.32))); }
        case 7u: { return min(box(p, vec2(0.0), vec2(0.42, 0.07)), box(p, vec2(0.0), vec2(0.07, 0.42))); }
        case 8u: { return min(seg(p, vec2(-0.35, 0.0), vec2(-0.1, 0.28)), seg(p, vec2(-0.1, 0.28), vec2(0.38, -0.3))) - 0.08; }
        case 9u: { return max(abs(length(p) - 0.32) - 0.07, -box(p, vec2(0.25, -0.25), vec2(0.18, 0.18))); }
        // Editor: rotate, delete, undo, test drive (flag).
        case 10u: { return turn_cw(p); }
        case 11u: { return min(seg(p, vec2(-0.3, -0.3), vec2(0.3, 0.3)), seg(p, vec2(-0.3, 0.3), vec2(0.3, -0.3))) - 0.07; }
        case 12u: { return turn_cw(vec2(-p.x, p.y)); }
        case 13u: { return min(seg(p, vec2(-0.25, -0.38), vec2(-0.25, 0.4)) - 0.05, box(p, vec2(0.04, -0.2), vec2(0.27, 0.16))); }
        // Place: a block; raise/lower: a small triangle against a bar.
        case 14u: { return box(p, vec2(0.0), vec2(0.22, 0.22)); }
        case 15u: { return min(tri_up((p - vec2(0.0, 0.1)) * 1.4) / 1.4, box(p, vec2(0.0, -0.32), vec2(0.3, 0.05))); }
        case 16u: { return min(tri_up(rot(p + vec2(0.0, 0.1), 1u) * 1.4) / 1.4, box(p, vec2(0.0, 0.32), vec2(0.3, 0.05))); }
        // Seam setting: gas and brake as two dots, joined by a bridge that is absent (off), thin or thick.
        case 17u: { return seam_dots(p); }
        case 18u: { return min(seam_dots(p), box(p, vec2(0.0), vec2(0.14, 0.05))); }
        case 19u: { return min(seam_dots(p), box(p, vec2(0.0), vec2(0.14, 0.16))); }
        // Frame rate limit: 30, 40, 60, 90, 120, none (infinity sign).
        case 21u: { return two_digits(p * 0.7, 3u, 0u) / 0.7; }
        case 25u: { return two_digits(p * 0.7, 4u, 0u) / 0.7; }
        case 22u: { return two_digits(p * 0.7, 6u, 0u) / 0.7; }
        case 26u: { return two_digits(p * 0.7, 9u, 0u) / 0.7; }
        case 23u: { return min(digit(p + vec2(0.3, 0.0), 1u), two_digits(p - vec2(0.15, 0.0), 2u, 0u)); }
        case 24u: { return min(abs(length(p + vec2(0.16, 0.0)) - 0.14), abs(length(p - vec2(0.16, 0.0)) - 0.14)) - 0.05; }
        // Plugin menu.
        case 27u: { return puzzle(p); }
        default: { return 1.0; }
    }
}

@fragment
fn fs(v: VOut) -> @location(0) vec4<f32> {
    if v.icon == 255u {
        return vec4(0.0, 0.0, 0.0, 0.5);
    }
    if v.icon == 20u {
        // Seam zone hint (edit mode): a rounded rectangle; flags carry angle (bits 8..15, 1/256 turn) and the half
        // length and half width (bits 16..23 and 24..31, 1/255 of the radius).
        let ang = f32((v.flags >> 8u) & 255u) / 256.0 * 6.2831853;
        let hl = f32((v.flags >> 16u) & 255u) / 255.0;
        let hw = f32(v.flags >> 24u) / 255.0;
        let c = cos(ang);
        let s = sin(ang);
        let q = vec2(c * v.local.x + s * v.local.y, -s * v.local.x + c * v.local.y);
        let rr = min(hl, hw) * 0.6;
        let sd = box(q, vec2(0.0), vec2(hl, hw) - vec2(rr)) - rr;
        let a = (1.0 - smoothstep(-1.5 / v.radius, 1.5 / v.radius, sd)) * 0.3;
        return vec4(vec3(1.0, 0.78, 0.2) * a, a);
    }
    let aa = 1.5 / v.radius;
    let d = length(v.local);
    let disc = 1.0 - smoothstep(1.0 - aa, 1.0, d);
    let ring = disc * smoothstep(0.9 - aa, 0.9, d);
    let held = (v.flags & 1u) != 0u;
    let edit = (v.flags & 2u) != 0u;
    let icon = 1.0 - smoothstep(-aa, aa, icon_d(v.icon, v.local));
    var fill = vec4(0.0, 0.0, 0.0, 0.32);
    if held {
        fill = vec4(1.0, 1.0, 1.0, 0.45);
    }
    if edit {
        fill = vec4(0.15, 0.45, 0.9, 0.45);
    }
    let fg = max(ring, icon * disc);
    let a = mix(fill.a * disc, 0.9, fg);
    let rgb = mix(fill.rgb * fill.a * disc, vec3(0.9), fg);
    return vec4(rgb, a);
}
"#;

fn create(device: &wgpu::Device, format: wgpu::TextureFormat) -> Gpu {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("touch-overlay"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let layout_bg = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("touch-overlay"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        }],
    });
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("touch-overlay-u"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let instances = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("touch-overlay-i"),
        size: (MAX * std::mem::size_of::<Inst>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("touch-overlay"),
        layout: &layout_bg,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("touch-overlay"),
        bind_group_layouts: &[Some(&layout_bg)],
        immediate_size: 0,
    });
    let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32, 2 => Uint32, 3 => Uint32];
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("touch-overlay"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Inst>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attrs,
            })],
        },
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    Gpu { format, pipeline, uniform, instances, bind }
}

/// Draws `shapes` (centre px, radius px, icon, flags) onto `view` (the 1x swapchain image).
pub fn render(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    enc: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    size: [u32; 2],
    shapes: &[([f32; 2], f32, u32, u32)],
) {
    if shapes.is_empty() {
        return;
    }
    let mut guard = GPU.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_none_or(|g| g.format != format) {
        *guard = Some(create(device, format));
    }
    let Some(gpu) = guard.as_ref() else { return };
    let inst: Vec<Inst> =
        shapes.iter().take(MAX).map(|&(center, radius, icon, flags)| Inst { center, radius, icon, flags }).collect();
    queue.write_buffer(&gpu.uniform, 0, bytemuck::cast_slice(&[size[0] as f32, size[1] as f32, 0.0, 0.0]));
    queue.write_buffer(&gpu.instances, 0, bytemuck::cast_slice(&inst));
    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("touch-overlay"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&gpu.pipeline);
    pass.set_bind_group(0, &gpu.bind, &[]);
    pass.set_vertex_buffer(0, gpu.instances.slice(..));
    pass.draw(0..4, 0..inst.len() as u32);
}
