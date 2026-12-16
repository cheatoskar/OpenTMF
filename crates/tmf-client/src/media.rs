//! MediaTracker clips during a race: the intro before the start, in-game clips fired by zones, the end-race clip
//! after the finish, and the clip a replay carries. Camera and shake go to the camera, fades, colour correction,
//! bloom and overlays to the renderer (`fx`); text blocks are not drawn.

/// Block size of the environments in metres (all TMF environments share it), for trigger cells.
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
pub const CELL: [f32; 3] = [32.0, 8.0, 32.0];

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
    use super::{CELL, Tick};
    use std::path::Path;
    use tmf_media::{Camera, ClipSource, Pose, Session};
    use tmf_scene::CameraPose;

    pub struct MediaRun {
        session: Session,
        replay: bool,
        run_id: u64,
        /// A clip was fed to the audio engine and has not been stopped there yet.
        sounding: bool,
        /// Effects and camera shake of the frame `update` evaluated last (`None`: no clip plays).
        fx: Option<tmf_render::MediaFx>,
        shake: Option<([f32; 3], [f32; 3])>,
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
            usable.then(|| MediaRun { session: Session::new(clips, CELL), replay, run_id: 0, sounding: false, fx: None, shake: None })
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
            }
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
            let player = Some(Pose { position: t.car_position, rotation: t.car_rotation });
            self.feed_audio(sound, player);
            let frame = self.session.frame(player);
            self.fx = frame.as_ref().map(tmf_render::MediaFx::from_frame);
            self.shake = frame.as_ref().and_then(|f| f.shake).map(|s| (s.offset, s.angles));
            match frame?.camera? {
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
