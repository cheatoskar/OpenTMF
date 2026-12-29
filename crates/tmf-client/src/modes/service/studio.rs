//! Pictures of a race without a window, drawn by the ways of a frame of the game: cars, portals, guns, modes, race cameras.
//! Left out: the smoke and marks of the tyres, sparks, and everything of the screen in front of the track.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Quat, Vec3};
use tmf_render::{DynamicObject, SceneRenderer, TextureSource};
use tmf_scene::{RaceCamera, RenderScene, SimSnapshot, Simulation};

use super::drive::Race;
use crate::camera::{self, CamMode, Camera};
use crate::interp::{InterpolatedCar, interpolate};
use crate::modes::portal::view::{self as portal_view, Cuts};
use crate::sicht::{self, Sight};
use crate::sim_thread::{Frame, SimView, cam_index};
use crate::{body_tilt_enabled, session};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Eye {
    Free { from: Vec3, to: Vec3, fov: f32 },
    /// A race camera of this car.
    Of(usize, RaceCamera),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    Start,
    /// Of the race, in milliseconds.
    At(u64),
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub eye: Eye,
    pub when: When,
    /// How far gates and lifts are open, whatever the rules say.
    pub open: Option<f32>,
}

pub struct Studio {
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    set: tmf_pak::PackSet,
    textures: Arc<dyn TextureSource>,
}

impl Studio {
    pub fn open(packs: &Path) -> Result<Studio, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).map_err(|e| format!("no graphics card: {e}"))?;
        let wanted = wgpu::DeviceDescriptor { required_features: tmf_render::wanted_features(&adapter), required_limits: tmf_render::wanted_limits(&adapter), ..Default::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&wanted)).map_err(|e| format!("graphics card: {e}"))?;
        let set = tmf_pak::PackSet::open(packs).map_err(|e| format!("game data: {e}"))?;
        let textures = tmf_render::pak::PakTextureSource::open(packs).map_err(|e| format!("textures: {e}"))?;
        Ok(Studio { adapter, device, queue, set, textures: Arc::new(textures) })
    }

    /// The track of a race with everything that stands on it. As `session::load` and `App::begin_race`, with neutral light:
    /// a lightmap takes minutes.
    pub fn stage(&self, track: &Path, scene: &RenderScene, race: &mut Race, (w, h): (u32, u32)) -> Result<Stage, String> {
        let sim = &race.cars[0].sim;
        let extras = sim.render_scene_extras().map_err(|e| e.to_string())?;
        let model = sim.car_model().map_err(|e| format!("car model: {e}"))?;
        let mood = std::fs::read(track).ok().and_then(|b| tmf_mood::read::read_mood_for_file(&self.set, &b).ok()).map(|m| m.1);
        let textures = session::dressed(self.textures.clone(), track, scene);
        let mut renderer = SceneRenderer::new(&self.device, &self.queue, tmf_render::OFFSCREEN_FORMAT, Default::default(), Some(&self.adapter));
        renderer.resize(w, h);
        renderer.set_time(Some(100.0));
        let gpu = crate::gfx::load_into(&mut renderer, scene, extras.as_ref(), None, mood.as_ref(), textures, model.as_ref(), None).0;
        race.sicht.load_shapes(&mut renderer);
        race.modes.iter_mut().for_each(|m| m.load_shapes(&mut renderer));
        Ok(Stage { renderer, gpu, size: (w, h), watchers: Vec::new() })
    }
}

/// One race camera that is followed from tick to tick: it goes through portals after its car.
struct Watcher {
    car: usize,
    of: RaceCamera,
    view: SimView,
    camera: Camera,
    sight: Sight,
}

pub struct Stage {
    renderer: SceneRenderer,
    gpu: crate::gfx::TrackGpu,
    size: (u32, u32),
    watchers: Vec<Watcher>,
}

fn frame(sim: &dyn Simulation, snap: &SimSnapshot) -> Arc<Frame> {
    Arc::new(Frame::capture(sim, snap.clone()))
}

fn shown(view: &SimView) -> InterpolatedCar {
    let mut car = InterpolatedCar::default();
    interpolate(&view.prev, &view.curr, 1.0, &mut car);
    car
}

impl Stage {
    /// Before the first tick of the plans, for every camera that is asked for.
    pub fn follow(&mut self, race: &Race, seat: Vec3, shots: &[Shot]) {
        for s in shots {
            let Eye::Of(car, of) = s.eye else { continue };
            let Some(c) = race.cars.get(car).filter(|_| self.watchers.iter().all(|w| (w.car, w.of) != (car, of))) else { continue };
            let mut camera = Camera::new();
            camera.set_mode(CamMode::Race(of));
            self.watchers.push(Watcher { car, of, view: SimView::still(frame(&*c.sim, &c.now)), camera, sight: Sight::new(seat, c.jumps.clone(), race.sicht.shared()) });
        }
        self.look(race);
    }

    /// After every tick that a later picture of a race camera depends on.
    pub fn tick(&mut self, race: &mut Race) {
        for w in &mut self.watchers {
            let c = &race.cars[w.car];
            w.view.prev = std::mem::replace(&mut w.view.curr, frame(&*c.sim, &c.now));
            w.sight.refreshed(&mut w.view, &mut w.camera);
        }
        self.look(race);
        // What the modes show for a moment begins when it happens, not with the next picture.
        self.draw_modes(race, &mut vec![Vec::new(); race.cars.len()]);
    }

    fn look(&mut self, race: &Race) {
        for w in &mut self.watchers {
            let car = shown(&w.view);
            let (at, rotation) = (Vec3::from_array(car.car.position), Quat::from_array(car.car.rotation));
            let pose = if w.of == camera::CAM3_INTERNAL {
                let body = self.gpu.car.as_ref().map_or(Mat4::IDENTITY, |c| c.body_matrix(car.tilt.filter(|_| body_tilt_enabled())));
                let spinning = race.modes.as_ref().is_some_and(|m| m.spinning(w.car));
                Some(w.sight.seat_pose(&car.car, body, spinning, 0.01).unwrap_or_else(|| camera::internal_pose(at, rotation)))
            } else {
                car.cams[cam_index(w.of)]
            };
            pose.iter().for_each(|p| w.camera.set_race_pose(p));
            w.sight.turn(&mut w.camera, at, 0.01, 1);
        }
    }

    fn draw_modes(&self, race: &mut Race, views: &mut [Vec<DynamicObject>]) {
        let (now, cars) = (race.moment(), race.cars.iter().map(|c| c.now.car).collect::<Vec<_>>());
        let Some(m) = &mut race.modes else { return };
        for (k, c) in race.cars.iter().enumerate() {
            m.set_ticks(k, c.now.tick, c.now.tick, 1.0);
        }
        m.frame(now, 1.0, &cars.iter().collect::<Vec<_>>(), views);
    }

    /// PNG, and what is to be seen.
    pub fn picture(&mut self, race: &mut Race, shot: &Shot) -> Result<(Vec<u8>, String), String> {
        let (w, h) = self.size;
        let aspect = w as f32 / h as f32;
        let (viewer, watcher) = match shot.eye {
            Eye::Free { .. } => (0, None),
            Eye::Of(car, of) => (car, Some(self.watchers.iter().find(|w| (w.car, w.of) == (car, of)).ok_or("there is no such car")?)),
        };
        let camera = match (shot.eye, watcher) {
            (_, Some(w)) => tmf_render::Camera { view: w.camera.view(), proj: w.camera.proj(aspect), position: w.camera.pos },
            (Eye::Free { from, to, fov }, _) => tmf_render::Camera::look_at(from, to, fov, aspect, 0.1, 5000.0),
            _ => return Err("there is no such camera".into()),
        };
        let inside = watcher.is_some_and(|w| w.of == camera::CAM3_INTERNAL);
        if let Some(open) = shot.open {
            race.modes.iter_mut().for_each(|m| m.show(open));
        }
        let (mut cuts, mut views) = (Cuts::new(), vec![Vec::new(); race.cars.len()]);
        let free = Camera::new();
        for (k, c) in race.cars.iter().enumerate() {
            let frame = frame(&*c.sim, &c.now);
            let mut car = InterpolatedCar::default();
            interpolate(&frame, &frame, 1.0, &mut car);
            let (out, tilt) = (&mut views[viewer], car.tilt.filter(|_| body_tilt_enabled()));
            let first = out.len();
            match &self.gpu.car {
                Some(m) if inside && k == viewer && sicht::seat_on() => m.objects_inside(&car.car, car.wheels, tilt, out),
                Some(m) if !(inside && k == viewer) => m.objects_tilted(&car.car, car.wheels, tilt, [1.0; 4], out),
                _ => {}
            }
            if car.in_portal {
                portal_view::draw_halves(&race.sicht.shared(), &car.car, first, out, &mut cuts);
            }
            // Of another car the gun looks ahead.
            let looks = watcher.filter(|_| k == viewer).map_or(&free, |w| &w.camera);
            race.sicht.gun(k, looks, &car.car, k == viewer, race.moment(), out, &mut cuts);
        }
        self.draw_modes(race, &mut views);
        let out = std::mem::take(&mut views[viewer]);
        self.renderer.set_cuts(cuts);
        let portals = race.sicht.frame(&[viewer]);
        crate::fx::ClientFx::draw_all(&mut [], &mut self.renderer, &camera, race.modes.as_ref().and_then(|m| m.puffs()));
        let mut rgba = Vec::new();
        // The first rounds ask for textures and wake the sun, the shadows and the reflections.
        for _ in 0..12 {
            portal_view::draw(&mut self.renderer, &portals, 0, &camera, &out);
            rgba = self.renderer.capture(&camera, &out)?.2;
            self.renderer.wait_for_textures(Duration::from_secs(20));
        }
        let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut png = std::io::Cursor::new(Vec::new());
        image::write_buffer_with_format(&mut png, &rgb, w, h, image::ExtendedColorType::Rgb8, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        let ahead = -camera.view.inverse().z_axis.truncate();
        let mut text = format!("{:.2} s of the race, seen from {:.1} towards {:.2}", race.cars[viewer].now.race_time_ms as f32 / 1000.0, camera.position, ahead.normalize_or_zero());
        for (k, c) in race.cars.iter().enumerate() {
            text += &format!("; car {} at {:.1}", k + 1, c.at());
        }
        Ok((png.into_inner(), text))
    }
}
