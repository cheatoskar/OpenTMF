//! Hooks of the experiments `firstperson` and `portal` in the client: who looks where, the view from the driver's seat,
//! aiming and placing portals. The maths is in `look.rs` and `portal.rs`.

use super::{App, Phase};
use crate::camera::{self, CamMode, Camera};
use crate::experiment;
use crate::input::{self, Pad};
use crate::look::{self, Look, LookInput};
use crate::portal::{self, Portal, World};
use crate::portal_gun;
use crate::portal_sim::{Jumps, PortalSim, Shared, lock};
use crate::portal_view::{self, Aim, PortalFrame};
use crate::sim_thread::SimView;
use crate::split::{Device, MAX_PLAYERS, Match};
use glam::{Mat4, Quat, Vec3};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tmf_modes::portals::{Answer, Board, Change, Gate};
use tmf_render::{DynamicObject, SceneRenderer};
use tmf_scene::{CameraPose, CarState, Mode, RenderScene, Simulation};
use tmf_menu::screens::Crosshair;
use tmf_ui::Screen;
use winit::event::{DeviceEvent, ElementState, MouseButton, WindowEvent};
use winit::keyboard::KeyCode;

/// Held while aiming: the view comes this much closer. The game has the key for the chat, which a race alone has not.
const ZOOM_KEY: KeyCode = KeyCode::KeyC;
const ZOOM: f32 = 3.0;
/// Time constant of going there (s).
const ZOOM_EASE: f32 = 0.05;

pub fn seat_on() -> bool {
    experiment::on("firstperson")
}

pub fn portals_on() -> bool {
    experiment::on("portal")
}

fn look_on() -> bool {
    seat_on() || portals_on()
}

/// Looking around and the seat of one player.
#[derive(Default)]
pub struct Sight {
    pub input: LookInput,
    look: Look,
    /// How close the view is beyond its normal field; 0: not at all.
    closer: f32,
    /// Eye in car coordinates, and where it was drawn from last.
    seat: Vec3,
    eye: Vec3,
    steady: look::Steady,
    jumps: Jumps,
    jumps_seen: u64,
    portals: Shared,
    /// Camera and run the look belongs to.
    of: Option<(CamMode, u64)>,
    /// The car of a recorded race, which also jumps where another attempt begins.
    recorded: bool,
}

impl Sight {
    fn new(seat: Vec3, jumps: Jumps, portals: Shared) -> Sight {
        Sight { seat, jumps, portals, ..Default::default() }
    }

    /// After `SimView::refresh` with a new snapshot; `true` if the car went through a portal.
    pub fn refreshed(&mut self, view: &mut SimView, cam: &mut Camera) -> bool {
        if !(portals_on() || self.recorded) || !self.jumps.join(view, &mut self.jumps_seen) {
            return false;
        }
        cam.snap_chase();
        self.steady.drop_hold();
        true
    }

    pub fn jumps(&self) -> Jumps {
        self.jumps.clone()
    }

    /// Camera 3 from the driver's seat; `None` leaves the game's internal camera. `spinning`: the car turns after a hit.
    pub fn seat_pose(&mut self, car: &CarState, body: Mat4, spinning: bool, dt: f32) -> Option<CameraPose> {
        if !seat_on() {
            return None;
        }
        let rotation = self.steady.rotation(Quat::from_array(car.rotation).normalize(), spinning, dt).to_array();
        let pose = look::seat_pose(&CarState { rotation, ..*car }, self.seat, body);
        self.eye = Vec3::from_array(pose.position);
        Some(pose)
    }

    /// The driver's view is on screen (not a clip or the car from outside): the driver's own head is left out.
    pub fn seated(&self, cam: &Camera) -> bool {
        seat_on() && cam.shown_mode() == CamMode::Race(camera::CAM3_INTERNAL) && cam.pos.distance(self.eye) < 0.3
    }

    /// Turns the camera of this frame, once it has its pose.
    pub fn turn(&mut self, cam: &mut Camera, car: Vec3, dt: f32, run: u64) {
        if !look_on() || cam.mode == CamMode::Free {
            return;
        }
        if self.of.replace((cam.shown_mode(), run)) != Some((cam.shown_mode(), run)) {
            self.look = Look::default();
        }
        let inside = cam.shown_mode() == CamMode::Race(camera::CAM3_INTERNAL);
        let aim = if self.input.zoom { ZOOM - 1.0 } else { 0.0 };
        self.closer += (aim - self.closer) * (1.0 - (-dt / ZOOM_EASE).exp());
        if (aim - self.closer).abs() < 0.005 {
            self.closer = aim;
        }
        let zoom = 1.0 + self.closer;
        self.look.update(dt, &LookInput { inside, aim: portals_on(), mouse: self.input.mouse.map(|m| m / zoom), ..self.input });
        self.input = LookInput::default();
        let posed = matches!(cam.shown_mode(), CamMode::Race(_));
        let (eye, rot, fov_deg) = if posed {
            cam.eye_pose()
        } else {
            // `eye_pose` would give a running clip's pose, which replaces this one afterwards.
            (cam.pos, Quat::from_rotation_y(cam.yaw) * Quat::from_rotation_x(-cam.pitch), cam.fov_deg)
        };
        let pose = CameraPose {
            position: eye.to_array(),
            rotation: rot.to_array(),
            forward: (rot * Vec3::Z).to_array(),
            up: (rot * Vec3::Y).to_array(),
            fov_deg,
            near: Some(cam.near),
            far: Some(cam.far),
        };
        let mut turned = self.look.turn(&pose, car, inside);
        if portals_on() && !inside {
            for g in lock(&self.portals).gates() {
                turned.position = portal::pull_camera(&Portal::from(g), Vec3::from_array(turned.position), car + Vec3::Y).to_array();
            }
        }
        cam.zoom = if posed { zoom } else { 1.0 };
        turned.fov_deg = closer_fov(turned.fov_deg, cam.zoom);
        if turned == pose {
            return;
        }
        if posed {
            cam.set_race_pose(&turned);
        } else {
            let f = Vec3::from_array(turned.forward);
            cam.pos = Vec3::from_array(turned.position);
            cam.yaw = f.x.atan2(f.z);
            cam.pitch = f.y.clamp(-1.0, 1.0).asin();
        }
    }
}

/// Field of view (degrees) that shows things `zoom` times as large.
fn closer_fov(fov_deg: f32, zoom: f32) -> f32 {
    if zoom == 1.0 { fov_deg } else { 2.0 * ((fov_deg.to_radians() * 0.5).tan() / zoom).atan().to_degrees() }
}

/// State of both experiments; stays at its default without them.
#[derive(Default)]
pub struct Sicht {
    /// The player at the main camera; players 2..N have theirs in `split::Rider`.
    pub me: Sight,
    /// The mouse turns the view: pointer hidden and held in the window.
    pub captured: bool,
    /// Mouse travel since the last frame (rad).
    mouse: [f32; 2],
    /// Mouse buttons pressed since the last frame.
    clicks: [bool; 2],
    /// The zoom key is held.
    zoom: bool,
    portals: Shared,
    /// The track's own portals, set before the race is loaded.
    fixed: Vec<[Gate; 2]>,
    /// Built on its own thread after the track is loaded.
    world: Arc<OnceLock<World>>,
    /// Where a portal of each player would go now.
    aims: Vec<Option<Aim>>,
    /// The players who aim now, whether or not a portal fits there.
    aiming: Vec<bool>,
    /// Number of the last portal asked for ([`Change::tick`]).
    tick: u32,
    /// How far away a portal can be placed (m).
    reach: f32,
    /// The player at the main camera, for their simulation.
    driver: Arc<AtomicU8>,
    since: Option<Instant>,
    gun: Option<portal_gun::Shapes>,
    /// The last portal each player of this screen placed: which of the two, and when.
    shots: [Option<(u8, Instant)>; MAX_PLAYERS],
    /// Set in a network race.
    net: Option<NetPortals>,
    env: &'static str,
}

/// Portals on their way to and from the server.
#[derive(Default)]
struct NetPortals {
    /// This client's player on the server.
    me: u8,
    out: Vec<Change>,
    /// Received while the track's surfaces were not ready to be asked.
    waiting: Vec<Change>,
}

impl Sicht {
    /// The `portal` lines of the track that is about to be loaded (`tmf_modes::objects::Course::portals`).
    pub fn track_portals(&mut self, lines: &[String]) {
        self.fixed = tmf_modes::portals::parse(lines).map_or_else(
            |e| {
                eprintln!("Track: {e}; it runs without its portals");
                Vec::new()
            },
            |all| all,
        );
    }

    /// The race runs on a server where this client drives as player `me`. Call after [`Self::begin`].
    pub fn online(&mut self, me: u8) {
        self.net = Some(NetPortals { me, ..Default::default() });
        self.driver.store(me, Ordering::Relaxed);
    }

    /// The next race on the same track begins without the portals of the last one.
    pub fn clear_placed(&mut self) {
        lock(&self.portals).clear();
        if let Some(n) = self.net.as_mut() {
            n.waiting.clear();
        }
    }

    /// Requests for the server since the last call.
    pub fn take_placed(&mut self) -> Vec<Change> {
        self.net.as_mut().map(|n| std::mem::take(&mut n.out)).unwrap_or_default()
    }

    /// What the server said about any player's portals.
    pub fn received(&mut self, c: Change) {
        // Two for each player, more is no honest server.
        if let Some(n) = self.net.as_mut().filter(|n| n.waiting.len() < 256) {
            n.waiting.push(c);
            self.take_received();
        }
    }

    /// A stranger's portal with no surface behind it is not believed; the slot is empty then.
    fn take_received(&mut self) {
        let (Some(n), Some(world)) = (&mut self.net, self.world.get()) else { return };
        let mut board = lock(&self.portals);
        for mut c in n.waiting.drain(..) {
            if c.owner != n.me {
                c.gate = c.gate.filter(|g| portal::has_surface(world, &Portal::from(*g)));
            }
            board.apply(&c, Some(n.me));
        }
    }

    /// Player `k` of this screen places a portal. It stands at once; a server may take it back.
    fn place(&mut self, k: usize, slot: u8, at: &Portal, car: [f32; 3]) {
        if let Some(s) = self.shots.get_mut(k) {
            *s = Some((slot, Instant::now()));
        }
        self.tick += 1;
        let now_ms = self.since.get_or_insert_with(Instant::now).elapsed().as_millis() as u64;
        let c = Change { owner: self.owner(k), slot, tick: self.tick, gate: Some(at.gate()) };
        if let (Answer::All(c), Some(n)) = (lock(&self.portals).ask(&c, car, now_ms, |_| true), &mut self.net) {
            n.out.push(c);
        }
    }

    /// The owner number of player `k` of this screen.
    fn owner(&self, k: usize) -> u8 {
        self.net.as_ref().map_or(k as u8, |n| n.me)
    }

    fn aim(&self, k: usize, at: Portal) -> Aim {
        let (owner, gate) = (self.owner(k), at.gate());
        let board = lock(&self.portals);
        Aim { at, color: portal_view::player_look(owner).0[0], taken: (0..2).all(|slot| board.taken(owner, slot, &gate)) }
    }

    /// The crosshair of player `k` of this screen; `None` while they cannot aim.
    pub fn crosshair(&self, k: usize) -> Option<Crosshair> {
        self.aiming.get(k).copied().filter(|on| *on)?;
        let (owner, board) = (self.owner(k), lock(&self.portals));
        let stands = board.placed().find(|(o, _)| *o == owner).map_or([false; 2], |(_, g)| g.map(|g| g.is_some()));
        let fits = self.aims.get(k).copied().flatten().is_some_and(|a| !a.taken);
        board.fixed().is_empty().then(|| Crosshair { colors: portal_view::player_look(owner).0, stands, fits })
    }

    /// The portals of the race [`Self::begin`] started, for what flies through them.
    pub fn shared(&self) -> Shared {
        self.portals.clone()
    }

    /// A new race on `scene`, driven by `sim`.
    pub fn begin(&mut self, env: &'static str, scene: &RenderScene, sim: Box<dyn Simulation>) -> Box<dyn Simulation> {
        if !look_on() {
            return sim;
        }
        let options = crate::experiment::options().portal;
        // The shapes are in the renderer already.
        *self = Sicht { captured: self.captured, fixed: std::mem::take(&mut self.fixed), env, reach: options.reach(), gun: self.gun.take(), ..Default::default() };
        if portals_on() && sim.mode() == Mode::Live {
            let fixed = std::mem::take(&mut self.fixed);
            // Only placing portals needs the world.
            if fixed.is_empty() {
                let (triangles, world) = (portal::Triangles::of(scene), self.world.clone());
                std::thread::spawn(move || {
                    let _ = world.set(World::build(triangles));
                });
            }
            let mut board = Board::new(fixed).with_options(&options);
            for (slot, p) in (0..).zip(fixed_portals()) {
                self.tick += 1;
                if let Some(p) = p {
                    board.apply(&Change { owner: 0, slot, tick: self.tick, gate: Some(p.gate()) }, None);
                }
            }
            *lock(&self.portals) = board;
        }
        let (sim, me) = self.sight(sim, self.driver.clone());
        self.me = me;
        sim
    }

    /// The driver's seats for a race that began without them: First Person is switched on on the way.
    pub fn seats<'a>(&mut self, env: &'static str, others: impl Iterator<Item = &'a mut Sight>) {
        self.env = env;
        let seat = look::seat(env);
        self.me.seat = seat;
        others.for_each(|s| s.seat = seat);
    }

    /// A recorded race is shown; its car goes through portals as `jumps` says.
    pub fn watch(&mut self, env: &'static str, jumps: Jumps) {
        *self = Sicht { captured: self.captured, fixed: std::mem::take(&mut self.fixed), env, gun: self.gun.take(), ..Default::default() };
        *lock(&self.portals) = Board::new(std::mem::take(&mut self.fixed));
        self.me = Sight { recorded: true, ..Sight::new(look::seat(env), jumps, self.portals.clone()) };
    }

    /// Player `k` of this screen, from 1 on.
    pub fn player(&self, sim: Box<dyn Simulation>, k: usize) -> (Box<dyn Simulation>, Sight) {
        self.sight(sim, Arc::new(AtomicU8::new(k as u8)))
    }

    fn sight(&self, sim: Box<dyn Simulation>, driver: Arc<AtomicU8>) -> (Box<dyn Simulation>, Sight) {
        let seat = look::seat(self.env);
        if !portals_on() || sim.mode() != Mode::Live {
            return (sim, Sight::new(seat, Jumps::default(), self.portals.clone()));
        }
        let (sim, jumps) = PortalSim::new(sim, self.portals.clone(), driver);
        (Box::new(sim), Sight::new(seat, jumps, self.portals.clone()))
    }

    /// Turns the camera of the player at the main camera.
    pub fn turn_main(&mut self, pad: &mut Pad, split: Option<&Match>, cam: &mut Camera, car: [f32; 3], dt: f32, run: u64) {
        let device = split.and_then(|m| m.setup.devices.first().copied());
        let has_mouse = split.is_none_or(|m| mouse_player(&m.setup.devices) == Some(0));
        self.me.input = self.input(pad, device, has_mouse);
        self.me.turn(cam, Vec3::from_array(car), dt, run);
    }

    /// Look input of the player with `device` (`None`: the only player, who has every device).
    pub fn input(&self, pad: &mut Pad, device: Option<Device>, has_mouse: bool) -> LookInput {
        if !look_on() {
            return LookInput::default();
        }
        let stick = match device {
            None => pad.look(None),
            Some(Device::Pad(id)) => pad.look(Some(id)),
            Some(_) => [0.0; 2],
        };
        LookInput { stick, mouse: if has_mouse { self.mouse } else { [0.0; 2] }, zoom: has_mouse && self.zoom, ..Default::default() }
    }

    pub fn end_frame(&mut self) {
        self.mouse = [0.0; 2];
    }

    /// After every load of a track, which drops the meshes of the one before.
    pub fn load_shapes(&mut self, scene: &mut SceneRenderer) {
        self.gun = portals_on().then(|| portal_gun::Shapes::load(scene)).flatten();
    }

    /// The portal guns of `players` as player `viewer` sees them. The light has the colour of the last portal.
    pub fn guns(&self, players: &[(&Camera, &CarState)], viewer: usize, now: Instant, out: &mut Vec<DynamicObject>) {
        let Some(gun) = &self.gun else { return };
        for (k, (cam, car)) in players.iter().enumerate() {
            let shot = self.shots.get(k).copied().flatten();
            let color = portal_view::player_look(self.owner(k)).0[usize::from(shot.map_or(0, |s| s.0))];
            let kick = portal_gun::kick(shot.map(|s| s.1), now);
            let (eye, rot, _) = cam.eye_pose();
            // A clip shows the car from outside in camera 3 too.
            let inside = cam.shown_mode() == CamMode::Race(camera::CAM3_INTERNAL) && eye.distance(Vec3::from_array(car.position)) < 3.0;
            let at = if inside && k == viewer {
                portal_gun::unzoomed(portal_gun::held(eye, rot, kick), eye, rot, cam.zoom)
            } else {
                let looks = matches!(cam.shown_mode(), CamMode::Race(_)) && !cam.intro_active();
                portal_gun::mounted(car, looks.then(|| rot * Vec3::Z), kick)
            };
            gun.push(at, color, out);
        }
    }

    /// The guns on the cars of a recorded race, which does not know where their drivers looked. `skip`: seen from inside.
    pub fn recorded_guns<'a>(&self, cars: impl Iterator<Item = &'a CarState>, skip: Option<usize>, out: &mut Vec<DynamicObject>) {
        let Some(gun) = &self.gun else { return };
        for (k, car) in cars.enumerate().filter(|(k, _)| Some(*k) != skip) {
            gun.push(portal_gun::mounted(car, None, 0.0), portal_view::player_look(k as u8).0[0], out);
        }
    }

    /// What the renderer draws for the views of the players `shown`; none without a race.
    pub fn frame(&self, shown: &[usize]) -> PortalFrame {
        if !portals_on() {
            return PortalFrame::default();
        }
        let doors = if shown.is_empty() { Vec::new() } else { portal_view::doors(&lock(&self.portals)) };
        PortalFrame {
            on: true,
            doors,
            aims: shown.iter().map(|k| self.aims.get(*k).copied().flatten()).collect(),
        }
    }
}

/// The player the mouse belongs to: the one on the keyboard, on a shared keyboard its first one.
pub fn mouse_player(devices: &[Device]) -> Option<usize> {
    [Device::Keyboard, Device::Wasd, Device::Arrows].iter().find_map(|d| devices.iter().position(|x| x == d))
}

/// `TMF_PORTALS=x,y,z,nx,ny,nz;x,y,z,nx,ny,nz`: both portals of player 1 from the start, for automated runs.
fn fixed_portals() -> [Option<Portal>; 2] {
    std::env::var("TMF_PORTALS").map(|v| parse_portals(&v)).unwrap_or_default()
}

fn parse_portals(text: &str) -> [Option<Portal>; 2] {
    let mut all = text.split(';').map(|p| {
        let v: Vec<f32> = p.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let [x, y, z, nx, ny, nz] = v[..] else { return None };
        let n = Vec3::new(nx, ny, nz);
        Some(Portal::new(Vec3::new(x, y, z), n, if n.normalize_or(Vec3::Y).y.abs() < 0.7 { Vec3::Y } else { Vec3::Z }))
    });
    [all.next().flatten(), all.next().flatten()]
}

impl App {
    /// Once per frame: whether the mouse turns the view now. `menu`: a menu takes the pointer.
    pub(super) fn look_capture(&mut self, menu: bool) {
        if !look_on() && !self.sicht.captured {
            return;
        }
        // A key the player gave to something else keeps doing that.
        self.sicht.zoom = self.sicht.captured
            && portals_on()
            && self.keys.is_held(ZOOM_KEY)
            && self.keys.map().actions(ZOOM_KEY).all(|a| a == input::Action::ToggleChat)
            && !matches!(&self.phase, Phase::Race(r) if r.split.as_deref().is_some_and(|m| m.setup.devices.contains(&Device::Wasd)));
        let mine = match &self.phase {
            Phase::Race(r) => {
                r.mode == Mode::Live
                    && !r.watching
                    && !r.paused
                    && r.split.as_deref().is_none_or(|m| !m.spectator_shown() && mouse_player(&m.setup.devices).is_some())
            }
            _ => false,
        };
        let want = mine
            && look_on()
            && !menu
            && self.focused
            && self.ui.screen == Screen::Race
            && self.camera.mode != CamMode::Free
            && !self.photo.hides_hud()
            && !self.args.automated();
        if want == self.sicht.captured && (!want || self.grab_state.wanted()) {
            return;
        }
        self.sicht.captured = want;
        self.sicht.end_frame();
        if want || self.camera.mode != CamMode::Free {
            self.want_grab(want);
        } else {
            // The free camera's pointer is visible.
            self.apply_grab();
        }
    }

    /// Mouse travel for the view; `false`: not taken.
    pub(super) fn look_mouse(&mut self, event: &DeviceEvent) -> bool {
        let DeviceEvent::MouseMotion { delta } = event else { return false };
        if !self.sicht.captured || !self.grabbed || !self.focused {
            return false;
        }
        let height = self.gfx.as_ref().map_or(1080.0, |g| g.window.inner_size().height.max(1) as f32);
        self.sicht.mouse[0] += delta.0 as f32 / height * look::MOUSE_TURN;
        self.sicht.mouse[1] += delta.1 as f32 / height * look::MOUSE_TURN;
        true
    }

    /// While the mouse turns the view, its buttons place portals and the hidden pointer touches nothing.
    pub(super) fn look_pointer(&mut self, event: &WindowEvent) -> bool {
        if !self.sicht.captured {
            return false;
        }
        match event {
            WindowEvent::MouseInput { state, button, .. } => {
                let i = match button {
                    MouseButton::Left => 0,
                    MouseButton::Right => 1,
                    _ => return true,
                };
                self.sicht.clicks[i] |= *state == ElementState::Pressed;
                true
            }
            WindowEvent::CursorMoved { .. } => true,
            _ => false,
        }
    }

    /// Aims with this frame's cameras and places the portals the players asked for.
    pub(super) fn update_portals(&mut self) {
        if !portals_on() {
            return;
        }
        self.sicht.take_received();
        let clicks = std::mem::take(&mut self.sicht.clicks);
        self.sicht.aims.clear();
        self.sicht.aiming.clear();
        let Phase::Race(race) = &self.phase else { return };
        let menu = self.driving_blocked();
        let split = race.split.as_deref();
        let players = split.map_or(1, |m| m.riders.len() + 1);
        for k in 0..players {
            let device = split.and_then(|m| m.setup.devices.get(k).copied());
            let mut press = match device {
                None => self.pad.take_portal(None),
                Some(Device::Pad(id)) => self.pad.take_portal(Some(id)),
                Some(_) => [false; 2],
            };
            if split.is_none_or(|m| mouse_player(&m.setup.devices) == Some(k)) {
                press = [press[0] || clicks[0], press[1] || clicks[1]];
            }
            let rider = k.checked_sub(1).and_then(|j| split.and_then(|m| m.riders.get(j)));
            let (cam, car) = rider.map_or((&self.camera, &self.interp.car), |r| (&r.camera, &r.interp.car));
            let free = cam.mode == CamMode::Free || split.is_some_and(|m| m.spectator_full);
            let busy = menu || race.mode != Mode::Live || race.watching || free || cam.intro_active();
            let aim = self.sicht.world.get().filter(|_| !busy).and_then(|w| {
                let (eye, rot, _) = cam.eye_pose();
                // From outside the view passes the car first.
                let skip = if cam.shown_mode() == CamMode::Race(camera::CAM3_INTERNAL) { 0.0 } else { eye.distance(Vec3::from_array(car.position)) };
                portal::place(w, eye, rot * Vec3::Z, skip, self.sicht.reach)
            });
            if let Some(p) = &aim {
                let car = car.position;
                for i in (0..2).filter(|i| press[*i]) {
                    self.sicht.place(k, i as u8, p, car);
                }
            }
            let aim = aim.map(|p| self.sicht.aim(k, p));
            self.sicht.aims.push(aim);
            self.sicht.aiming.push(!busy);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mouse_belongs_to_the_keyboard_player() {
        assert_eq!(mouse_player(&[Device::Pad(0), Device::Keyboard]), Some(1));
        assert_eq!(mouse_player(&[Device::Arrows, Device::Wasd]), Some(1));
        assert_eq!(mouse_player(&[Device::Pad(0), Device::Arrows]), Some(1));
        assert_eq!(mouse_player(&[Device::Pad(0), Device::Pad(1)]), None);
    }

    #[test]
    fn a_closer_look_shows_everything_larger() {
        assert_eq!(closer_fov(75.0, 1.0), 75.0);
        let size = |fov: f32| 1.0 / (fov.to_radians() * 0.5).tan();
        assert!((size(closer_fov(75.0, 3.0)) / size(75.0) - 3.0).abs() < 1e-4);
    }

    #[test]
    fn portals_from_the_environment() {
        let [a, b] = parse_portals("1,2,3,0,0,-1; 4,5,6,0,1,0");
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!((a.center, a.normal, a.up), (Vec3::new(1.0, 2.0, 3.0), Vec3::NEG_Z, Vec3::Y));
        assert_eq!((b.normal, b.up), (Vec3::Y, Vec3::Z));
        assert_eq!(parse_portals("1,2;"), [None, None]);
    }

    #[test]
    fn portals_of_the_track_rule_out_placing_and_a_bad_line_drops_them_all() {
        let mut s = Sicht::default();
        s.track_portals(&["portal 1 0 2 30 0 0 -1 0 1 0".into(), "portal 1 500 2 0 1 0 0 0 1 0".into()]);
        assert_eq!(s.fixed.len(), 1);
        let p = Portal::new(Vec3::new(9.0, 9.0, 9.0), Vec3::Y, Vec3::Z);
        *lock(&s.portals) = Board::new(s.fixed.clone());
        s.place(0, 0, &p, [0.0; 3]);
        let count = |s: &Sicht| {
            let board = lock(&s.portals);
            (board.pairs().count(), board.gates().count())
        };
        assert_eq!(count(&s), (1, 2));
        s.track_portals(&["portal 1 0 2 30 0 0 -1 0 1 0".into()]);
        assert!(s.fixed.is_empty());
    }

    #[test]
    fn each_player_of_the_screen_places_an_own_pair() {
        let mut s = Sicht::default();
        let at = |x: f32| Portal::new(Vec3::new(x, 0.0, 0.0), Vec3::Y, Vec3::Z);
        for (k, slot, x) in [(0, 0, 0.0), (0, 1, 20.0), (1, 0, 40.0), (1, 1, 1.0)] {
            s.place(k, slot, &at(x), [0.0; 3]);
        }
        let placed: Vec<_> = lock(&s.portals).placed().map(|(o, p)| (o, p.map(|g| g.is_some()))).collect();
        assert_eq!(placed, [(0, [true, true]), (1, [true, false])], "not on top of a stranger's one");
        assert!(s.aim(1, at(1.0)).taken && !s.aim(0, at(1.0)).taken && !s.aim(1, at(41.0)).taken);
        assert!(s.aim(0, at(90.0)).color != s.aim(1, at(90.0)).color);
        assert!(s.take_placed().is_empty(), "no server, nothing to send");
    }

    #[test]
    fn online_the_server_has_the_last_word() {
        let mut s = Sicht::default();
        s.online(5);
        let at = |x: f32| Portal::new(Vec3::new(x, 0.0, 0.0), Vec3::Y, Vec3::Z);
        s.place(0, 0, &at(0.0), [0.0; 3]);
        let sent = s.take_placed();
        assert_eq!((sent.len(), sent[0].owner), (1, 5));
        assert_eq!(lock(&s.portals).gates().count(), 1, "it stands at once");
        s.received(Change { gate: None, ..sent[0] });
        s.received(Change { owner: 2, slot: 0, tick: 1, gate: Some(at(50.0).gate()) });
        assert_eq!(lock(&s.portals).gates().count(), 1, "waits for the surfaces");
        let _ = s.world.set(World::build(portal::Triangles::of(&RenderScene::default())));
        s.take_received();
        assert_eq!(lock(&s.portals).gates().count(), 0, "refused, and a stranger's portal in the air");
    }
}
