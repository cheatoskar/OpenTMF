//! Videos of the replay editor's clip on a real graphics card, without a window. Need the game packs and the test replay
//! (`TMF_C15_REPLAY`, else `testdata`). `cargo test -p tmf-editor-app --test film -- --ignored --nocapture --test-threads=1`

#![cfg(feature = "fv")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tmf_editor_app::{App, Args, Status};
use tmf_gbx::mediatracker::Block;
use tmf_media::edit::BlockKind;
use tmf_video::{VideoParams, VideoPrefs};

const SIZE: (u32, u32) = (640, 360);

struct Host {
    app: App,
    device: wgpu::Device,
    queue: wgpu::Queue,
    view: wgpu::TextureView,
}

impl Host {
    fn new() -> Host {
        Host::with(SIZE, None)
    }

    fn with(size: (u32, u32), script: Option<PathBuf>) -> Host {
        let replay = std::env::var_os("TMF_C15_REPLAY").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx"));
        assert!(replay.is_file(), "test replay missing");
        Host::of(replay, size, script)
    }

    fn of(replay: PathBuf, size: (u32, u32), script: Option<PathBuf>) -> Host {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12 | wgpu::Backends::METAL, ..wgpu::InstanceDescriptor::new_without_display_handle() });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("film"),
            required_features: tmf_render::wanted_features(&adapter),
            required_limits: tmf_render::wanted_limits(&adapter),
            ..Default::default()
        }))
        .unwrap();
        println!("{}", adapter.get_info().name);
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("film"),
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
        let mut app = App::new(Args { replay: Some(replay), script, size, vsync: false, ..Default::default() }).unwrap();
        app.attach_gpu(device.clone(), queue.clone(), format, size, Some(&adapter));
        Host { app, device, queue, view }
    }

    fn frame(&mut self) {
        assert_eq!(self.app.frame(), Status::Running);
        self.draw();
    }

    fn draw(&mut self) {
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.app.draw(&mut enc, &self.view);
        self.queue.submit([enc.finish()]);
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }

    fn start(&mut self, params: VideoParams, out: &Path, range: (f32, f32)) {
        self.app.shoot_video(params, &VideoPrefs::default(), Some(out.into()), Some(range)).unwrap();
    }

    fn film(&mut self, params: VideoParams, out: &Path, range: (f32, f32)) -> tmf_video::ExportReport {
        self.start(params, out, range);
        let t = Instant::now();
        while self.app.filming() {
            self.frame();
            assert!(t.elapsed() < Duration::from_secs(1800), "the video does not end");
        }
        self.app.take_film_result().unwrap().unwrap()
    }

    /// The preview over the whole window, standing at `t`.
    fn preview(&mut self, t: f32, file: &Path) -> image::RgbImage {
        let rm = self.app.replay.as_mut().unwrap();
        rm.start_preview();
        rm.playing = false;
        rm.t = t;
        self.app.renderer().unwrap().set_time(Some(f64::from(t)));
        self.frame();
        self.app.screenshot(file).unwrap();
        let rm = self.app.replay.as_mut().unwrap();
        (rm.fullscreen, rm.stand_in) = (false, None);
        self.app.renderer().unwrap().set_time(None);
        image::open(file).unwrap().to_rgb8()
    }

    /// `n` more cars on the line of the run, spread over the three seconds ahead of it, no two at the same place.
    fn crowd(&mut self, n: usize) {
        let rm = self.app.replay.as_mut().unwrap();
        let file = rm.source.clone();
        for _ in 0..n {
            rm.import_ghosts(&file).unwrap();
            let k = rm.clip.tracks.len();
            if let Some(Block::Ghost { offset, .. }) = rm.clip.tracks.last_mut().and_then(|t| t.blocks.first_mut()) {
                *offset = 3.0 * (k as f32 * 0.618_034).fract();
            }
        }
    }
}

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tmf-film-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn picture(dir: &Path, i: usize) -> image::RgbImage {
    image::open(dir.join(format!("frame_{:06}.png", i + 1))).unwrap().to_rgb8()
}

fn small(fps: u32) -> VideoParams {
    VideoParams { width: SIZE.0, height: SIZE.1, fps, ..Default::default() }
}

/// Largest difference of a channel, and the share of channels that differ by more than 2.
fn difference(a: &image::RgbImage, b: &image::RgbImage) -> (u8, f64) {
    assert_eq!(a.dimensions(), b.dimensions());
    let d = a.as_raw().iter().zip(b.as_raw()).map(|(a, b)| a.abs_diff(*b));
    (d.clone().max().unwrap_or(0), d.filter(|d| *d > 2).count() as f64 / a.as_raw().len() as f64)
}

#[test]
#[ignore = "needs the packs, the test replay and a graphics card"]
fn a_video_shows_what_the_preview_shows() {
    let mut h = Host::new();
    let rm = h.app.replay.as_mut().unwrap();
    rm.t = 1.0;
    rm.add_track_of(BlockKind::Text, "Text");
    rm.add_track_of(BlockKind::Fade, "Fade");
    let before = rm.t;
    let (one, two) = (folder("one"), folder("two"));
    let r = h.film(small(4), &one, (0.5, 3.0));
    println!("{} pictures in {:.1} s", r.frames, r.elapsed.as_secs_f64());
    assert_eq!(r.frames, 10);
    assert_eq!(h.app.replay.as_ref().unwrap().t, before, "the playhead is where it was");
    h.film(small(4), &two, (0.5, 3.0));
    let shot = folder("preview").with_extension("png");
    let mut last = None;
    for i in 0..10 {
        let (a, b) = (picture(&one, i), picture(&two, i));
        assert!(a == b, "picture {i} of the second run differs: {:?}", difference(&a, &b));
        let (max, share) = difference(&a, &h.preview(0.5 + i as f32 / 4.0, &shot));
        println!("picture {i}: up to {max} apart, {:.4} % by more than 2", share * 100.0);
        assert!(share < 0.0005, "picture {i} is not the preview's");
        assert!(last.replace(a.clone()) != Some(a), "picture {i} is the one before");
    }
    for d in [one, two] {
        let _ = std::fs::remove_dir_all(d);
    }
    let _ = std::fs::remove_file(shot);

    // Aborted halfway: nothing stays, neither of the pictures nor of a file.
    let mut outs = vec![folder("aborted")];
    if tmf_video::FfmpegInfo::locate(None).is_ok() {
        outs.push(folder("aborted").with_extension("mp4"));
    } else {
        println!("no ffmpeg: only pictures");
    }
    for out in outs {
        h.start(VideoParams { audio: true, ..small(60) }, &out, (0.0, 40.0));
        while h.app.replay.as_ref().unwrap().filming.unwrap() <= 0.0 {
            h.frame();
        }
        assert!(out.exists());
        h.app.abort_video();
        assert!(!h.app.filming() && h.app.take_film_result().unwrap().is_err());
        assert!(!out.exists(), "{} is left over", out.display());
        h.frame();
    }
}

/// One replay of game version 0.1.9 (`TMr.6`) per environment, with its sound. The pictures stay in `<target>/tmp/old`.
#[test]
#[ignore = "needs the packs, the campaign replays and a graphics card"]
fn replays_of_older_game_versions_are_filmed() {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let mut all: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        all.sort();
        for p in all {
            if p.is_dir() {
                walk(&p, out);
            } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx") {
                out.push(p);
            }
        }
    }
    let kept = Path::new(env!("CARGO_TARGET_TMPDIR")).join("old");
    let _ = std::fs::remove_dir_all(&kept);
    std::fs::create_dir_all(&kept).unwrap();
    let mut files = Vec::new();
    walk(&tmf_paths::game_dir_of(&tmf_paths::find_packs(None).expect("packs")).join("GameData/Tracks"), &mut files);
    let mut seen = std::collections::BTreeSet::new();
    for f in files {
        let file = tmf_replay::ReplayFile::read_path(&f).unwrap();
        if file.body_chunk_ids.last() != Some(&0x0309_3004) {
            continue;
        }
        let env = file.info.as_ref().unwrap().map.collection.as_str().to_string();
        if !seen.insert(env.clone()) {
            continue;
        }
        let mut h = Host::of(f.clone(), SIZE, None);
        let out = folder(&format!("old-{env}"));
        let r = h.film(VideoParams { audio: true, ..small(4) }, &out, (3.0, 5.0));
        let pictures: Vec<_> = (0..r.frames as usize).map(|i| picture(&out, i)).collect();
        assert_eq!(pictures.len(), 8);
        assert!(pictures.windows(2).all(|w| w[0] != w[1]), "{env}: the run stands still");
        let wav = std::fs::read(out.join("audio.wav")).unwrap();
        assert!(wav[44..].iter().any(|b| *b != 0), "{env}: silent");
        println!("{env}: {} with {} ghosts, {} blocks, {}", f.file_name().unwrap().to_string_lossy(), file.ghost_count(), h.app.state.map.blocks().len(), h.app.replay.as_ref().unwrap().load_note);
        pictures[0].save(kept.join(format!("{env}.png"))).unwrap();
        let _ = std::fs::remove_dir_all(out);
    }
    assert!(seen.len() >= 3, "{seen:?}");
}

/// A block the game has no model for stays missing in the picture; the video does not wait for it.
#[test]
#[ignore = "needs the packs, the test replay and a graphics card"]
fn a_block_without_a_model_does_not_hold_up_the_video() {
    let mut h = Host::new();
    let block = tmf_editor::Block::new("NoSuchBlock", [3, 9, 3], tmf_editor::Dir::from_u8(0), 0);
    h.app.state.map.challenge.blocks.push(block);
    h.app.state.revision += 1;
    let out = folder("no-model");
    let r = h.film(small(4), &out, (3.0, 4.0));
    assert_eq!((r.frames, h.app.scene_ready()), (4, true));
    let _ = std::fs::remove_dir_all(out);
}

#[test]
#[ignore = "needs the packs, the test replay and a graphics card"]
fn three_hundred_cars_give_the_same_pictures_twice() {
    let mut h = Host::new();
    let alone = folder("alone");
    h.film(small(2), &alone, (5.0, 7.0));
    h.crowd(299);
    let (one, two) = (folder("crowd1"), folder("crowd2"));
    let r = h.film(small(2), &one, (5.0, 7.0));
    println!("300 cars: {} pictures in {:.1} s", r.frames, r.elapsed.as_secs_f64());
    h.film(small(2), &two, (5.0, 7.0));
    for i in 0..4 {
        assert!(picture(&one, i) == picture(&two, i), "picture {i} differs");
        assert!(picture(&one, i) != picture(&alone, i), "299 more cars are to be seen in picture {i}");
    }
    h.crowd(700);
    let many = folder("crowd3");
    let r = h.film(small(2), &many, (5.0, 7.0));
    println!("1000 cars: {} pictures in {:.1} s", r.frames, r.elapsed.as_secs_f64());
    // To be looked at.
    let kept = Path::new(env!("CARGO_TARGET_TMPDIR")).join("crowd");
    std::fs::create_dir_all(&kept).unwrap();
    for (d, n) in [(&alone, 1), (&one, 300), (&many, 1000)] {
        picture(d, 0).save(kept.join(format!("{n}-cars.png"))).unwrap();
    }
    assert!(picture(&many, 0) != picture(&one, 0), "700 more cars are to be seen");
    for d in [alone, one, two, many] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// Names, dialog, wait message and end message, to be looked at next to the references: PNG files in `<target>/tmp/film`.
#[test]
#[ignore = "needs the packs, the test replay and a graphics card"]
fn what_the_buttons_show() {
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("film");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let script = out.join("script.txt");
    let lines = "wait-ghost
wait-scene 300
replay-time 5
frames 5
shot names.png
mt-click ButtonDisplayPlayerNames
frames 5
shot no-names.png
mt-click ButtonShootVideo
frames 5
shot dialog.png
mt-set EntryResX 641
mt-set EntryFps 60
frames 3
mt-click ButtonShootAudio
frames 5
shot dialog-changed.png
mt-click ButtonCancel
frames 5
replay-film video 5 15 640 360 60
frames 15
shot wait.png
wait-film
frames 3
shot message.png
mt-click ButtonOk
frames 3
replay-film aborted 5 40 640 360 60
frames 15
mt-click ButtonAbort
frames 3
shot aborted.png
quit";
    let dir = out.display().to_string().replace('\\', "/");
    assert!(!dir.contains(' '), "scripts split at spaces");
    std::fs::write(&script, lines.replace("shot ", &format!("shot {dir}/")).replace("replay-film ", &format!("replay-film {dir}/"))).unwrap();
    let mut h = Host::with((1280, 720), Some(script));
    let t = Instant::now();
    while h.app.frame() != Status::Exit {
        h.draw();
        assert!(t.elapsed() < Duration::from_secs(900), "the script does not end");
    }
    assert_eq!(h.app.exit_code, 0, "a command failed");
    assert_eq!(std::fs::read_dir(out.join("video")).unwrap().count(), 600);
    assert!(!out.join("aborted").exists());
}

/// Videos of 10 s, 1080p60, with `TMF_FILM_CARS` (1,100,1000) cars in `TMF_FILM_OUT` (`<target>/tmp/videos`); how long each
/// takes.
#[test]
#[ignore = "a measurement"]
fn how_long_a_video_takes() {
    let out = std::env::var_os("TMF_FILM_OUT").map_or_else(|| Path::new(env!("CARGO_TARGET_TMPDIR")).join("videos"), PathBuf::from);
    std::fs::create_dir_all(&out).unwrap();
    let mut h = Host::new();
    let mut cars = 1;
    for n in std::env::var("TMF_FILM_CARS").unwrap_or_else(|_| "1,100,1000".into()).split(',').map(|n| n.parse::<usize>().unwrap()) {
        h.crowd(n - cars);
        cars = n;
        let p = VideoParams { width: 1920, height: 1080, fps: 60, audio: true, ..Default::default() };
        let r = h.film(p, &out.join(format!("{n}-cars.mp4")), (5.0, 15.0));
        println!("{n} cars: {} pictures in {:.1} s, {} MB", r.frames, r.elapsed.as_secs_f64(), r.bytes >> 20);
    }
}
