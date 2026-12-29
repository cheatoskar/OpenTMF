//! MediaTracker clips during a race: the intro before the start, in-game clips fired by zones, the end-race clip
//! after the finish, and the clip a replay carries. Camera and shake go to the camera, fades, colour correction,
//! bloom and overlays to the renderer (`fx`); text blocks are not drawn.

use tmf_scene::CameraPose;

use crate::camera::{self, CamMode, Camera};
use crate::interp::InterpolatedCar;
use crate::sim_thread::{SimView, StartPhase, cam_index};

/// Block cell of Stadium, Bay and Rally in metres, for trigger zones.
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
pub const CELL: [f32; 3] = [32.0, 8.0, 32.0];

/// Block cell of an environment pack (`packs::track_environment`).
#[cfg(feature = "fv")]
pub fn cell_of(environment: Option<&str>) -> [f32; 3] {
    tmf_media::cell_size(environment)
}

/// Which clips of a file play.
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// A viewed replay: the clip it carries.
    Replay,
    /// One player on the whole screen, alone or in a hot seat: intro, zones and the end-race replay.
    Race,
    /// A race on a server: no intro, which would hold up the common start.
    Server,
    /// One view of a split screen: only the cameras of the zones. Intro, sound, fades and overlays are made for the
    /// whole picture.
    View,
}

/// What the host tells a clip about the current frame.
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Tick {
    pub dt: f32,
    /// The car as drawn, for cameras that hang on it or aim at it.
    pub car_position: [f32; 3],
    pub car_rotation: [f32; 4],
    /// The car of the latest physics tick, for the zones: after a respawn the drawn car is still on its way.
    pub zone_position: [f32; 3],
    pub speed_kmh: f32,
    /// The start signal was given.
    pub running: bool,
    pub finished: bool,
    /// The driven run plays again behind the result dialog (the end-race replay).
    pub end_replay: bool,
    pub race_s: f32,
    pub run_id: u64,
    pub respawns: u32,
    pub skip: bool,
}

/// What a player's frame is like besides its simulation.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub dt: f32,
    pub start: StartPhase,
    pub finished: bool,
    pub end_replay: bool,
    pub skip: bool,
}

/// One frame of a player's clips, for every player of every kind of race. Returns the pose a clip camera dictates and
/// puts the race camera a clip names into `cam` ([`Camera::shown_mode`]); a free camera the player chose stays.
pub fn follow(
    mut run: Option<&mut MediaRun>,
    sound: Option<&mut crate::sound::Sound>,
    view: &SimView,
    car: &InterpolatedCar,
    m: Moment,
    cam: &mut Camera,
) -> Option<CameraPose> {
    let s = &view.curr.snap;
    let tick = Tick {
        dt: m.dt,
        car_position: car.car.position,
        car_rotation: car.car.rotation,
        zone_position: s.car.position,
        speed_kmh: s.car.signed_speed * 3.6,
        running: m.start == StartPhase::Running,
        finished: m.finished,
        end_replay: m.end_replay,
        race_s: s.race_time_ms as f32 / 1000.0,
        run_id: view.run_id,
        respawns: s.respawn_count,
        skip: m.skip,
    };
    let pose = run.as_deref_mut().and_then(|r| r.update(sound, &tick));
    let pose = pose.filter(|_| cam.mode != CamMode::Free || run.as_deref().is_some_and(MediaRun::before_or_after_driving));
    cam.clip_shot = pose.is_some();
    cam.clip_view = run
        .and_then(|r| r.game_camera())
        .filter(|_| matches!(cam.mode, CamMode::Race(_)) || cam.replay_view.is_some())
        .filter(|&c| c == camera::CAM3_INTERNAL || car.cams[cam_index(c)].is_some());
    pose
}

#[cfg(feature = "fv")]
pub use real::{MediaRun, WithMediaFiles};
#[cfg(not(feature = "fv"))]
pub use stub::MediaRun;

/// Folders a clip's file path is relative to: the user folder first (`MediaTracker\Images`, `\Sounds`), then the
/// game folder and its `GameData` (`tmf_media::files::roots`, as the editor).
#[cfg(feature = "fv")]
pub fn file_roots(packs: &std::path::Path) -> Vec<std::path::PathBuf> {
    tmf_media::files::roots(&tmf_paths::user_dirs_for(Some(packs)), Some(&tmf_paths::game_dir_of(packs)))
}

#[cfg(feature = "fv")]
mod real {
    use super::{Scope, Tick};
    use std::path::Path;
    use tmf_media::{Camera, CarAt, ClipSource, Pose, Session};
    use tmf_scene::{CameraPose, RaceCamera};

    /// Race camera of a CameraGame block. `None` leaves the player's own camera: `<Default>`, and the names whose
    /// camera is not known (`Near`, `Top`, `Behind 2`; four United tracks).
    fn race_camera_named(name: &str) -> Option<RaceCamera> {
        match name {
            "Internal" => Some(crate::camera::CAM3_INTERNAL),
            "Behind" => Some(crate::camera::CAM1_BEHIND),
            "Close" => Some(crate::camera::CAM2_CLOSE),
            _ => None,
        }
    }

    #[derive(Clone)]
    pub struct MediaRun {
        session: Session,
        scope: Scope,
        run_id: u64,
        respawns: u32,
        /// A clip was fed to the audio engine and has not been stopped there yet.
        sounding: bool,
        /// Effects and camera shake of the frame `update` evaluated last (`None`: no clip plays).
        fx: Option<tmf_render::MediaFx>,
        shake: Option<([f32; 3], [f32; 3])>,
        game_camera: Option<RaceCamera>,
    }

    impl MediaRun {
        /// Clips of a challenge or replay file; `None` when it carries none that apply (so nothing changes).
        pub fn load(path: &Path, scope: Scope) -> Option<MediaRun> {
            let bytes = std::fs::read(path).ok()?;
            let mut clips = tmf_gbx::mediatracker::media_clips(&bytes).ok()?;
            if scope == Scope::Replay {
                clips.replay = tmf_replay::clip::read_clip(&bytes).ok().flatten();
            }
            Self::new(clips, super::cell_of(crate::packs::track_environment(path)), scope)
        }

        pub(crate) fn new(mut clips: tmf_gbx::MediaClips, cell: [f32; 3], scope: Scope) -> Option<MediaRun> {
            if matches!(scope, Scope::Server | Scope::View) {
                clips.intro = None;
            }
            if scope == Scope::View {
                clips.end_race = None;
            }
            let usable = if scope == Scope::Replay { clips.replay.is_some() } else { clips.intro.is_some() || clips.in_game.is_some() || clips.end_race.is_some() };
            usable.then(|| MediaRun {
                session: Session::new(clips, cell),
                scope,
                run_id: 0,
                respawns: 0,
                sounding: false,
                fx: None,
                shake: None,
                game_camera: None,
            })
        }

        /// Gives the audio engine a reader for the clips' sound files ([`super::file_roots`]) and decodes them now.
        pub fn prepare_audio(&self, audio: &mut tmf_audio::AudioEngine, packs: &Path) {
            if self.scope == Scope::View {
                return;
            }
            let mut paths: Vec<&str> = Vec::new();
            for src in self.session.sources() {
                let Some(clip) = self.session.clip(src) else { continue };
                for block in clip.tracks.iter().flat_map(|t| &t.blocks) {
                    if let tmf_gbx::mediatracker::Block::Sound(s) = block
                        && !s.path().is_empty()
                    {
                        paths.push(s.path());
                    }
                }
            }
            if paths.is_empty() {
                return;
            }
            let roots = super::file_roots(packs);
            audio.set_media_reader(move |p| std::fs::read(tmf_media::files::locate(p, &roots)?).ok());
            audio.media_preload(paths);
        }

        /// Starts what plays first: the intro of a driven race, the clip of a replay.
        pub fn start(&mut self) {
            let first = if self.scope == Scope::Replay { ClipSource::Replay } else { ClipSource::Intro };
            self.session.start(first);
        }

        /// The intro runs: the race does not start yet.
        pub fn intro_active(&self) -> bool {
            matches!(self.session.active(), Some((ClipSource::Intro, _)))
        }

        /// The clip shown is no part of the drive: an intro, or the clip of a viewed replay.
        pub fn before_or_after_driving(&self) -> bool {
            self.scope == Scope::Replay || self.intro_active()
        }

        /// A new attempt stops the clip and lets every zone fire again, a respawn stops it too.
        fn begun_again(&mut self, t: &Tick) {
            if t.run_id != self.run_id {
                self.session.stop();
                self.session.reset_triggers();
            } else if t.respawns != self.respawns && !t.end_replay {
                self.session.respawned();
            }
            (self.run_id, self.respawns) = (t.run_id, t.respawns);
        }

        /// Race camera the playing clip switches to (the internal view in the loops of the stock tracks).
        pub fn game_camera(&self) -> Option<RaceCamera> {
            self.game_camera
        }

        fn feed_audio(&mut self, sound: Option<&mut crate::sound::Sound>, player: Option<Pose>) {
            let Some(sound) = sound else { return };
            match self.session.frame(player) {
                Some(frame) => {
                    sound.media_frame(&frame);
                    self.sounding = true;
                }
                None if self.sounding => {
                    sound.media_stop();
                    self.sounding = false;
                }
                None => {}
            }
        }

        /// Fade, colour correction, bloom and overlays of the playing clip, for `SceneRenderer::set_media_fx`.
        pub fn fx(&self) -> Option<&tmf_render::MediaFx> {
            self.fx.as_ref()
        }

        /// Camera shake of the playing clip (offset in metres, angles in radians), for `Camera::shaken`.
        pub fn shake(&self) -> Option<([f32; 3], [f32; 3])> {
            self.shake
        }

        /// Advances the playing clip and returns the camera it dictates, if any.
        pub fn update(&mut self, sound: Option<&mut crate::sound::Sound>, t: &Tick) -> Option<CameraPose> {
            self.begun_again(t);
            if t.skip && self.intro_active() {
                self.session.stop();
            }
            let car = CarAt { position: t.zone_position, race_s: t.race_s, speed_kmh: t.speed_kmh };
            if self.scope == Scope::Replay {
                self.session.seek(t.race_s);
            } else if self.intro_active() {
                self.session.advance(t.dt);
            } else if t.end_replay {
                // The end-race clip group fires during the end-race replay: the original hands the
                // challenge's ClipGroupEndRace (else ClipGroupInGame) to the replay's clip viewer.
                self.session.advance(t.dt);
                let end_group = self.session.clip(ClipSource::EndRace(0)).is_some();
                self.session.viewer_moved(car.position);
                self.session.car_moved(&car, end_group);
            } else if t.finished {
                // The live run's finish starts the finish clip in place of any running clip (`MediaClipStartCutScene(2)`).
                if self.session.active().is_some() {
                    self.session.stop();
                }
            } else {
                self.session.advance(t.dt);
                if t.running {
                    self.session.car_moved(&car, false);
                }
            }
            // Clips built from the run's ghosts (a replay, the end-race replay) aim targeted keys at the car.
            self.session.follow_targets = self.scope == Scope::Replay || t.end_replay;
            let player = Some(Pose { position: t.car_position, rotation: t.car_rotation });
            let whole = self.scope != Scope::View;
            self.feed_audio(sound.filter(|_| whole), player);
            let frame = self.session.frame(player);
            self.fx = frame.as_ref().filter(|_| whole).map(tmf_render::MediaFx::from_frame);
            self.shake = frame.as_ref().filter(|_| whole).and_then(|f| f.shake).map(|s| (s.offset, s.angles));
            let camera = frame.and_then(|f| f.camera);
            self.game_camera = match &camera {
                Some(Camera::Game { name }) => race_camera_named(name),
                _ => None,
            };
            match camera? {
                Camera::Free(c) => {
                    let q = glam::Quat::from_array(c.rotation).normalize();
                    Some(CameraPose {
                        position: c.position,
                        rotation: q.to_array(),
                        forward: (q * glam::Vec3::Z).to_array(),
                        up: (q * glam::Vec3::Y).to_array(),
                        fov_deg: c.fov,
                        near: Some(crate::camera::NEAR),
                        far: None,
                    })
                }
                Camera::Game { .. } => None,
            }
        }
    }

    use std::path::PathBuf;
    use std::sync::Arc;
    use tmf_render::{TextureError, TextureImage, TextureSource};

    /// Texture source of a race: the packs, and for paths they do not hold the files a clip's image blocks name,
    /// from [`super::file_roots`] (the same lookup as `tmf-editor-app`'s `mediafiles`).
    pub struct WithMediaFiles {
        inner: Arc<dyn TextureSource>,
        roots: Arc<Vec<PathBuf>>,
    }

    impl WithMediaFiles {
        pub fn new(inner: Arc<dyn TextureSource>, roots: Vec<PathBuf>) -> Self {
            WithMediaFiles { inner, roots: Arc::new(roots) }
        }

        fn file(&self, path: &str) -> Option<Result<TextureImage, TextureError>> {
            let at = tmf_media::files::locate(path, &self.roots)?;
            let decoded = std::fs::read(&at)
                .map_err(|e| e.to_string())
                .and_then(|b| tmf_gbx::image::decode_image(&b).map_err(|e| e.to_string()));
            Some(decoded.map(tmf_render::pak::convert).map_err(|e| TextureError::Failed(format!("{}: {e}", at.display()))))
        }
    }

    impl TextureSource for WithMediaFiles {
        fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
            match self.inner.load(path) {
                Ok(i) => Ok(i),
                Err(e) => self.file(path).unwrap_or(Err(e)),
            }
        }

        fn describe_material(&self, source_path: &str) -> Option<tmf_render::MaterialDesc> {
            self.inner.describe_material(source_path)
        }

        fn for_mood(&self, mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
            let inner = self.inner.for_mood(mood)?;
            Some(Arc::new(WithMediaFiles { inner, roots: self.roots.clone() }))
        }

        fn headlight(&self, environment: &str) -> Option<tmf_render::Headlight> {
            self.inner.headlight(environment)
        }

        fn car_lamps(&self, environment: &str) -> Vec<tmf_render::CarLamp> {
            self.inner.car_lamps(environment)
        }

        fn clouds(&self, environment: &str) -> Option<tmf_render::clouds::CloudData> {
            self.inner.clouds(environment)
        }

        fn prelight(&self, environment: &str) -> Option<[f32; 2]> {
            self.inner.prelight(environment)
        }

        fn tween_tracks(&self, material_path: &str) -> Vec<tmf_render::TweenTrack> {
            self.inner.tween_tracks(material_path)
        }

        fn linked_model(&self, solid_path: &str, block_name: &str) -> Option<Arc<tmf_render::linked::LinkedModel>> {
            self.inner.linked_model(solid_path, block_name)
        }

        fn solid_lights(&self, solid_path: &str) -> Option<Arc<tmf_render::blocklight::SolidLights>> {
            self.inner.solid_lights(solid_path)
        }

        fn video(&self, path: &str) -> Option<Vec<u8>> {
            self.inner.video(path)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn clip_files_come_from_the_user_folder_first() {
            let base = std::env::temp_dir().join(format!("tmf-client-mediafiles-{}", std::process::id()));
            let (user, game) = (base.join("user"), base.join("game"));
            for d in [user.join("MediaTracker").join("Images"), game.join("GameData").join("MediaTracker").join("Images")] {
                std::fs::create_dir_all(&d).unwrap();
            }
            let pixel = |c: u8| image::RgbaImage::from_pixel(1, 1, image::Rgba([c, 0, 0, 255]));
            pixel(10).save(user.join("MediaTracker").join("Images").join("a.png")).unwrap();
            pixel(20).save(game.join("GameData").join("MediaTracker").join("Images").join("a.png")).unwrap();
            pixel(30).save(game.join("GameData").join("MediaTracker").join("Images").join("b.png")).unwrap();
            let roots = tmf_media::files::roots(std::slice::from_ref(&user), Some(&game));
            let src = WithMediaFiles::new(Arc::new(tmf_render::NoTextures), roots);
            assert_eq!(src.load("MediaTracker\\Images\\a.png").unwrap().mips[0][0], 10, "user folder first");
            assert_eq!(src.load("MediaTracker\\Images\\b.png").unwrap().mips[0][0], 30);
            assert!(src.load("MediaTracker\\Images\\c.png").is_err());
            let _ = std::fs::remove_dir_all(&base);
        }

        fn run_of(clips: tmf_gbx::MediaClips) -> MediaRun {
            MediaRun::new(clips, crate::media::CELL, Scope::Race).unwrap()
        }

        fn end_replay_tick(dt: f32, car: glam::Vec3) -> Tick {
            let rotation = glam::Quat::IDENTITY.to_array();
            Tick { dt, car_position: car.to_array(), car_rotation: rotation, zone_position: car.to_array(), end_replay: true, ..Default::default() }
        }

        fn sees(pose: &CameraPose, car: glam::Vec3) -> bool {
            let mut cam = crate::camera::Camera::new();
            cam.set_mode(crate::camera::CamMode::Race(crate::camera::CAM1_BEHIND));
            cam.set_race_pose(pose);
            crate::camera::in_frustum(cam.proj(16.0 / 9.0) * cam.view(), car + glam::Vec3::Y * 0.5)
        }

        #[test]
        fn end_race_clip_cameras_keep_the_replayed_car_in_view() {
            use tmf_gbx::mediatracker::{Block, CameraKey, Clip, ClipGroup, ClipTrigger, Interpolation, Track};
            // As every end-race key of the Nations campaign: target 0 and angles the editor left behind (here: away
            // from the road, steeply down), telephoto lens.
            let key = |time: f32, x: f32| CameraKey {
                time,
                interpolation: Interpolation::Linear,
                position: [x, 12.0, 40.0],
                pitch_yaw_roll: [0.9, std::f32::consts::PI, 0.0],
                fov: 15.0,
                anchor: -1,
                anchor_vis: true,
                target: 0,
                weight: 1.0,
                ..Default::default()
            };
            let clip = Clip {
                name: String::new(),
                tracks: vec![Track {
                    name: String::new(),
                    keep_playing: true,
                    blocks: vec![Block::CameraCustom { keys: vec![key(0.0, 30.0), key(4.0, 40.0)] }],
                    extra: [0, 0],
                }],
                local_player_clip_ent_index: -1,
            };
            let group = ClipGroup { clips: vec![clip], triggers: vec![ClipTrigger { coords: vec![[0, 0, 0]], ..Default::default() }] };
            let mut run = run_of(tmf_gbx::MediaClips { end_race: Some(group), ..Default::default() });
            let mut shown = 0;
            for i in 0..300 {
                let car = glam::Vec3::new(16.0, 1.0, 4.0 + 0.4 * i as f32);
                if let Some(pose) = run.update(None, &end_replay_tick(0.01, car)) {
                    shown += 1;
                    assert!(sees(&pose, car), "frame {i}: car {car} out of view of {pose:?}");
                }
            }
            assert!(shown > 250, "the clip played ({shown} frames)");
        }

        #[test]
        fn a_zone_switches_to_the_internal_camera_and_back() {
            use tmf_gbx::mediatracker::{Block, Clip, ClipGroup, ClipTrigger, Track};
            let block = |name: &str| Block::CameraGame { start: 0.0, end: 3.0, camera: name.into(), clip_ent_id: -1 };
            for (name, want) in [("Internal", Some(crate::camera::CAM3_INTERNAL)), ("Behind", Some(crate::camera::CAM1_BEHIND)), ("Close", Some(crate::camera::CAM2_CLOSE)), ("<Default>", None)] {
                let clip = Clip {
                    name: String::new(),
                    tracks: vec![Track { name: String::new(), keep_playing: false, blocks: vec![block(name)], extra: [0, 0] }],
                    local_player_clip_ent_index: -1,
                };
                let group = ClipGroup { clips: vec![clip], triggers: vec![ClipTrigger { coords: vec![[1, 0, 0]], ..Default::default() }] };
                let mut run = run_of(tmf_gbx::MediaClips { in_game: Some(group), ..Default::default() });
                let mut tick = |x: f32, dt: f32| {
                    let t = Tick { end_replay: false, running: true, ..end_replay_tick(dt, glam::Vec3::new(x, 1.0, 1.0)) };
                    assert!(run.update(None, &t).is_none(), "a race camera is no free pose");
                    run.game_camera()
                };
                assert_eq!(tick(10.0, 0.01), None, "before the zone");
                assert_eq!(tick(40.0, 0.01), want, "{name}: inside the zone");
                assert_eq!(tick(80.0, 2.0), want, "{name}: the clip runs on after the zone");
                assert_eq!(tick(80.0, 1.5), None, "{name}: over");
            }
        }

        /// Zones along x, 32 m each: 1 the internal camera of a loop, kept until another zone (as on B13-Obstacle),
        /// 3 an empty clip.
        fn loop_clips() -> tmf_gbx::MediaClips {
            use tmf_gbx::mediatracker::{Block, Clip, ClipGroup, ClipTrigger, FadeKey, ShakeKey, Track};
            let camera = Block::CameraGame { start: 0.0, end: 3.0, camera: "Internal".into(), clip_ent_id: -1 };
            let fade = Block::Fade { keys: vec![FadeKey { time: 0.0, opacity: 1.0 }, FadeKey { time: 3.0, opacity: 1.0 }], color: [0.0; 3], unknown: 0.0 };
            let shake = Block::Shake { keys: [0.0, 3.0].map(|time| ShakeKey { time, intensity: 1.0, speed: 1.0 }).to_vec() };
            let track = |b: Block| Track { keep_playing: true, blocks: vec![b], ..Default::default() };
            let looping = Clip { tracks: [camera, fade, shake].map(track).to_vec(), ..Default::default() };
            let zone = |x| ClipTrigger { coords: vec![[x, 0, 0]], ..Default::default() };
            tmf_gbx::MediaClips {
                intro: Some(Clip { tracks: vec![track(Block::Trails { start: 0.0, end: 2.0 })], ..Default::default() }),
                in_game: Some(ClipGroup { clips: vec![looping, Clip::default()], triggers: vec![zone(1), zone(3)] }),
                ..Default::default()
            }
        }

        fn driving(x: f32, dt: f32) -> Tick {
            Tick { end_replay: false, running: true, ..end_replay_tick(dt, glam::Vec3::new(x, 1.0, 1.0)) }
        }

        #[test]
        fn the_loop_camera_stays_until_the_zone_after_the_loop() {
            let inside = Some(crate::camera::CAM3_INTERNAL);
            let mut run = MediaRun::new(loop_clips(), crate::media::CELL, Scope::Race).unwrap();
            let mut at = |t: Tick| {
                run.update(None, &t);
                run.game_camera()
            };
            assert_eq!(at(Tick { running: false, ..driving(40.0, 0.01) }), None, "before the start signal");
            assert_eq!(at(driving(40.0, 0.01)), inside);
            assert_eq!(at(driving(80.0, 5.0)), inside, "past the block's 3 s and out of the zone");
            assert_eq!(at(driving(100.0, 0.01)), None, "the empty clip after the loop");
            assert_eq!(at(driving(40.0, 0.01)), inside);
            // The drawn car is still in the zone while the physics has set it back.
            let back = Tick { respawns: 1, zone_position: [10.0, 1.0, 1.0], ..driving(40.0, 0.01) };
            assert_eq!(at(back), None, "respawn");
            assert_eq!(at(Tick { respawns: 1, ..driving(40.0, 0.01) }), inside);
            assert_eq!(at(Tick { run_id: 1, ..driving(10.0, 0.01) }), None, "restart");
        }

        #[test]
        fn a_split_view_takes_only_the_camera_and_a_server_no_intro() {
            for (scope, intro, effects) in [(Scope::Race, true, true), (Scope::Server, false, true), (Scope::View, false, false)] {
                let mut run = MediaRun::new(loop_clips(), crate::media::CELL, scope).unwrap();
                run.start();
                assert_eq!(run.intro_active(), intro, "{scope:?}");
                run.update(None, &Tick { skip: true, ..driving(10.0, 0.01) });
                run.update(None, &driving(40.0, 0.01));
                assert_eq!(run.game_camera(), Some(crate::camera::CAM3_INTERNAL), "{scope:?}");
                assert_eq!((run.fx().is_some(), run.shake().is_some()), (effects, effects), "{scope:?}");
            }
            let only_intro = tmf_gbx::MediaClips { in_game: None, ..loop_clips() };
            assert!(MediaRun::new(only_intro, crate::media::CELL, Scope::View).is_none());
        }

        /// A car whose place is known for each tick; the race never ends.
        struct Placed(u64, fn(u64) -> (f32, u32));

        impl tmf_scene::Simulation for Placed {
            fn render_scene(&self) -> tmf_scene::SimResult<tmf_scene::RenderScene> {
                Ok(Default::default())
            }
            fn mode(&self) -> tmf_scene::Mode {
                tmf_scene::Mode::Live
            }
            fn step(&mut self, ticks: u32) -> tmf_scene::SimResult<tmf_scene::SimSnapshot> {
                self.0 += u64::from(ticks);
                self.snapshot()
            }
            fn snapshot(&self) -> tmf_scene::SimResult<tmf_scene::SimSnapshot> {
                let (x, respawn_count) = (self.1)(self.0);
                let car = tmf_scene::CarState { position: [x, 1.0, 1.0], rotation: glam::Quat::IDENTITY.to_array(), ..Default::default() };
                Ok(tmf_scene::SimSnapshot { tick: self.0, race_time_ms: self.0 * 10, car, respawn_count, ..Default::default() })
            }
            fn push_input(&mut self, _: tmf_scene::Input) -> tmf_scene::SimResult<()> {
                Ok(())
            }
            fn restart(&mut self) -> tmf_scene::SimResult<tmf_scene::SimSnapshot> {
                self.0 = 0;
                self.snapshot()
            }
            fn race_camera(&self, _: RaceCamera) -> Option<CameraPose> {
                let forward = [0.0, 0.0, 1.0];
                Some(CameraPose { position: [0.0, 4.0, -5.0], forward, up: [0.0, 1.0, 0.0], fov_deg: 75.0, ..Default::default() })
            }
        }

        /// Split screen: player 1 (whose view is the caller's `follow`) stands still, player 2 drives through a loop,
        /// respawns out of it, and player 3 does the same with the internal camera chosen.
        #[test]
        fn each_player_of_a_split_screen_has_zones_of_its_own() {
            use crate::camera::{CAM1_BEHIND, CAM3_INTERNAL, CamMode};
            use std::time::{Duration, Instant};
            let clips = MediaRun::new(loop_clips(), crate::media::CELL, Scope::View);
            let rider = |place, mode| {
                let sim = crate::sim_thread::SimThread::spawn(Box::new(Placed(0, place))).unwrap();
                let mut r = crate::split::Rider::new(crate::split::Device::Scripted, sim, None, CamMode::Race(mode), None);
                r.clips = clips.clone();
                r
            };
            // Ticks 20 to 60 zone 1, then past it, 100 to 140 zone 3, 160 to 200 zone 1 again, then a respawn to the start.
            let through = |t| match t {
                20..60 | 160..200 => (40.0, 0),
                60..100 => (70.0, 0),
                100..140 => (100.0, 0),
                200.. => (10.0, 1),
                _ => (10.0, 0),
            };
            let mut players = [rider(|_| (10.0, 0), CAM1_BEHIND), rider(through, CAM1_BEHIND), rider(through, CAM3_INTERNAL)];
            let end = Instant::now() + Duration::from_secs(20);
            let mut seen: Vec<bool> = Vec::new();
            while players[1].view.curr.snap.tick < 230 {
                assert!(Instant::now() < end, "the simulations stand");
                for p in &mut players {
                    p.update(Instant::now(), 0.005, Duration::ZERO, tmf_rules::GameMode::Race, false, None);
                }
                let [still, loops, chosen] = &players;
                assert_eq!(still.camera.shown_mode(), CamMode::Race(CAM1_BEHIND), "player 1 is in no zone");
                assert!(!still.camera.inside());
                assert!(chosen.camera.inside(), "a chosen internal view stays");
                assert_eq!(loops.camera.mode, CamMode::Race(CAM1_BEHIND), "the choice of the player stays");
                if seen.last() != Some(&loops.camera.inside()) {
                    seen.push(loops.camera.inside());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(seen, [false, true, false, true, false], "in, handed back, in, respawned");
            players.iter_mut().for_each(|p| p.sim.stop());
        }

        /// A free camera is the player's own business: no clip moves it, nor hides the car in front of it.
        #[test]
        fn a_free_camera_is_left_alone() {
            use crate::camera::CamMode;
            let sim = crate::sim_thread::SimThread::spawn(Box::new(Placed(0, |_| (40.0, 0)))).unwrap();
            let view = crate::sim_thread::SimView::new(&sim.shared);
            let mut run = MediaRun::new(loop_clips(), crate::media::CELL, Scope::Race).unwrap();
            let mut cam = crate::camera::Camera::new();
            let start = crate::sim_thread::StartPhase::Running;
            let moment = crate::media::Moment { dt: 0.01, start, finished: false, end_replay: false, skip: false };
            let mut shown = |mode, cam: &mut crate::camera::Camera| {
                cam.set_mode(mode);
                crate::media::follow(Some(&mut run), None, &view, &Default::default(), moment, cam);
                cam.shown_mode()
            };
            assert_eq!(shown(CamMode::Race(crate::camera::CAM1_BEHIND), &mut cam), CamMode::Race(crate::camera::CAM3_INTERNAL));
            assert_eq!(shown(CamMode::Free, &mut cam), CamMode::Free);
        }

        /// Every campaign track with a camera zone, driven by its author's replay: prints when the internal camera
        /// shows, and checks that no zone's camera ends before the next zone unless its clip has an end.
        #[test]
        #[ignore = "needs the game install"]
        fn the_loop_cameras_of_the_campaigns() {
            fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
                for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        walk(&p, out);
                    } else if p.to_string_lossy().ends_with(".Challenge.Gbx") {
                        out.push(p);
                    }
                }
            }
            let mut files = Vec::new();
            walk(Path::new("C:/Program Files (x86)/TmUnitedForever/GameData/Tracks/Campaigns"), &mut files);
            files.sort();
            let (mut driven, mut shown) = (0, 0);
            for f in &files {
                let Some(mut run) = MediaRun::load(f, Scope::View) else { continue };
                let track = f.file_name().unwrap().to_string_lossy().replace(".Challenge.Gbx", "");
                let path = f.with_file_name(format!("{track}.Replay.gbx"));
                let ghost = match crate::ghost::Ghost::load(&crate::ghost::GhostSource { path, nth: 0, medal: None, own: false }) {
                    Ok(g) => g,
                    Err(e) => {
                        println!("{track}: no author replay ({e})");
                        continue;
                    }
                };
                driven += 1;
                let end = ghost.finish_ms().unwrap_or(0);
                let (mut was, mut from, mut spans, mut clip) = (None, 0, Vec::new(), None);
                for ms in (0..end).step_by(10) {
                    let Some((pos, rot)) = ghost.pose_at(f64::from(ms)) else { break };
                    let at = Tick { race_s: ms as f32 / 1000.0, car_rotation: rot.to_array(), ..driving(0.0, 0.01) };
                    run.update(None, &Tick { car_position: pos.to_array(), zone_position: pos.to_array(), ..at });
                    let now = run.session.active();
                    if let (Some((ClipSource::InGame(i), t)), None) = (clip, now) {
                        let c = run.session.clip(ClipSource::InGame(i)).unwrap();
                        assert!(!c.tracks.iter().any(|t| t.keep_playing) && t >= c.duration() - 0.011, "{track} clip {i} ended at {t} s");
                    }
                    clip = now;
                    if run.game_camera() != was {
                        if was.is_some() {
                            spans.push(format!("{:.2}-{:.2}", from as f32 / 1000.0, ms as f32 / 1000.0));
                        }
                        (was, from) = (run.game_camera(), ms);
                    }
                }
                if was.is_some() {
                    spans.push(format!("{:.2}-finish", from as f32 / 1000.0));
                }
                shown += usize::from(!spans.is_empty());
                println!("{track} ({:.2} s): {}", end as f32 / 1000.0, if spans.is_empty() { "-".into() } else { spans.join(", ") });
            }
            println!("{driven} tracks driven, {shown} with a camera change");
            assert!(shown > 20);
        }

        /// The loop of IslandC1, a track of the older format: the original goes inside there with camera 1.
        #[test]
        #[ignore = "needs the game install"]
        fn an_older_track_goes_inside_in_its_loop() {
            let f = Path::new("C:/Program Files (x86)/TmUnitedForever/GameData/Tracks/Campaigns/United/Race/Island/Blue/IslandC1.Challenge.Gbx");
            let group = tmf_gbx::media_clips(&std::fs::read(f).unwrap()).unwrap().in_game.unwrap();
            let mut run = MediaRun::load(f, Scope::View).unwrap();
            let mut seen = Vec::new();
            for zone in &group.triggers {
                let c = zone.coords[0];
                let cell = crate::media::cell_of(Some("Island"));
                let at: [f32; 3] = std::array::from_fn(|i| (c[i] as f32 + 0.5) * cell[i]);
                run.update(None, &Tick { car_position: at, zone_position: at, ..driving(0.0, 0.01) });
                seen.push(run.game_camera());
            }
            seen.sort_by_key(Option::is_none);
            assert_eq!(seen, [Some(crate::camera::CAM3_INTERNAL), None], "the loop, and the empty clip after it");
        }

        /// B13 with the real physics: a respawn in the second loop gives the chosen camera back in the same tick, though
        /// the checkpoint lies before the zone after the first loop.
        #[test]
        #[ignore = "needs the game install"]
        fn a_respawn_in_a_loop_of_b13_gives_the_camera_back() {
            use tmf_physics::ForeverSimulation;
            use tmf_scene::{Input, InputAction, Mode, Simulation};
            let game = Path::new("C:/Program Files (x86)/TmUnitedForever");
            let track = game.join("GameData/Tracks/Campaigns/Nations/Green/B13-Obstacle.Challenge.Gbx");
            let open = |ext: &str, mode| ForeverSimulation::open(&game.join("Packs"), &track.with_file_name(format!("B13-Obstacle.{ext}")), mode).unwrap();
            let replay = open("Replay.gbx", Mode::Replay);
            let mut sim = crate::scripted::ScriptedSim::new(Box::new(open("Challenge.Gbx", Mode::Live)), &[replay]).unwrap();
            let mut run = MediaRun::load(&track, Scope::View).unwrap();
            let mut tick = |sim: &mut crate::scripted::ScriptedSim| {
                let s = sim.step(1).unwrap();
                let at = Tick { race_s: s.race_time_ms as f32 / 1000.0, respawns: s.respawn_count, zone_position: s.car.position, ..driving(0.0, 0.01) };
                run.update(None, &at);
                (run.game_camera().is_some(), s)
            };
            let mut before = None;
            while before.as_ref().is_none_or(|(_, s): &(bool, tmf_scene::SimSnapshot)| s.race_time_ms < 9_500) {
                before = Some(tick(&mut sim));
            }
            let (inside, before) = before.unwrap();
            assert!(inside && before.checkpoints_collected > 0, "in the second loop: {:?}", before.car.position);
            sim.push_input(Input::Switch { action: InputAction::Respawn, pressed: true }).unwrap();
            let back = (0..100).map(|_| tick(&mut sim)).find(|(_, s)| s.respawn_count > before.respawn_count);
            let (inside, s) = back.expect("respawned");
            assert!(!inside, "at {:?}, {} ms", s.car.position, s.race_time_ms);
        }

        /// The shown camera key targets the car (a key without target is a fixed shot the car may leave).
        fn aims_at_car(run: &MediaRun) -> bool {
            let Some((source, t)) = run.session.active() else { return false };
            let clip = run.session.clip(source).unwrap();
            clip.tracks.iter().flat_map(|tr| &tr.blocks).any(|b| match b {
                tmf_gbx::mediatracker::Block::CameraCustom { keys } => {
                    tmf_media::camera_key_at(keys, t).is_some_and(|(i, ..)| keys[i].target == 0 && t <= keys[keys.len() - 1].time)
                }
                _ => false,
            })
        }

        /// Drives the campaign replay's author ghost through the track's own end-race clips, as the end-race replay
        /// does; returns the frames a clip camera showed.
        fn end_race_replay_keeps_the_car_in_view(dir: &str, track: &str) -> u32 {
            let dir = Path::new("C:/Program Files (x86)/TmUnitedForever/GameData/Tracks/Campaigns").join(dir);
            let mut run = MediaRun::load(&dir.join(format!("{track}.Challenge.Gbx")), Scope::Race).expect("track has clips");
            let path = dir.join(format!("{track}.Replay.gbx"));
            let ghost = crate::ghost::Ghost::load(&crate::ghost::GhostSource { path, nth: 0, medal: None, own: false }).unwrap();
            let end = ghost.finish_ms().unwrap();
            let (mut shown, mut lost) = (0, Vec::new());
            for ms in (0..end).step_by(10) {
                let Some((pos, rot)) = ghost.pose_at(f64::from(ms)) else { break };
                let tick = Tick { car_rotation: rot.to_array(), ..end_replay_tick(0.01, pos) };
                if let Some(pose) = run.update(None, &tick) {
                    shown += 1;
                    if aims_at_car(&run) && !sees(&pose, pos) {
                        lost.push(ms);
                    }
                }
            }
            assert!(lost.is_empty(), "{track}: car out of view at {} of {shown} clip frames, first at {:?} ms", lost.len(), lost.first());
            shown
        }

        /// The reported case: A01's end-race replay showed the car in 14 % of the frames (camera log
        /// `update1/kamera/runs/a01-before`).
        #[test]
        #[ignore = "needs the game install"]
        fn a01_end_race_replay_keeps_the_car_in_view() {
            assert!(end_race_replay_keeps_the_car_in_view("Nations/White", "A01-Race") > 1000);
        }

        /// Island blocks are 64 m wide: with the Stadium cell the end-race zones of StarIslandB1 never fired.
        #[test]
        #[ignore = "needs the game install"]
        fn star_island_end_race_zones_fire_on_the_island_grid() {
            assert!(end_race_replay_keeps_the_car_in_view("StarTrack/Island/Green", "StarIslandB1") > 500);
        }

        #[test]
        fn trigger_cells_follow_the_environment_grid() {
            assert_eq!(crate::media::cell_of(Some("Island")), [64.0, 8.0, 64.0]);
            assert_eq!(crate::media::cell_of(Some("Coast")), [16.0, 4.0, 16.0]);
            assert_eq!(crate::media::cell_of(Some("Speed")), [32.0, 16.0, 32.0]);
            assert_eq!(crate::media::cell_of(Some("Rally")), crate::media::CELL);
            assert_eq!(crate::media::cell_of(None), crate::media::CELL);
        }
    }
}

#[cfg(not(feature = "fv"))]
mod stub {
    use super::{Scope, Tick};
    use std::path::Path;
    use tmf_scene::CameraPose;

    #[derive(Clone)]
    pub struct MediaRun;

    impl MediaRun {
        pub fn load(_: &Path, _: Scope) -> Option<MediaRun> {
            None
        }
        pub fn start(&mut self) {}
        pub fn intro_active(&self) -> bool {
            false
        }
        pub fn before_or_after_driving(&self) -> bool {
            false
        }
        pub fn game_camera(&self) -> Option<tmf_scene::RaceCamera> {
            None
        }
        pub fn fx(&self) -> Option<&tmf_render::MediaFx> {
            None
        }
        pub fn shake(&self) -> Option<([f32; 3], [f32; 3])> {
            None
        }
        pub fn prepare_audio(&self, _: &mut tmf_audio::AudioEngine, _: &Path) {}
        pub fn update(&mut self, _: Option<&mut crate::sound::Sound>, _: &Tick) -> Option<CameraPose> {
            None
        }
    }
}
