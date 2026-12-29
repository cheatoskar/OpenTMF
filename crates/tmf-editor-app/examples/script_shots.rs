//! `script_shots <script> <out dir> [mood] [--open <map>] [--replay <replay>] [--opentmf] [--size WxH] [--open-ground N]`: runs an editor script
//! offscreen, on machines without a desktop.
//! The script's pictures land in the output folder.

use std::time::Instant;

use tmf_editor_app::{App, Args, Status};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [script, out, rest @ ..] = args.as_slice() else { return Err("script_shots <script> <out dir> [mood] [--open <map>]".into()) };
    let value = |name: &str| rest.iter().position(|a| a == name).and_then(|i| rest.get(i + 1));
    let open = value("--open").map(Into::into);
    let size = value("--size").and_then(|s| s.split_once('x')).map_or(Ok((1600, 900)), |(w, h)| w.parse().and_then(|w| Ok((w, h.parse()?))))?;
    let mood = rest.first().filter(|m| !m.starts_with("--")).cloned().unwrap_or_else(|| "Day".into());
    let mut a = Args { script: Some(std::fs::canonicalize(script)?), size, ..Default::default() };
    if rest.iter().any(|r| r == "--opentmf") {
        a.objects = tmf_editor_app::placing::Tools::ALL;
    }
    a.open_ground = value("--open-ground").map(|v| tmf_editor_app::open_ground(v)).transpose()?;
    a.replay = value("--replay").map(Into::into);
    if a.replay.is_some() {
    } else if open.is_some() {
        a.open = open;
    } else {
        a.new_env = tmf_editor_app::environment_id("Stadium");
        a.decoration = Some(mood);
    }
    std::fs::create_dir_all(out)?;
    std::env::set_current_dir(out)?;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12 | wgpu::Backends::METAL,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("script_shots"),
        required_features: tmf_render::wanted_features(&adapter),
        required_limits: tmf_render::wanted_limits(&adapter),
        ..Default::default()
    }))?;
    println!("GPU: {}", adapter.get_info().name);
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("script_shots"),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = target.create_view(&Default::default());
    let mut app = App::new(a)?;
    app.attach_gpu(device.clone(), queue.clone(), format, size, Some(&adapter));
    let t = Instant::now();
    while app.frame() != Status::Exit {
        let mut enc = device.create_command_encoder(&Default::default());
        app.draw(&mut enc, &view);
        queue.submit([enc.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        if t.elapsed().as_secs() > 900 {
            return Err("script does not end".into());
        }
    }
    std::process::exit(app.exit_code)
}
