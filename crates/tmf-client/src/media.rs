//! MediaTracker clips during a race: the intro before the start, in-game clips fired by zones, the end-race clip
//! after the finish, and the clip a replay carries. Camera and shake go to the camera, fades, colour correction,
//! bloom and overlays to the renderer (`fx`); text blocks are not drawn.

/// Block cell of Stadium, Bay and Rally in metres, for trigger zones.
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
pub const CELL: [f32; 3] = [32.0, 8.0, 32.0];

/// Block cell of an environment pack (`packs::track_environment`); the values measured from FV instance
/// positions against the map blocks of all stock campaigns (`tmf_bink::skins::cell_size`).
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
pub fn cell_of(environment: Option<&str>) -> [f32; 3] {
    match environment {
        Some("Island") => [64.0, 8.0, 64.0],
        Some("Coast") => [16.0, 4.0, 16.0],
        Some("Alpine" | "Speed") => [32.0, 16.0, 32.0],
        _ => CELL,
    }
}

/// What the host tells a clip about the current frame.
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
pub struct Tick {
    pub dt: f32,
    pub car_position: [f32; 3],
    pub car_rotation: [f32; 4],
    pub finished: bool,
    /// The driven run plays again behind the result dialog (the end-race replay).
    pub end_replay: bool,
    pub race_s: f32,
    pub skip: bool,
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
    use super::Tick;
    use std::path::Path;
    use tmf_media::{Camera, ClipSource, Pose, Session};
    use tmf_scene::{CameraPose, RaceCamera};

    /// Race camera of a CameraGame block. `None` leaves the player's own camera: `<Default>`, and the names whose
    /// camera is not known (`Near`, `Top`, `Behind 2`; four United tracks).
    fn race_camera_named(name: &str) -> Option<RaceCamera> {
        match name {
            "Internal" => Some(crate::camera::CAM3_INTERNAL),
            "Behind" => Some(crate::camera::CAM1_BEHIND),
            _ => None,
        }
    }

    pub struct MediaRun {
        session: Session,
        replay: bool,
        run_id: u64,
        /// A clip was fed to the audio engine and has not been stopped there yet.
        sounding: bool,
        /// Effects and camera shake of the frame `update` evaluated last (`None`: no clip plays).
        fx: Option<tmf_render::MediaFx>,
        shake: Option<([f32; 3], [f32; 3])>,
        game_camera: Option<RaceCamera>,
    }

    impl MediaRun {
        /// Clips of a challenge or replay file; `None` when it carries none that apply (so nothing changes).
        pub fn load(path: &Path, replay: bool) -> Option<MediaRun> {
            let bytes = std::fs::read(path).ok()?;
            let mut clips = tmf_gbx::mediatracker::media_clips(&bytes).ok()?;
            if replay {
                clips.replay = tmf_replay::clip::read_clip(&bytes).ok().flatten();
            }
            let usable = if replay { clips.replay.is_some() } else { clips.intro.is_some() || clips.in_game.is_some() || clips.end_race.is_some() };
            let cell = super::cell_of(crate::packs::track_environment(path));
            usable.then(|| MediaRun { session: Session::new(clips, cell), replay, run_id: 0, sounding: false, fx: None, shake: None, game_camera: None })
        }

        /// Gives the audio engine a reader for the clips' sound files ([`super::file_roots`]) and decodes them now.
        pub fn prepare_audio(&self, audio: &mut tmf_audio::AudioEngine, packs: &Path) {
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
            let first = if self.replay { ClipSource::Replay } else { ClipSource::Intro };
            self.session.start(first);
        }

        /// The intro runs: the race does not start yet.
        pub fn intro_active(&self) -> bool {
            !self.replay && matches!(self.session.active(), Some((ClipSource::Intro, _)))
        }

        /// A new attempt: clips stop and zones can fire again.
        pub fn restarted(&mut self, run_id: u64) {
            if run_id != self.run_id {
                self.run_id = run_id;
                self.session.stop();
                self.session.reset_triggers();
                self.game_camera = None;
            }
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
            if t.skip && self.intro_active() {
                self.session.stop();
            }
            if self.replay {
                self.session.seek(t.race_s);
            } else if self.intro_active() {
                self.session.advance(t.dt);
            } else if t.end_replay {
                // The end-race clip group fires during the end-race replay: the original hands the
                // challenge's ClipGroupEndRace (else ClipGroupInGame) to the replay's clip viewer.
                self.session.advance(t.dt);
                let end_group = self.session.clip(ClipSource::EndRace(0)).is_some();
                self.session.car_moved(t.car_position, end_group);
            } else if t.finished {
                // The live run's finish starts the finish clip in place of any running clip (`MediaClipStartCutScene(2)`).
                if self.session.active().is_some() {
                    self.session.stop();
                }
            } else {
                self.session.advance(t.dt);
                self.session.car_moved(t.car_position, false);
            }
            // Clips built from the run's ghosts (a replay, the end-race replay) aim targeted keys at the car.
            self.session.follow_targets = self.replay || t.end_replay;
            let player = Some(Pose { position: t.car_position, rotation: t.car_rotation });
            self.feed_audio(sound, player);
            let frame = self.session.frame(player);
            self.fx = frame.as_ref().map(tmf_render::MediaFx::from_frame);
            self.shake = frame.as_ref().and_then(|f| f.shake).map(|s| (s.offset, s.angles));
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
            MediaRun { session: Session::new(clips, crate::media::CELL), replay: false, run_id: 0, sounding: false, fx: None, shake: None, game_camera: None }
        }

        fn end_replay_tick(dt: f32, car: glam::Vec3) -> Tick {
            let rotation = glam::Quat::IDENTITY.to_array();
            Tick { dt, car_position: car.to_array(), car_rotation: rotation, finished: false, end_replay: true, race_s: 0.0, skip: false }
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
            for (name, want) in [("Internal", Some(crate::camera::CAM3_INTERNAL)), ("Behind", Some(crate::camera::CAM1_BEHIND)), ("<Default>", None)] {
                let clip = Clip {
                    name: String::new(),
                    tracks: vec![Track { name: String::new(), keep_playing: false, blocks: vec![block(name)], extra: [0, 0] }],
                    local_player_clip_ent_index: -1,
                };
                let group = ClipGroup { clips: vec![clip], triggers: vec![ClipTrigger { coords: vec![[1, 0, 0]], ..Default::default() }] };
                let mut run = run_of(tmf_gbx::MediaClips { in_game: Some(group), ..Default::default() });
                let mut tick = |x: f32, dt: f32| {
                    let t = Tick { end_replay: false, ..end_replay_tick(dt, glam::Vec3::new(x, 1.0, 1.0)) };
                    assert!(run.update(None, &t).is_none(), "a race camera is no free pose");
                    run.game_camera()
                };
                assert_eq!(tick(10.0, 0.01), None, "before the zone");
                assert_eq!(tick(40.0, 0.01), want, "{name}: inside the zone");
                assert_eq!(tick(80.0, 2.0), want, "{name}: the clip runs on after the zone");
                assert_eq!(tick(80.0, 1.5), None, "{name}: over");
            }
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
            let mut run = MediaRun::load(&dir.join(format!("{track}.Challenge.Gbx")), false).expect("track has clips");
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
    use super::Tick;
    use std::path::Path;
    use tmf_scene::CameraPose;

    pub struct MediaRun;

    impl MediaRun {
        pub fn load(_: &Path, _: bool) -> Option<MediaRun> {
            None
        }
        pub fn start(&mut self) {}
        pub fn intro_active(&self) -> bool {
            false
        }
        pub fn restarted(&mut self, _: u64) {}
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
