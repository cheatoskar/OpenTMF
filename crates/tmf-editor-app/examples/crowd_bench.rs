//! `crowd_bench <replay> <out dir> [--cars 1,10,100] [--at s] [--size WxH] [--frames n] [--view follow|clip|far] [--improved] [--shots tag]
//! [--no-fps] [--panel]`: the MediaTracker with many attempts on the track (`TMF_DATA_DIR`) as ghosts, offscreen: frame rate while the
//! clip plays, time per part of the frame, memory; `--shots`: a picture of the standing clip for each count of cars; `--film n`: n pictures at 30 per second.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tmf_editor_app::{App, Args, Status};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [replay, out, rest @ ..] = args.as_slice() else { return Err("crowd_bench <replay> <out dir> [options]".into()) };
    let value = |name: &str| rest.iter().position(|a| a == name).and_then(|i| rest.get(i + 1)).map(String::as_str);
    let has = |name: &str| rest.iter().any(|a| a == name);
    let counts: Vec<usize> = value("--cars").unwrap_or("1,10,100,300,1000").split(',').map(str::parse).collect::<Result<_, _>>()?;
    let at: f32 = value("--at").unwrap_or("4").parse()?;
    let frames: usize = value("--frames").unwrap_or("240").parse()?;
    let (w, h) = value("--size").unwrap_or("2560x1440").split_once('x').ok_or("--size WxH")?;
    let size = (w.parse()?, h.parse()?);
    let view = value("--view").unwrap_or("follow");
    std::fs::create_dir_all(out)?;

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12 | wgpu::Backends::METAL,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() }))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("crowd_bench"),
        required_features: tmf_render::wanted_features(&adapter),
        required_limits: tmf_render::wanted_limits(&adapter),
        ..Default::default()
    }))?;
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let target = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("crowd_bench"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default());
    let a = Args { replay: Some(replay.into()), size, vsync: false, improved: has("--improved"), script: None, ..Default::default() };
    println!("{} ({:?}), {}x{}, msaa {}, aniso {}, view {view}, from {at} s", adapter.get_info().name, adapter.get_info().backend, size.0, size.1, a.msaa, a.anisotropy);
    let mut app = App::new(a)?;
    app.attach_gpu(device.clone(), queue.clone(), format, size, Some(&adapter));
    // At most two frames ahead of the graphics card, like a swap chain.
    let mut ahead = VecDeque::new();
    let mut parts = [0.0f64; 3];
    let mut draw = |app: &mut App, limit: usize, parts: &mut [f64; 3]| -> Result<(), Box<dyn std::error::Error>> {
        let t = Instant::now();
        if app.frame() == Status::Exit {
            return Err("the editor ended".into());
        }
        let framed = t.elapsed();
        let mut enc = device.create_command_encoder(&Default::default());
        app.draw(&mut enc, &target);
        let drawn = t.elapsed();
        ahead.push_back(queue.submit([enc.finish()]));
        let submitted = t.elapsed();
        while ahead.len() > limit {
            let _ = device.poll(wgpu::PollType::Wait { submission_index: ahead.pop_front().flatten(), timeout: None });
        }
        for (p, d) in parts.iter_mut().zip([framed, drawn - framed, submitted - drawn]) {
            *p += d.as_secs_f64() * 1e3;
        }
        Ok(())
    };
    let start = Instant::now();
    while !(app.scene_ready() && app.replay.as_ref().is_some_and(|r| r.ghost.is_some())) {
        draw(&mut app, 0, &mut parts)?;
        if start.elapsed() > Duration::from_secs(180) {
            return Err("the scene is not ready".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // Until the track stands in its lightmap; before that its blocks are drawn one by one.
    let lit = Instant::now();
    while app.dynamic_objects().0.len() > 200 && lit.elapsed() < Duration::from_secs(30) {
        draw(&mut app, 0, &mut parts)?;
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("scene after {:.1} s", start.elapsed().as_secs_f64());
    println!("| cars | FPS | ms | p99 | frame | draw | submit | objects | GPU main | cars | glass | draws | RAM MB | VRAM MB |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for (i, &n) in counts.iter().enumerate() {
        let rm = app.replay.as_mut().ok_or("no replay")?;
        if i > 0 {
            rm.undo();
        }
        rm.import_tries_now(n.saturating_sub(1));
        rm.preview_camera = view == "clip";
        rm.follow_car = true;
        rm.playing = false;
        rm.fullscreen = !has("--panel");
        rm.t = at;
        app.cam.pitch = 0.35;
        app.cam.yaw = 2.6;
        app.cam.distance = if view == "far" { 220.0 } else { 45.0 };
        for _ in 0..8 {
            draw(&mut app, 0, &mut parts)?;
        }
        app.cam.distance = if view == "far" { 220.0 } else { 45.0 };
        if let Some(r) = app.renderer() {
            r.wait_for_textures(Duration::from_secs(60));
        }
        if let Some(tag) = value("--shots") {
            // Clouds and other moving scenery stand still.
            if let Some(r) = app.renderer() {
                r.set_time(Some(100.0));
            }
            let p = std::path::Path::new(out).join(format!("{tag}-{view}-{at}-{n}.png"));
            app.screenshot(&p)?;
            println!("picture {}", p.display());
        }
        if let Some(n) = value("--film") {
            let begin = Instant::now();
            let count: usize = n.parse()?;
            for k in 0..count {
                app.replay.as_mut().ok_or("no replay")?.t = at + k as f32 / 30.0;
                draw(&mut app, 0, &mut parts)?;
                app.screenshot(&std::path::Path::new(out).join(format!("film-{k:04}.jpg")))?;
            }
            println!("film: {count} pictures in {:.1} s", begin.elapsed().as_secs_f64());
        }
        if has("--no-fps") {
            continue;
        }
        let t = Instant::now();
        let mut objects = 0;
        for _ in 0..5 {
            objects = std::hint::black_box(app.dynamic_objects()).0.len();
        }
        let objects_ms = t.elapsed().as_secs_f64() * 200.0;
        if let Some(r) = app.renderer() {
            r.set_gpu_timing(true);
        }
        app.replay.as_mut().ok_or("no replay")?.playing = true;
        for _ in 0..10 {
            draw(&mut app, 2, &mut parts)?;
        }
        if let Some(r) = app.renderer() {
            r.take_gpu_timings();
        }
        parts = [0.0; 3];
        let (t, mut each) = (Instant::now(), Vec::new());
        while each.len() < 10 || each.len() < frames && t.elapsed() < Duration::from_secs(6) {
            let one = Instant::now();
            draw(&mut app, 2, &mut parts)?;
            each.push(one.elapsed().as_secs_f64() * 1e3);
        }
        let ms = t.elapsed().as_secs_f64() * 1e3 / each.len() as f64;
        each.sort_by(f64::total_cmp);
        let [frame, drawn, submit] = parts.map(|p| p / each.len() as f64);
        let r = app.renderer().ok_or("no renderer")?;
        let g = r.take_gpu_timings().unwrap_or_default();
        let draws = r.stats.draw_calls;
        r.set_gpu_timing(false);
        let vram = device.generate_allocator_report().map_or(0, |r| r.total_allocated_bytes) >> 20;
        println!(
            "| {n} | {:.0} | {ms:.2} | {:.2} | {frame:.2} | {drawn:.2} | {submit:.2} | {objects_ms:.2} ({objects}) | {:.2} | {:.2} | {:.2} | {draws} | {} | {vram} |",
            1e3 / ms,
            each[(each.len() * 99 / 100).min(each.len() - 1)],
            g.total_ms,
            g.dynamic_ms,
            g.transparent_ms,
            ram_mb()
        );
    }
    std::process::exit(0)
}

/// Memory of this process.
fn ram_mb() -> u64 {
    let pid = std::process::id();
    let out = std::process::Command::new("tasklist").args(["/fi", &format!("PID eq {pid}"), "/fo", "csv", "/nh"]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let digits: String = text.trim().rsplit("\",\"").next().unwrap_or("").chars().filter(char::is_ascii_digit).collect();
    digits.parse::<u64>().unwrap_or(0) >> 10
}
