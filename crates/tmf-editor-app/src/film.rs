//! A video or a picture of the replay editor's clip (analysis of the original executable): the pictures come
//! from this editor's own scene with the clip at the time of each, so they are what the preview shows; `tmf-video` writes
//! them. A few pictures are made per frame of the window, which keeps answering.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use glam::Vec3;
use tmf_render::video::VideoTarget;
use tmf_render::{Camera, DynamicObject, MediaFx};
use tmf_video::{ConvertSpec, Export, ExportReport, ExportSettings, FrameBuffer, FrameFormat, FrameSource, SubFrame, VideoError, VideoParams, VideoPrefs};

use crate::App;
use crate::gfx::Gfx;
use crate::replay::{ReplayMode, paint_overlays};

/// Pictures are made for this long before the window is drawn again.
const SLICE: Duration = Duration::from_millis(100);

/// What the MediaTracker's buttons ask for.
pub(crate) enum Order {
    Video(VideoParams, VideoPrefs),
    Picture,
    Abort,
}

type Sound = (tmf_audio::Volumes, Option<PathBuf>);

pub(crate) struct Film {
    stage: Stage,
    settings: ExportSettings,
    /// Volumes and horn, with the sound wanted.
    sound: Option<Sound>,
    stop: Arc<AtomicBool>,
    target: VideoTarget,
    layer: Option<Layer>,
    /// Playhead and "look through the clip's camera" of before.
    before: (f32, bool),
}

enum Stage {
    /// For the track, its shadows and the run.
    Waiting,
    Opening(JoinHandle<tmf_video::Result<Export>>),
    Shooting(Box<Export>),
    Closing(JoinHandle<tmf_video::Result<ExportReport>>),
    Over,
}

impl Drop for Film {
    /// Nothing half written stays, even when the program ends right after: what still opens is waited for and thrown away.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        match std::mem::replace(&mut self.stage, Stage::Over) {
            Stage::Opening(j) => drop(j.join()),
            Stage::Closing(j) => drop(j.join()),
            Stage::Shooting(e) => e.abort(),
            Stage::Waiting | Stage::Over => {}
        }
    }
}

fn joined<T>(j: JoinHandle<tmf_video::Result<T>>) -> tmf_video::Result<T> {
    j.join().unwrap_or_else(|_| Err(VideoError::Source("the export's thread ended".into())))
}

/// `Video01`, `Video02`, ... as the original numbers its files; `ext` empty: a folder of pictures.
fn free_name(dir: &std::path::Path, ext: &str) -> PathBuf {
    let taken = |n: u32| ["", ".mp4"].iter().any(|e| dir.join(format!("Video{n:02}{e}")).exists());
    let n = (1..).find(|n| !taken(*n)).unwrap_or(1);
    dir.join(format!("Video{n:02}{ext}"))
}

/// Texts and fade of the clip over a picture.
struct Layer {
    ctx: egui::Context,
    painter: tmf_ui::Painter,
    size: (u32, u32),
    ppp: f32,
}

impl Layer {
    fn new(g: &Gfx, size: (u32, u32)) -> Layer {
        let (device, queue, format) = g.device();
        Layer { ctx: egui::Context::default(), painter: tmf_ui::Painter::new(device, queue, format), size, ppp: crate::ui::points(size.1) }
    }

    fn lay(&mut self, rm: &ReplayMode) {
        let (w, h) = self.size;
        self.ctx.set_pixels_per_point(self.ppp);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32 / self.ppp, h as f32 / self.ppp))),
            max_texture_side: Some(8192),
            ..Default::default()
        };
        let mut full = self.ctx.run_ui(raw, |ui| paint_overlays(ui, rm, ui.max_rect()));
        self.painter.apply_textures(&full.textures_delta);
        full.textures_delta.clear();
        let jobs = self.ctx.tessellate(full.shapes, full.pixels_per_point);
        self.painter.prepare(&jobs, [w, h], self.ppp);
    }

    fn draw(&self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        crate::ui::draw_over(&self.painter, enc, view);
    }
}

struct Shot<'a> {
    app: &'a mut App,
    target: &'a mut VideoTarget,
    layer: &'a mut Layer,
}

impl Shot<'_> {
    fn moment(&mut self, t: f64) -> (Camera, Vec<DynamicObject>) {
        let shown = self.app.moment(t as f32, self.layer.size);
        if let Some(rm) = &self.app.replay {
            self.layer.lay(rm);
        }
        shown
    }
}

fn no_graphics() -> VideoError {
    VideoError::Source("no graphics".into())
}

impl FrameSource for Shot<'_> {
    fn format(&self) -> FrameFormat {
        self.app.gfx.as_ref().map_or(FrameFormat { pixel: tmf_video::PixelFormat::Rgba8, encoding: tmf_video::Encoding::Srgb }, |g| VideoTarget::format(&g.scene))
    }

    fn prepare(&mut self, width: u32, height: u32) -> tmf_video::Result<()> {
        // The textures of the first picture are asked for before the wait.
        let _ = self.moment(f64::from(self.app.replay.as_ref().map_or(0.0, |r| r.span().0)));
        let g = self.app.gfx.as_mut().ok_or_else(no_graphics)?;
        self.target.prepare(&mut g.scene, width, height)
    }

    fn begin_converted(&mut self, spec: &ConvertSpec) -> tmf_video::Result<bool> {
        let g = self.app.gfx.as_ref().ok_or_else(no_graphics)?;
        self.target.begin_converted(&g.scene, spec)
    }

    fn submit_frame(&mut self, frame: u64, subs: &[SubFrame]) -> tmf_video::Result<()> {
        for (k, sub) in subs.iter().enumerate() {
            let shown = self.moment(sub.time_s);
            let g = self.app.gfx.as_mut().ok_or_else(no_graphics)?;
            let layer = &*self.layer;
            self.target.submit(&mut g.scene, frame, (k, subs.len()), sub, shown, Some(&mut |enc, view| layer.draw(enc, view)))?;
        }
        Ok(())
    }

    fn frames_in_flight(&self) -> usize {
        self.target.frames_in_flight()
    }

    fn receive_frame(&mut self, out: &mut [u8]) -> tmf_video::Result<u64> {
        let g = self.app.gfx.as_ref().ok_or_else(no_graphics)?;
        self.target.receive(&g.scene, out)
    }

    fn render(&mut self, sub: &SubFrame, out: &mut FrameBuffer) -> tmf_video::Result<()> {
        let shown = self.moment(sub.time_s);
        let g = self.app.gfx.as_mut().ok_or_else(no_graphics)?;
        let layer = &*self.layer;
        self.target.read(&mut g.scene, sub, shown, Some(&mut |enc, view| layer.draw(enc, view)), out)
    }
}

/// The run of a replay. As in the replay menu, one of another physics version is taken from its recorded samples.
#[cfg(feature = "fv")]
fn run_of(packs: &std::path::Path, replay: &std::path::Path) -> Result<Box<dyn tmf_scene::Simulation>, String> {
    use tmf_replay::legacy;
    let dir = crate::preview::work_dir();
    let file = tmf_replay::ReplayFile::read_path(replay).map_err(|e| e.to_string())?;
    if legacy::recorded_only(&file) {
        let track = legacy::write_challenge(&file, &dir).map_err(|e| e.to_string())?;
        let run = tmf_replay::recorded::RecordedRun::open(packs, &track, &file);
        let _ = std::fs::remove_file(track);
        return Ok(Box::new(run.map_err(|e| e.to_string())?));
    }
    let rewritten = legacy::write_fv_compatible(replay, &dir).ok().flatten();
    let sim = tmf_physics::ForeverSimulation::open(packs, rewritten.as_deref().unwrap_or(replay), tmf_scene::Mode::Replay);
    if let Some(p) = rewritten {
        let _ = std::fs::remove_file(p);
    }
    Ok(Box::new(sim.map_err(|e| e.to_string())?))
}

/// The sound of the clip: the replayed run as in the replay menu's video, with the clip's sounds and volumes.
#[cfg(feature = "fv")]
fn sound_of(packs: &std::path::Path, replay: &std::path::Path, clip: &tmf_gbx::mediatracker::Clip, sound: Sound, range: (f64, f64), stop: &AtomicBool) -> Result<tmf_video::AudioTrack, String> {
    let mut ticks = Vec::new();
    let mut sim = run_of(packs, replay)?;
    while !stop.load(Ordering::Relaxed) {
        let s = sim.step(1).map_err(|e| e.to_string())?;
        let over = s.race_completed || ticks.len() as f64 * 0.01 > range.0 + range.1;
        ticks.push(tmf_render::video_audio::AudioTick::new(s, sim.wheel_ground(), sim.wheel_slip(), sim.turbo_type()));
        if over {
            break;
        }
    }
    let (volumes, horn) = sound;
    let plan = tmf_render::video_audio::AudioPlan {
        ticks: &ticks,
        packs,
        replay,
        skin: None,
        horn: horn.and_then(|h| std::fs::read(h).ok()),
        volumes,
        music: true,
        clip: Some(clip),
        weather: None,
    };
    tmf_render::video_audio::mix(&plan, range.0, range.1)
}

#[cfg(not(feature = "fv"))]
fn sound_of(_: &std::path::Path, _: &std::path::Path, _: &tmf_gbx::mediatracker::Clip, _: Sound, _: (f64, f64), _: &AtomicBool) -> Result<tmf_video::AudioTrack, String> {
    Err("the sound of a video needs the physics".into())
}

impl App {
    /// The scene of the clip at `t` for a picture of `size`: camera and objects; effects and image overlays are set on the
    /// renderer.
    fn moment(&mut self, t: f32, size: (u32, u32)) -> (Camera, Vec<DynamicObject>) {
        if let Some(rm) = self.replay.as_mut() {
            rm.t = t;
        }
        self.follow_car();
        let fx = self.media_fx();
        let cam = self.camera_in(size.0 as f32 / size.1.max(1) as f32);
        let (objects, roles) = self.objects_for(&cam, true);
        if let Some(g) = self.gfx.as_mut() {
            g.scene.set_viewport(None);
            g.scene.set_media_fx(fx);
            g.scene.set_shadow_roles(Some(roles));
        }
        (cam, objects)
    }

    /// Starts a video of the clip, or of `range` (seconds) of it. `output`: an `.mp4` or a folder; else the next free
    /// `VideoNN` in our video folder.
    pub fn shoot_video(&mut self, params: VideoParams, prefs: &VideoPrefs, output: Option<PathBuf>, range: Option<(f32, f32)>) -> Result<(), String> {
        if self.film.is_some() {
            return Err("a video is being made".into());
        }
        let rm = self.replay.as_mut().ok_or("no replay")?;
        let output = match output {
            Some(p) => p,
            None => {
                let dir = tmf_paths::video_dir().ok_or("no folder for videos")?;
                std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", crate::state::log_path(&dir)))?;
                // Without ffmpeg: a folder of PNG files and audio.wav.
                free_name(&dir, if tmf_video::FfmpegInfo::locate(None).is_ok() { ".mp4" } else { "" })
            }
        };
        let (from, to) = range.unwrap_or_else(|| rm.span());
        let settings = params.settings(prefs, output, f64::from(from), f64::from(to - from));
        let before = (rm.t, rm.preview_camera);
        rm.look_through_clip();
        rm.playing = false;
        rm.filming = Some(0.0);
        self.film_result = None;
        self.film = Some(Film {
            stage: Stage::Waiting,
            settings,
            sound: params.audio.then(|| (self.args.volumes, self.args.horn.clone())),
            stop: Default::default(),
            target: VideoTarget::default(),
            layer: None,
            before,
        });
        Ok(())
    }

    pub fn filming(&self) -> bool {
        self.film.is_some()
    }

    /// How the last video ended, once.
    pub fn take_film_result(&mut self) -> Option<Result<ExportReport, String>> {
        self.film_result.take()
    }

    pub fn abort_video(&mut self) {
        if let Some(f) = self.film.take() {
            self.end_film(f, Err(VideoError::Cancelled));
        }
    }

    /// Once per frame, after the interface: takes its orders and makes the next pictures.
    pub(crate) fn film_frame(&mut self) {
        match self.replay.as_mut().and_then(|r| r.order.take()) {
            Some(Order::Video(params, prefs)) => {
                if let Err(e) = self.shoot_video(params, &prefs, None, None) {
                    self.film_failed(&e);
                }
            }
            Some(Order::Picture) => match self.shoot_picture() {
                Ok(p) => println!("picture {}", crate::state::log_path(&p)),
                Err(e) => eprintln!("picture: {e}"),
            },
            Some(Order::Abort) => self.abort_video(),
            None => {}
        }
        let Some(mut film) = self.film.take() else { return };
        match self.advance(&mut film) {
            Ok(None) => self.film = Some(film),
            Ok(Some(report)) => self.end_film(film, Ok(report)),
            Err(e) => self.end_film(film, Err(e)),
        }
    }

    fn film_ready(&self) -> bool {
        let Some(g) = self.gfx.as_ref() else { return false };
        let run = self.replay.as_ref().is_some_and(|r| !r.loading() && !r.reading_attempts());
        let car = g.helpers.car.is_some() || self.sim_error.is_some() || cfg!(not(feature = "fv"));
        run && car && self.scene_ready() && !self.shadows_wanted && self.shadows.is_none() && !g.scene.look_pending()
    }

    fn advance(&mut self, film: &mut Film) -> tmf_video::Result<Option<ExportReport>> {
        film.stage = match std::mem::replace(&mut film.stage, Stage::Over) {
            Stage::Waiting if self.film_ready() => {
                let g = self.gfx.as_mut().ok_or_else(no_graphics)?;
                g.hold = true;
                film.layer = Some(Layer::new(g, (film.settings.width, film.settings.height)));
                Stage::Opening(self.open_export(film)?)
            }
            Stage::Opening(j) if j.is_finished() => Stage::Shooting(Box::new(joined(j)?)),
            Stage::Shooting(mut export) => {
                let began = Instant::now();
                loop {
                    let layer = film.layer.as_mut().ok_or_else(no_graphics)?;
                    if !export.step(&mut Shot { app: self, target: &mut film.target, layer })? {
                        break Stage::Closing(std::thread::spawn(move || export.finish()));
                    }
                    if began.elapsed() >= SLICE {
                        let p = export.progress();
                        if let Some(rm) = self.replay.as_mut() {
                            rm.filming = Some(p.frame as f32 / p.total_frames.max(1) as f32);
                        }
                        break Stage::Shooting(export);
                    }
                }
            }
            Stage::Closing(j) if j.is_finished() => return joined(j).map(Some),
            other => other,
        };
        Ok(None)
    }

    fn open_export(&self, film: &Film) -> tmf_video::Result<JoinHandle<tmf_video::Result<Export>>> {
        let (settings, stop, sound) = (film.settings.clone(), film.stop.clone(), film.sound.clone());
        let rm = self.replay.as_ref().ok_or_else(|| VideoError::Source("no replay".into()))?;
        let (replay, clip, packs) = (rm.source.clone(), rm.clip.clone(), self.packs.clone());
        Ok(std::thread::spawn(move || {
            let track = match sound {
                Some(sound) => {
                    let packs = packs.ok_or_else(|| VideoError::Source("no packs".into()))?;
                    Some(sound_of(&packs, &replay, &clip, sound, (settings.start_s, settings.duration_s), &stop).map_err(VideoError::Source)?)
                }
                None => None,
            };
            if stop.load(Ordering::Relaxed) {
                return Err(VideoError::Cancelled);
            }
            Export::open(&settings, track, true)
        }))
    }

    fn end_film(&mut self, mut film: Film, result: tmf_video::Result<ExportReport>) {
        if let Some(g) = self.gfx.as_mut() {
            film.target.finish(&mut g.scene);
            g.release_scene();
        }
        let before = film.before;
        // An unfinished one removes what it has written.
        drop(film);
        if let Some(rm) = self.replay.as_mut() {
            rm.filming = None;
            (rm.t, rm.preview_camera) = before;
            rm.stand_in = None;
        }
        match &result {
            Ok(r) => {
                println!("video {}: {} pictures ({} drawn) in {:.1} s", crate::state::log_path(&r.output), r.frames, r.sub_frames, r.elapsed.as_secs_f64());
                if let Some(rm) = self.replay.as_mut() {
                    rm.captured = Some(crate::video::short_path(&r.output));
                }
            }
            Err(e) => self.film_failed(&e.to_string()),
        }
        self.film_result = Some(result.map_err(|e| e.to_string()));
    }

    fn film_failed(&mut self, why: &str) {
        eprintln!("video: {why}");
        if let Some(rm) = self.replay.as_mut() {
            rm.notice = Some("Videoshoot aborted");
        }
    }

    /// `ButtonShootScreen`: what the view shows, without the interface, in the size of the window.
    fn shoot_picture(&mut self) -> Result<PathBuf, String> {
        let dir = crate::shot::dir().ok_or("no folder for pictures")?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", crate::state::log_path(&dir)))?;
        let path = crate::shot::next_bmp_path(&dir);
        let shot = self.clip_picture()?;
        std::fs::write(&path, crate::shot::encode_bmp(shot.width, shot.height, &shot.rgba)).map_err(|e| format!("{}: {e}", crate::state::log_path(&path)))?;
        Ok(path)
    }

    /// The clip at the playhead without the interface, in the size of the window.
    pub fn clip_picture(&mut self) -> Result<crate::gfx::Screenshot, String> {
        let size = self.window_size();
        let t = self.replay.as_ref().ok_or("no replay")?.t;
        let (cam, objects) = self.moment(t, size);
        let (Some(g), Some(rm)) = (self.gfx.as_mut(), self.replay.as_ref()) else { return Err("no window".into()) };
        let mut layer = Layer::new(g, size);
        layer.lay(rm);
        g.capture_scene(&cam, &objects, Some(&mut |enc, view| layer.draw(enc, view)))
    }

    /// Keeps the free camera on the car.
    pub(crate) fn follow_car(&mut self) {
        let Some(rm) = self.replay.as_mut() else { return };
        let Some(p) = rm.pose() else { return };
        let car = Vec3::from_array(p.position);
        if !rm.ghost_framed {
            rm.ghost_framed = true;
            self.cam.target = car;
            self.cam.distance = 45.0;
            self.cam.pitch = 0.35;
        } else if rm.follow_car {
            self.cam.target = car;
        }
    }

    /// The clip's effects at the playhead; texts and the fade are painted over the picture.
    pub(crate) fn media_fx(&self) -> Option<MediaFx> {
        self.replay.as_ref().map(|rm| {
            let mut fx = MediaFx::from_frame(&rm.frame());
            fx.fade = None;
            fx
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn videos_are_numbered_like_the_games() {
        let dir = std::env::temp_dir().join(format!("tmf-film-names-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Video02")).unwrap();
        std::fs::write(dir.join("Video01.mp4"), "").unwrap();
        assert_eq!(free_name(&dir, ".mp4"), dir.join("Video03.mp4"));
        assert_eq!(free_name(&dir, ""), dir.join("Video03"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
