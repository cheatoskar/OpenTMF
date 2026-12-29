//! Hooks of the experiments `firstperson` and `portal` in the client: who looks where, the view from the driver's seat,
//! aiming and placing portals. The maths is in `look.rs` and `portal.rs`.

use super::{App, Phase};
use crate::camera::{self, CamMode, Camera};
use crate::experiment;
use crate::input::{self, Pad};
use crate::interp::InterpolatedCar;
use crate::look::{self, Look, LookInput};
use crate::modes::portal::{self, Portal, World};
use crate::modes::portal::gun as portal_gun;
use crate::modes::portal::sim::{Jumps, PortalSim, Shared, lock, moved_pose};
use crate::modes::portal::view::{self as portal_view, Aim, Cuts, PortalFrame};
use crate::sim_thread::SimView;
use crate::split::{Device, MAX_PLAYERS, Match};
use glam::{Mat4, Quat, Vec3};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use tmf_modes::portals::{Answer, Board, Change, Gate, Refused};
use tmf_render::{DynamicObject, SceneRenderer};
use tmf_scene::{CameraPose, CarState, Mode, RenderScene, Simulation};
use tmf_menu::screens::Crosshair;
use tmf_ui::Screen;
use tmf_ui::player_keys::PlayerAction;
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

/// How far a car is in front of a portal when the view no longer follows it through (m).
const FOLLOWED: f32 = 40.0;

fn look_on() -> bool {
    seat_on() || portal::on()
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
    /// The car stands in a portal, and the pair it stands in or stood in last: the eye may still be on the other side.
    in_portal: bool,
    through: Option<(Portal, Portal)>,
}

impl Sight {
    pub(crate) fn new(seat: Vec3, jumps: Jumps, portals: Shared) -> Sight {
        Sight { seat, jumps, portals, ..Default::default() }
    }

    /// After `SimView::refresh` with a new snapshot; `true` if the car went through a portal.
    pub fn refreshed(&mut self, view: &mut SimView, cam: &mut Camera) -> bool {
        if !(portal::on() || self.recorded) {
            return false;
        }
        let jumped = self.jumps.join(view, &mut self.jumps_seen);
        self.in_portal = view.curr.in_portal;
        if self.in_portal
            && let Some(pair) = portal_view::stands_in(&self.portals, &view.curr.snap.car)
        {
            self.through = Some(pair);
        }
        if !jumped {
            return false;
        }
        cam.snap_chase();
        self.steady.drop_hold();
        self.look.moved();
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
            self.through = None;
        }
        let inside = cam.shown_mode() == CamMode::Race(camera::CAM3_INTERNAL);
        let aim = if self.input.zoom { ZOOM - 1.0 } else { 0.0 };
        self.closer += (aim - self.closer) * (1.0 - (-dt / ZOOM_EASE).exp());
        if (aim - self.closer).abs() < 0.005 {
            self.closer = aim;
        }
        let zoom = 1.0 + self.closer;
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
        self.look.keep(&pose, inside);
        self.look.update(dt, &LookInput { inside, aim: portal::on(), mouse: self.input.mouse.map(|m| m / zoom), ..self.input });
        self.input = LookInput::default();
        let mut turned = self.look.turn(&pose, car, inside);
        self.look.saw(&turned);
        if let Some(m) = self.carried(Vec3::from_array(turned.position), car) {
            turned = moved_pose(&turned, &m);
            self.eye = m.point(self.eye);
        } else if portal::on() && !inside {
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

    /// Takes the eye to its side of the portal the car stands in, or went through a moment ago.
    fn carried(&mut self, eye: Vec3, car: Vec3) -> Option<portal::Rigid> {
        let (a, b) = self.through?;
        if !self.in_portal && (a.height(eye) >= 0.0 || a.height(car) > FOLLOWED) {
            self.through = None;
            return None;
        }
        portal::carry_camera(&a, &b, eye, car)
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
    /// Portal keys per player.
    keys: [[bool; 2]; crate::split::MAX_PLAYERS],
    /// The zoom key is held.
    zoom: bool,
    portals: Shared,
    /// The track's own portals, set before the race is loaded.
    fixed: Vec<[Gate; 2]>,
    /// Those that take portals; set together with `fixed`.
    surfaces: tmf_modes::portals::Surfaces,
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
    /// Portals an automated run has placed.
    piloted: Arc<Mutex<Vec<Change>>>,
    since: Option<Instant>,
    gun: Option<portal_gun::Shapes>,
    /// The portals of recorded runs that drive along, for the coming frame.
    pub past: Vec<portal_view::Door>,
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
        self.surfaces = tmf_modes::portals::surfaces(lines);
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
        lock(&self.portals).hold(me);
    }

    /// The next race on the same track begins without the portals of the last one.
    pub fn clear_placed(&mut self) {
        lock(&self.portals).clear();
        if let Some(n) = self.net.as_mut() {
            n.waiting.clear();
            n.out.clear();
        }
    }

    /// Requests for the server since the last call.
    pub fn take_placed(&mut self) -> Vec<Change> {
        let mut all = std::mem::take(&mut *lock(&self.piloted));
        all.extend(self.net.iter_mut().flat_map(|n| std::mem::take(&mut n.out)));
        all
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
        let now_ms = self.since.get_or_insert_with(Instant::now).elapsed().as_millis() as u64;
        self.ask(k, slot, at, car, now_ms);
    }

    fn ask(&mut self, k: usize, slot: u8, at: &Portal, car: [f32; 3], now_ms: u64) -> Answer {
        self.tick += 1;
        let c = Change { owner: self.owner(k), slot, tick: self.tick, gate: Some(at.gate()) };
        let answer = lock(&self.portals).ask(&c, car, now_ms, |_| true);
        if let Some(s) = self.shots.get_mut(k).filter(|_| !matches!(answer, Answer::Owner(_, Refused::NotStarted))) {
            *s = Some((slot, Instant::now()));
        }
        if let (Answer::All(c), Some(n)) = (&answer, &mut self.net) {
            n.out.push(*c);
        }
        answer
    }

    /// Where a shot of player `k` from `eye` puts a portal. Only on a track where players place them.
    #[cfg(feature = "fv")]
    pub fn would_place(&self, k: usize, eye: Vec3, dir: Vec3) -> Option<portal::Shot> {
        let placing = portal::on() && lock(&self.portals).fixed().is_empty();
        placing.then(|| portal::shot(self.world.wait(), &self.ways(k), eye, dir, 0.0, self.reach)).flatten()
    }

    /// A shot of player `k` along `dir` without anybody who aims (`modes::service`), else as in [`App::update_portals`].
    /// `hidden`: something solid of a mode is in the way.
    #[cfg(feature = "fv")]
    pub fn shoot(&mut self, k: usize, slot: u8, [eye, dir]: [Vec3; 2], car: [f32; 3], now_ms: u64, hidden: bool) -> Result<Portal, String> {
        if !portal::on() {
            return Err("nobody can place portals on this track, `text needs portal` allows it".into());
        }
        // The world is only built where portals can be placed.
        if !lock(&self.portals).fixed().is_empty() {
            return Err("the track has portals of its own, nobody can place others".into());
        }
        let at = self.would_place(k, eye, dir).ok_or("no surface there that takes a portal and has room for it")?.portal;
        if hidden {
            return Err("a gate, a lift, a cube or a tower is in the way".into());
        }
        match self.ask(k, slot, &at, car, now_ms) {
            Answer::All(_) => Ok(at),
            Answer::Owner(_, why) => Err(format!("refused: {why:?}")),
        }
    }

    /// The pairs a shot of player `k` goes through.
    fn ways(&self, k: usize) -> Vec<[Gate; 2]> {
        lock(&self.portals).pairs_for(self.owner(k)).collect()
    }

    /// The owner number of player `k` of this screen.
    fn owner(&self, k: usize) -> u8 {
        self.net.as_ref().map_or(k as u8, |n| n.me)
    }

    fn aim(&self, k: usize, at: Portal) -> Aim {
        let (owner, gate) = (self.owner(k), at.gate());
        let board = lock(&self.portals);
        Aim { at, color: portal_view::player_look(owner).0[0], taken: board.held(owner) || (0..2).all(|slot| board.taken(owner, slot, &gate)) }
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
        *self = Sicht { captured: self.captured, fixed: std::mem::take(&mut self.fixed), surfaces: std::mem::take(&mut self.surfaces), env, reach: options.reach(), gun: self.gun.take(), ..Default::default() };
        if portal::on() && sim.mode() == Mode::Live {
            let fixed = std::mem::take(&mut self.fixed);
            // Only placing portals needs the world.
            if fixed.is_empty() {
                let (triangles, world) = (portal::Triangles::with_portals_on(scene, &self.surfaces), self.world.clone());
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
        if !portal::on() || sim.mode() != Mode::Live {
            return (sim, Sight::new(seat, Jumps::default(), self.portals.clone()));
        }
        let (mut sim, jumps) = PortalSim::new(sim, self.portals.clone(), driver.clone());
        if lock(&self.portals).fixed().is_empty() {
            sim.pilot = portal::run::Pilot::next(driver, self.piloted.clone(), &self.world, seat, self.reach);
        }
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
        self.gun = portal::on().then(|| portal_gun::Shapes::load(scene)).flatten();
    }

    /// The portal guns of `players` as player `viewer` sees them. The light has the colour of the last portal.
    pub fn guns(&self, players: &[(&Camera, &CarState)], viewer: usize, now: Instant, out: &mut Vec<DynamicObject>, cuts: &mut Cuts) {
        for (k, (cam, car)) in players.iter().enumerate() {
            self.gun(k, cam, car, k == viewer, now, out, cuts);
        }
    }

    /// That of player `k`; `own`: in the view of this player.
    #[allow(clippy::too_many_arguments)]
    pub fn gun(&self, k: usize, cam: &Camera, car: &CarState, own: bool, now: Instant, out: &mut Vec<DynamicObject>, cuts: &mut Cuts) {
        let Some(gun) = &self.gun else { return };
        let shot = self.shots.get(k).copied().flatten();
        let color = portal_view::player_look(self.owner(k)).0[usize::from(shot.map_or(0, |s| s.0))];
        let kick = portal_gun::kick(shot.map(|s| s.1), now);
        let (eye, rot, _) = cam.eye_pose();
        // A clip shows the car from outside in camera 3 too.
        let inside = cam.shown_mode() == CamMode::Race(camera::CAM3_INTERNAL) && portal_view::near(&self.portals, eye, car.position.into(), 3.0);
        let first = out.len();
        let held = inside && own;
        let at = if held {
            portal_gun::unzoomed(portal_gun::held(eye, rot, kick), eye, rot, cam.zoom)
        } else {
            let looks = matches!(cam.shown_mode(), CamMode::Race(_)) && !cam.intro_active();
            portal_gun::mounted(car, looks.then(|| rot * Vec3::Z), kick)
        };
        gun.push(at, color, out);
        if !held {
            portal_view::draw_halves(&self.portals, car, first, out, cuts);
        }
    }

    /// The guns on the cars of a recorded race, which does not know where their drivers looked. `skip`: seen from inside.
    pub fn recorded_guns<'a>(&self, cars: impl Iterator<Item = &'a InterpolatedCar>, skip: Option<usize>, out: &mut Vec<DynamicObject>, cuts: &mut Cuts) {
        let Some(gun) = &self.gun else { return };
        for (k, car) in cars.enumerate().filter(|(k, _)| Some(*k) != skip) {
            let first = out.len();
            gun.push(portal_gun::mounted(&car.car, None, 0.0), portal_view::player_look(k as u8).0[0], out);
            if car.in_portal {
                portal_view::draw_halves(&self.portals, &car.car, first, out, cuts);
            }
        }
    }

    /// What the renderer draws for the views of the players `shown`; none without a race.
    pub fn frame(&self, shown: &[usize]) -> PortalFrame {
        if !portal::on() {
            return PortalFrame::default();
        }
        let doors = if shown.is_empty() { Vec::new() } else { portal_view::doors(&lock(&self.portals)) };
        PortalFrame {
            on: true,
            doors,
            past: if shown.is_empty() { Vec::new() } else { self.past.clone() },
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
            && portal::on()
            && self.keys.is_held(ZOOM_KEY)
            && self.keys.map().actions(ZOOM_KEY).all(|a| a == input::Action::ToggleChat)
            && !crate::modes::is_mode_key(ZOOM_KEY, &[Device::Keyboard], self.keys.map())
            && !matches!(&self.phase, Phase::Race(r) if r.split.as_deref().is_some_and(|m| {
                crate::split::half_key(&m.setup.devices, ZOOM_KEY, self.keys.map()) || crate::modes::is_mode_key(ZOOM_KEY, &m.setup.devices, self.keys.map())
            }));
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

    /// A key a player chose for a portal went down.
    pub(super) fn portal_key(&mut self, code: KeyCode) {
        let Phase::Race(race) = &self.phase else { return };
        if !portal::on() {
            return;
        }
        let devices = race.split.as_deref().map_or(&[Device::Keyboard][..], |m| &m.setup.devices);
        for (d, press) in devices.iter().zip(&mut self.sicht.keys) {
            for (i, a) in [PlayerAction::Portal1, PlayerAction::Portal2].into_iter().enumerate() {
                press[i] |= crate::modes::keys::keys(a, *d, self.keys.map()).contains(&code);
            }
        }
    }

    /// Aims with this frame's cameras and places the portals the players asked for.
    pub(super) fn update_portals(&mut self) {
        if !portal::on() {
            return;
        }
        self.sicht.take_received();
        let clicks = std::mem::take(&mut self.sicht.clicks);
        let keys = std::mem::take(&mut self.sicht.keys);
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
            let key = keys.get(k).copied().unwrap_or_default();
            press = [press[0] || key[0], press[1] || key[1]];
            let rider = k.checked_sub(1).and_then(|j| split.and_then(|m| m.riders.get(j)));
            let (cam, car) = rider.map_or((&self.camera, &self.interp.car), |r| (&r.camera, &r.interp.car));
            let free = cam.mode == CamMode::Free || split.is_some_and(|m| m.spectator_full);
            let busy = menu || race.mode != Mode::Live || race.watching || free || cam.intro_active();
            let aim = self.sicht.world.get().filter(|_| !busy).and_then(|w| {
                let (eye, rot, _) = cam.eye_pose();
                // From outside the view passes the car first.
                let skip = if cam.shown_mode() == CamMode::Race(camera::CAM3_INTERNAL) { 0.0 } else { eye.distance(Vec3::from_array(car.position)) };
                let shot = portal::shot(w, &self.sicht.ways(k), eye, rot * Vec3::Z, skip, self.sicht.reach)?;
                let modes = [race.modes.as_ref(), split.and_then(|m| m.modes.as_ref()), self.net.as_ref().and_then(|n| n.modes.as_ref())];
                shot.is_clear(|from, to| modes.into_iter().flatten().any(|m| m.hides(k, from, to))).then_some(shot.portal)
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
    fn the_view_follows_the_car_through_the_portal() {
        let (a, b) = (Portal::new(Vec3::new(0.0, 3.0, 50.0), Vec3::NEG_Z, Vec3::Y), Portal::new(Vec3::new(40.0, 3.0, 0.0), Vec3::X, Vec3::Y));
        let mut s = Sight { in_portal: true, through: Some((a, b)), ..Default::default() };
        let eye = |x: f32| Vec3::new(x - 7.0, 4.0, 0.0);
        assert!(s.carried(Vec3::new(0.0, 4.0, 42.0), Vec3::new(0.0, 0.5, 49.0)).is_none(), "both are before it");
        // The car is through.
        s.through = Some((b, a));
        let mut last = s.carried(eye(40.1), Vec3::new(40.1, 0.5, 0.0)).unwrap().point(eye(40.1));
        s.in_portal = false;
        for i in 1..65 {
            let x = 40.1 + 0.1 * i as f32;
            let at = s.carried(eye(x), Vec3::new(x, 0.5, 0.0)).unwrap().point(eye(x));
            assert!((at - last - Vec3::Z * 0.1).length() < 1e-3 && at.z < 50.0, "{at}");
            last = at;
        }
        assert!(s.carried(eye(47.5), Vec3::new(47.5, 0.5, 0.0)).is_none() && s.through.is_none());
    }

    #[test]
    fn before_the_start_signal_nobody_shoots() {
        let mut s = Sicht { aiming: vec![true], ..Default::default() };
        s.online(4);
        let at = Portal::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z);
        let fits = |s: &mut Sicht| {
            s.aims = vec![Some(s.aim(0, at))];
            s.crosshair(0).unwrap().fits
        };
        assert!(!fits(&mut s), "the crosshair says so");
        s.place(0, 0, &at, [0.0; 3]);
        assert!(s.take_placed().is_empty() && s.shots[0].is_none() && lock(&s.portals).placed().next().is_none());
        lock(&s.portals).go(4);
        assert!(fits(&mut s));
        s.place(0, 0, &at, [0.0; 3]);
        assert!(s.take_placed().len() == 1 && s.shots[0].is_some());
        // What was not sent before the next race is not sent at all.
        s.place(0, 1, &at, [0.0; 3]);
        s.place(0, 1, &Portal::new(Vec3::new(50.0, 0.0, 0.0), Vec3::Y, Vec3::Z), [0.0; 3]);
        s.clear_placed();
        assert!(s.take_placed().is_empty());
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
        lock(&s.portals).go(5);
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
