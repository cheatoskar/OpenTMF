//! Local split screen: 2 to 4 players race the same track in one window, each with an own live simulation, input
//! device, camera and HUD. The original has no split screen (only Hot Seat, players in turns); everything here is
//! the client's own design and a draft: layout, device assignment, keyboard halves, checkpoint deltas between the
//! players and the reuse of the hot seat scoreboard for the result. TMNF cars do not collide, so the simulations stay
//! independent; each view shows the other players' cars as opaque cars with their own skins.
//!
//! Player 1 is the race's own simulation (`Race::sim`, `App::camera`); players 2..N are [`Rider`]s.

use std::time::{Duration, Instant};

use glam::{Quat, Vec3};
use tmf_modes::options::RaceModes;
use tmf_render::{CarHandle, DynamicObject};
use tmf_scene::Input;
use tmf_ui::player_keys::{PlayerAction, Seat};
use tmf_ui::{FinishInfo, RaceHud, RacePhase};
use winit::keyboard::KeyCode;

use crate::camera::{self, CamMode, Camera, FreeMove};
use crate::input::{Action, Controls, InputDiff, KeyMap, KeyState, Pad};
use crate::interp::{self, InterpolatedCar};
use crate::race_hud::{HudFeed, Tracker};
use crate::sim_thread::{Cmd, SimThread, SimView, StartPhase, cam_index};

pub const MAX_PLAYERS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    /// Two players next to each other (default, suits 16:9).
    #[default]
    SideBySide,
    /// Two players above each other.
    Stacked,
}

impl Layout {
    pub fn from_name(s: &str) -> Option<Layout> {
        match s {
            "vertical" | "side" | "side-by-side" => Some(Layout::SideBySide),
            "horizontal" | "stacked" | "top-bottom" => Some(Layout::Stacked),
            _ => None,
        }
    }
}

/// Rectangles `[x, y, w, h]` of the players' views in a `size` frame, all of one size. Three players use the 2 x 2 grid
/// and leave the fourth cell to the free camera ([`Match::spectator`]); an odd width or height leaves a one-pixel
/// black seam.
pub fn cells(players: usize, layout: Layout, (w, h): (u32, u32)) -> Vec<[u32; 4]> {
    let (hw, hh) = ((w / 2).max(1), (h / 2).max(1));
    match players {
        0 | 1 => vec![[0, 0, w.max(1), h.max(1)]],
        2 if layout == Layout::SideBySide => vec![[0, 0, hw, h], [w - hw, 0, hw, h]],
        2 => vec![[0, 0, w, hh], [0, h - hh, w, hh]],
        n => [[0, 0, hw, hh], [w - hw, 0, hw, hh], [0, h - hh, hw, hh], [w - hw, h - hh, hw, hh]].into_iter().take(n.min(4)).collect(),
    }
}

/// Input device of one player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    /// The whole keyboard with the profile's bindings (the only keyboard player).
    Keyboard,
    /// The left half; its keys are in `tmf_ui::player_keys`.
    Wasd,
    Arrows,
    /// A gamepad (gilrs id).
    Pad(usize),
    /// No device: automated runs, where `TMF_DRIVE` steers every player.
    Scripted,
}

impl Device {
    /// Whose keys of the settings; `None` for a gamepad, whose name only [`Pad::pad_id`] knows.
    pub fn seat(self) -> Option<Seat> {
        match self {
            Device::Keyboard => Some(Seat::Keyboard),
            Device::Wasd => Some(Seat::Left),
            Device::Arrows => Some(Seat::Right),
            Device::Pad(_) | Device::Scripted => None,
        }
    }

    pub fn label(self, pads: &[usize]) -> String {
        match self {
            Device::Keyboard => "Keyboard".into(),
            Device::Wasd => "Keyboard WASD".into(),
            Device::Arrows => "Keyboard arrows".into(),
            Device::Pad(id) => format!("Gamepad {}", pads.iter().position(|p| *p == id).map_or(id + 1, |i| i + 1)),
            Device::Scripted => "scripted".into(),
        }
    }
}

/// Whether device `d` is free next to the devices `others` of the other players (the whole keyboard excludes its halves).
pub fn device_free(d: Device, others: &[Device]) -> bool {
    let keyboard = |x: Device| matches!(x, Device::Keyboard | Device::Wasd | Device::Arrows);
    match d {
        Device::Keyboard => !others.iter().any(|o| keyboard(*o)),
        Device::Wasd | Device::Arrows => !others.iter().any(|o| *o == d || *o == Device::Keyboard),
        Device::Pad(_) => !others.contains(&d),
        Device::Scripted => true,
    }
}

/// Gamepads offered on the setup page.
const MAX_PADS: usize = 4;

/// The device line of a seat, clicked: the next device no other seat uses, in the order keyboard, its halves, gamepads
/// in connection order. With every other device taken the seat trades places with the player who has the next one, so
/// no device is ever used twice. `false` when a seat without a device finds none.
pub fn choose_device(seats: &mut [Option<Device>], seat: usize, pads: &[usize]) -> bool {
    let all: Vec<Device> =
        [Device::Keyboard, Device::Wasd, Device::Arrows].into_iter().chain(pads.iter().take(MAX_PADS).map(|p| Device::Pad(*p))).collect();
    let Some(&current) = seats.get(seat) else { return false };
    let others: Vec<Device> = seats.iter().enumerate().filter(|(i, _)| *i != seat).filter_map(|(_, s)| *s).collect();
    let start = current.and_then(|c| all.iter().position(|d| *d == c)).map_or(0, |i| i + 1);
    let mut order = (0..all.len()).map(|k| all[(start + k) % all.len()]).filter(|d| Some(*d) != current);
    if let Some(d) = order.clone().find(|d| device_free(*d, &others)) {
        seats[seat] = Some(d);
        return true;
    }
    if current.is_some() {
        if let Some(k) = order.find_map(|d| seats.iter().position(|s| *s == Some(d))) {
            seats.swap(seat, k);
        }
        return true;
    }
    // The player with the whole keyboard gives half of it away.
    let Some(whole) = seats.iter().position(|s| *s == Some(Device::Keyboard)) else { return false };
    seats[whole] = Some(Device::Wasd);
    seats[seat] = Some(Device::Arrows);
    true
}

/// The name the setup page shows for a device, through the menu's translation `tr`. `driving`: what
/// [`crate::modes::keys::driving`] says of the device.
pub fn device_label(d: Device, driving: &str, pads: &[usize], tr: &dyn Fn(&str) -> String) -> String {
    match d {
        Device::Keyboard => tr("Keyboard"),
        Device::Wasd if driving == "W A S D" => tr("Keyboard (W A S D)"),
        Device::Arrows if driving == "|Keys|Arrow keys" => tr("Keyboard (arrow keys)"),
        Device::Wasd | Device::Arrows => format!("{} ({})", tr("Keyboard"), crate::modes::keys::in_words(driving, tr)),
        Device::Pad(id) => tr("Gamepad %1").replace("%1", &pads.iter().position(|p| *p == id).map_or(id + 1, |i| i + 1).to_string()),
        Device::Scripted => String::new(),
    }
}

/// Default assignment: keyboard players first, then one pad each in connection order. With fewer pads than
/// players one keyboard player gets the whole keyboard, two share it (WASD and arrows); more is refused.
pub fn default_devices(players: usize, pads: &[usize]) -> Result<Vec<Device>, String> {
    let players = players.clamp(1, MAX_PLAYERS);
    let keyboard = players.saturating_sub(pads.len());
    let mut out = match keyboard {
        0 => Vec::new(),
        1 => vec![Device::Keyboard],
        2 => vec![Device::Wasd, Device::Arrows],
        _ => return Err(too_few_pads(players, pads.len())),
    };
    out.extend(pads.iter().take(players - out.len()).map(|&p| Device::Pad(p)));
    Ok(out)
}

/// Seats without a device that wait for nothing (`waiting[k]` = a saved gamepad) get the keyboard after the gamepads
/// were placed: the whole keyboard for one, the halves for two (a player with the whole keyboard moves to W A S D).
/// `Err` with the reason when seats stay without a device.
pub fn keyboard_for_open_seats(seats: &mut [Option<Device>], waiting: &[Option<usize>], pads: &[usize]) -> Result<(), String> {
    let open = |seats: &[Option<Device>]| (0..seats.len()).filter(|k| seats[*k].is_none() && waiting.get(*k).is_none_or(Option::is_none)).collect::<Vec<_>>();
    for k in open(seats) {
        let others: Vec<Device> = seats.iter().flatten().copied().collect();
        if let Some(whole) = seats.iter().position(|s| *s == Some(Device::Keyboard)) {
            seats[whole] = Some(Device::Wasd);
            seats[k] = Some(Device::Arrows);
        } else if let Some(d) = [Device::Keyboard, Device::Wasd, Device::Arrows].into_iter().find(|d| device_free(*d, &others)) {
            seats[k] = Some(d);
        }
    }
    if open(seats).is_empty() {
        return Ok(());
    }
    Err(too_few_pads(seats.len(), pads.len()))
}

/// Seats whose saved gamepad is not connected drive on the keyboard until it is.
pub fn stand_in(seats: &mut [Option<Device>], waiting: &[Option<usize>], pads: &[usize]) {
    if waiting.iter().any(Option::is_some) {
        // Seats that find no half stay open and say so.
        let _ = keyboard_for_open_seats(seats, &[], pads);
    }
}

/// The saved gamepad of a seat is there; the last keyboard player gets the whole keyboard back.
pub fn end_stand_in(seats: &mut [Option<Device>], seat: usize, pad: Device) {
    seats[seat] = Some(pad);
    let mut halves = seats.iter_mut().filter(|s| matches!(s, Some(Device::Wasd | Device::Arrows)));
    if let (Some(s), None) = (halves.next(), halves.next()) {
        *s = Some(Device::Keyboard);
    }
}

fn too_few_pads(players: usize, pads: usize) -> String {
    format!("{players} players need at least {} gamepads ({pads} connected): one keyboard serves two players at most", players.saturating_sub(2))
}

/// What `code` does on a keyboard half (`None` for other devices and other keys); the keys of the added modes are
/// [`crate::modes::keys::keys`].
pub fn key_role(d: Device, code: KeyCode, map: &KeyMap) -> Option<PlayerAction> {
    let half = d.seat().filter(|_| d != Device::Keyboard)?;
    map.player_actions(&half, code).find(|a| !a.of_modes())
}

/// Keys that belong to some keyboard half of this match: the full-keyboard bindings must not also act on them.
pub fn half_key(devices: &[Device], code: KeyCode, map: &KeyMap) -> bool {
    devices.iter().any(|d| key_role(*d, code, map).is_some())
}

/// Number of a player's own camera key.
pub fn view_of(a: PlayerAction) -> Option<u8> {
    match a {
        PlayerAction::Camera1 => Some(1),
        PlayerAction::Camera2 => Some(2),
        PlayerAction::Camera3 => Some(3),
        _ => None,
    }
}

/// Driving controls of one player from its own device only. `free_cam`: the free camera fills the frame and takes its
/// flight keys from the full keyboard, as in solo.
pub fn controls(d: Device, keys: &KeyState, pad: &mut Pad, free_cam: bool) -> Controls {
    match d {
        Device::Keyboard => keys.controls(free_cam, &Default::default()),
        Device::Wasd | Device::Arrows => {
            let held = |a| d.seat().is_some_and(|s| keys.map().player_keys(&s, a).any(|k| keys.is_held(k)));
            Controls {
                gas: held(PlayerAction::Accelerate),
                brake: held(PlayerAction::Brake),
                left: held(PlayerAction::SteerLeft),
                right: held(PlayerAction::SteerRight),
                respawn: held(PlayerAction::Respawn),
                steer: None,
            }
        }
        Device::Pad(id) => pad.device(id).map_or_else(Controls::default, |p| {
            let s = p.state;
            Controls { gas: s.gas, brake: s.brake, left: s.left, right: s.right, respawn: s.respawn, steer: s.steer }
        }),
        Device::Scripted => Controls::default(),
    }
}

/// Flight of the free camera: its usual keys and the driving keys, without those a player drives with.
pub fn spectator_move(devices: &[Device], keys: &KeyState, free_cam: bool) -> FreeMove {
    let full = devices.contains(&Device::Keyboard);
    keys.free_move_with(true, |code| {
        let drives = |a| matches!(a, Action::Accelerate | Action::Brake | Action::SteerLeft | Action::SteerRight | Action::Respawn | Action::GiveUp | Action::CameraNext);
        let camera = free_cam && keys.map().actions(code).any(crate::input::flies);
        !half_key(devices, code, keys.map())
            && !crate::modes::is_mode_key(code, devices, keys.map())
            && (camera || !(full && keys.map().actions(code).any(drives)))
    })
}

/// Edge presses of a pad player since the last frame: give up, and a camera (`Some(None)`: the next one).
pub fn pad_edges(d: Device, pad: &mut Pad) -> (bool, Option<Option<CamMode>>) {
    let Some(p) = (if let Device::Pad(id) = d { pad.device(id) } else { None }) else { return (false, None) };
    let view = p.take_view().and_then(camera::view_for_key);
    (p.take(PlayerAction::Restart), p.take(PlayerAction::CameraNext).then_some(None).or(view.map(Some)))
}

/// What a split-screen match was started with.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub layout: Layout,
    pub devices: Vec<Device>,
    /// Profile name per player (the seats of the setup page); empty in automated runs, which use "Player n".
    pub names: Vec<String>,
    pub mode: crate::split_mode::Settings,
    /// Modes of the add-ons picked for this match (`experiment::choices`).
    pub extra: RaceModes,
    /// Automated runs: player k+1 starts k+1 times this later than player 1 (each with its own countdown), so the
    /// scripted drives (`TMF_DRIVE`) stay in step with their simulations and the cars do not overlap on screen.
    pub stagger_ms: u32,
}

impl Setup {
    pub fn players(&self) -> usize {
        self.devices.len()
    }

    /// Name of player `k` (0-based): the seat's profile, else the game's word for "Player" and the seat number.
    pub fn name(&self, word: &str, k: usize) -> String {
        self.names.get(k).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| player_name(word, k))
    }
}

/// Car choice of a player's profile: skin per vehicle folder (the garage) and the option "custom car models".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileCar {
    pub skins: std::collections::BTreeMap<String, String>,
    pub custom_car_models: bool,
}

/// The car choice of each named profile: the profile in use with its current settings (as in solo), the others as
/// stored. Empty when no name is given (automated runs keep the track's ghost skins for players 2..N).
pub fn profile_cars(names: &[String], profiles: &dyn crate::profiles::ProfileBackend, current: &tmf_ui::settings::Profile) -> Vec<ProfileCar> {
    if names.iter().all(String::is_empty) {
        return Vec::new();
    }
    let list = profiles.list();
    let active = profiles.active();
    names
        .iter()
        .map(|name| match list.iter().find(|e| e.name == *name).filter(|e| e.id != active) {
            Some(e) => {
                let p = profiles.load(&e.id).unwrap_or_default();
                ProfileCar { skins: p.skins, custom_car_models: p.custom_car_models }
            }
            // The profile in use, or one that is gone (its seat drives like the profile in use).
            None => ProfileCar { skins: crate::chosen_skins(current, profiles.load(&active)), custom_car_models: current.custom_car_models },
        })
        .collect()
}

/// [`profile_cars`] for a match. Automated runs keep no profiles of their own; there the names of `TMF_SPLIT_PROFILES`
/// ([`automated_names`]) are looked up in our profiles folder, read only.
pub fn match_cars(names: &[String], profiles: &dyn crate::profiles::ProfileBackend, current: &tmf_ui::settings::Profile, automated: bool) -> Vec<ProfileCar> {
    let root = tmf_paths::data_dir().map(|d| d.join("profiles")).filter(|r| automated && r.join("index.txt").is_file());
    match root {
        Some(root) if !names.is_empty() => {
            let stored = crate::profiles::OfflineProfiles::open_with(Some(root), None, "Player", Vec::new);
            profile_cars(names, &stored, current)
        }
        _ => profile_cars(names, profiles, current),
    }
}

/// Test hook for automated `--split` runs: `TMF_SPLIT_PROFILES=<name>,<name>,...` names the players' profiles.
pub fn automated_names(players: usize) -> Vec<String> {
    std::env::var("TMF_SPLIT_PROFILES").map(|v| v.split(',').map(|n| n.trim().to_string()).take(players).collect()).unwrap_or_default()
}

/// Gain and stereo position of player `k`'s car sounds: every engine at 1/sqrt(players), so that four together are
/// about as loud as one; a view on the left half is panned left, one on the right half right, full-width views stay
/// centred. Own choice (the original has no split screen).
pub fn sound_mix(players: usize, layout: Layout, k: usize) -> (f32, f32) {
    const PAN: f32 = 0.6;
    let gain = 1.0 / (players.max(1) as f32).sqrt();
    let pan = cells(players, layout, (2, 2)).get(k).map_or(0.0, |c| match (c[0], c[2]) {
        (_, 2) => 0.0,
        (0, _) => -PAN,
        _ => PAN,
    });
    (gain, pan)
}

/// Feeds the car sounds of players 2..N (player 1's go through `Sound::update`) and sets every car's mix.
pub fn feed_sound(snd: &mut crate::sound::Sound, m: &Match) {
    let n = m.players();
    snd.set_cars(n);
    for k in 0..n {
        let (gain, pan) = sound_mix(n, m.setup.layout, k);
        snd.set_car_mix(k, gain, pan);
    }
    for (j, r) in m.riders.iter().enumerate() {
        let f = &r.view.curr;
        let pedals = tmf_audio::Controls { throttle: f32::from(u8::from(r.pedals.0)), brake: f32::from(u8::from(r.pedals.1)) };
        // No slip data: skids follow the slipping flags, as for player 1 and in solo.
        snd.update_car(j + 1, &f.snap, f.ground.as_ref(), None, Some(pedals));
    }
}

/// The seats of the party pages as last used, kept in our data folder (`party-seats.txt`) so the same players are
/// preset next time. The original keeps its hot seat seats in the profile in use (`MenuHotSeatCreate_SaveHotSeatProfiles`
/// analysis of the original executable); ours are one list for all profiles. Gamepads are kept by their place in the
/// connection order (gilrs ids are not stable across starts).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Party {
    pub hotseat: Vec<Option<String>>,
    pub hotseat_setup: crate::hotseat::Setup,
    pub split_layout: Layout,
    pub split_mode: crate::split_mode::Settings,
    /// Profile and device per split-screen seat (the seat count is the player count).
    pub split: Vec<(Option<String>, Option<SavedDevice>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedDevice {
    Keyboard,
    Wasd,
    Arrows,
    /// 1-based place of the gamepad among the connected ones.
    Pad(usize),
}

impl SavedDevice {
    pub fn of(d: Device, pads: &[usize]) -> Option<SavedDevice> {
        Some(match d {
            Device::Keyboard => SavedDevice::Keyboard,
            Device::Wasd => SavedDevice::Wasd,
            Device::Arrows => SavedDevice::Arrows,
            Device::Pad(id) => SavedDevice::Pad(pads.iter().position(|p| *p == id)? + 1),
            Device::Scripted => return None,
        })
    }

    /// The device now, `None` for a gamepad that is not connected.
    pub fn device(self, pads: &[usize]) -> Option<Device> {
        Some(match self {
            SavedDevice::Keyboard => Device::Keyboard,
            SavedDevice::Wasd => Device::Wasd,
            SavedDevice::Arrows => Device::Arrows,
            SavedDevice::Pad(n) => Device::Pad(*pads.get(n.checked_sub(1)?)?),
        })
    }

    fn word(self) -> String {
        match self {
            SavedDevice::Keyboard => "keyboard".into(),
            SavedDevice::Wasd => "wasd".into(),
            SavedDevice::Arrows => "arrows".into(),
            SavedDevice::Pad(n) => format!("pad{n}"),
        }
    }

    fn parse(s: &str) -> Option<SavedDevice> {
        Some(match s {
            "keyboard" => SavedDevice::Keyboard,
            "wasd" => SavedDevice::Wasd,
            "arrows" => SavedDevice::Arrows,
            _ => SavedDevice::Pad(s.strip_prefix("pad")?.parse().ok().filter(|n| *n > 0)?),
        })
    }
}

impl Party {
    pub const FILE: &'static str = "party-seats.txt";

    /// Lines `hotseat=<profile>`, `split.layout=side|stacked`, `split=<device or ->\t<profile>`; profile names have no
    /// control characters (`profiles::clean_name`), so a tab separates safely.
    pub fn to_text(&self) -> String {
        let mut t = String::new();
        for s in &self.hotseat {
            t.push_str(&format!("hotseat={}\n", s.as_deref().unwrap_or("")));
        }
        t.push_str(&self.hotseat_setup.to_line());
        t.push_str(match self.split_layout {
            Layout::SideBySide => "split.layout=side\n",
            Layout::Stacked => "split.layout=stacked\n",
        });
        t.push_str(&self.split_mode.to_text());
        for (name, dev) in &self.split {
            t.push_str(&format!("split={}\t{}\n", dev.map_or_else(|| "-".into(), SavedDevice::word), name.as_deref().unwrap_or("")));
        }
        t
    }

    pub fn parse(text: &str) -> Party {
        let mut p = Party { hotseat_setup: crate::hotseat::Setup::from_text(text), ..Party::default() };
        let name = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("hotseat=") {
                p.hotseat.push(name(v));
            } else if let Some(v) = line.strip_prefix("split.layout=") {
                p.split_layout = if v.trim() == "stacked" { Layout::Stacked } else { Layout::SideBySide };
            } else if let Some(v) = line.strip_prefix("split=") {
                let (dev, n) = v.split_once('\t').unwrap_or((v, ""));
                p.split.push((name(n), SavedDevice::parse(dev.trim())));
            } else {
                p.split_mode.read_line(line);
            }
        }
        p.split.truncate(MAX_PLAYERS);
        p
    }

    pub fn load() -> Option<Party> {
        let text = std::fs::read_to_string(tmf_paths::data_dir()?.join(Self::FILE)).ok()?;
        Some(Party::parse(&text))
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(dir) = tmf_paths::data_dir() else { return Ok(()) };
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = dir.join(format!("{}.tmp", Self::FILE));
        std::fs::write(&tmp, self.to_text()).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, dir.join(Self::FILE)).map_err(|e| format!("{}: {e}", Self::FILE))
    }
}

/// A running split-screen race: the setup, players 2..N and what each view shows this frame.
pub struct Match {
    pub setup: Setup,
    pub riders: Vec<Rider>,
    pub board: CheckpointBoard,
    /// Player 1's latest split against the others (players 2..N keep theirs in `Rider::hud.split`).
    pub p1_split: Option<tmf_ui::Split>,
    pub p1_run: u64,
    /// Cars per view (index = player, then the free camera).
    pub views: Vec<Vec<DynamicObject>>,
    pub cuts: Vec<crate::modes::portal::view::Cuts>,
    /// Free camera (camera 7): in the view three players leave empty, or over the whole frame.
    pub spectator: Camera,
    pub spectator_full: bool,
    /// HUD values per view, `None` while that view shows no HUD.
    pub hud: Vec<Option<tmf_menu::screens::RaceHudValues>>,
    /// The scoreboard is up for the runs ended so far.
    pub result_shown: bool,
    pub mode: crate::split_mode::State,
    /// Track name and author, shown once for the whole window.
    pub title: (String, String),
    /// Fire and water or items (`TMF_EXPERIMENT`).
    pub modes: Option<crate::modes::Modes>,
}

impl Match {
    pub fn new(setup: Setup, riders: Vec<Rider>, track: crate::match_rules::TrackInfo) -> Match {
        let n = setup.players();
        let mode = crate::split_mode::State::new(setup.mode, n, track);
        let mut spectator = Camera::new();
        spectator.set_mode(CamMode::Free);
        Match {
            mode,
            setup,
            riders,
            board: CheckpointBoard::new(n),
            p1_split: None,
            p1_run: 0,
            views: vec![Vec::new(); n + 1],
            cuts: vec![Vec::new(); n + 1],
            spectator,
            spectator_full: false,
            hud: vec![None; n],
            result_shown: false,
            title: (String::new(), String::new()),
            modes: None,
        }
    }

    pub fn players(&self) -> usize {
        self.riders.len() + 1
    }

    pub fn spectator_shown(&self) -> bool {
        self.spectator_full || self.players() == 3
    }

    /// What the frame shows: view (player, or the free camera after them) and rectangle.
    pub fn shown(&self, size: (u32, u32)) -> Vec<(usize, [u32; 4])> {
        let n = self.players();
        if self.spectator_full {
            return vec![(n, [0, 0, size.0.max(1), size.1.max(1)])];
        }
        cells(n + usize::from(n == 3), self.setup.layout, size).into_iter().enumerate().collect()
    }

    pub fn send_all(&self, cmd: impl Fn() -> Cmd) {
        for r in &self.riders {
            r.sim.send(cmd());
        }
    }

    pub fn restart_all(&mut self) {
        self.restart_riders();
        self.result_shown = false;
        self.mode.reset();
    }

    /// Players 2..N start again, the match goes on (next round).
    pub fn restart_riders(&mut self) {
        for r in &mut self.riders {
            r.restart();
        }
    }

    /// The countdown starts: at once for everyone, or staggered (`Setup::stagger_ms`).
    pub fn begin(&mut self, now: Instant) {
        let step = std::time::Duration::from_millis(u64::from(self.setup.stagger_ms));
        for (k, r) in self.riders.iter_mut().enumerate() {
            if step.is_zero() {
                r.sim.send(Cmd::Begin);
            } else {
                r.begin_at = Some(now + step * (k as u32 + 1));
            }
        }
    }

    /// Feeds the game mode with this frame's state of all players.
    pub fn update_mode(&mut self, p1: &SimView, p1_start: StartPhase, now: Instant, live: bool) -> crate::split_mode::Event {
        let obs = |view: &SimView, start: StartPhase| {
            let s = &view.curr.snap;
            let h = &view.race.hud;
            let per_lap = h.checkpoints_per_lap + 1;
            crate::split_mode::Obs {
                run: view.run_id,
                running: start == StartPhase::Running,
                time_ms: h.race_time_ms,
                checkpoints: if h.finished { h.laps_total.max(1) * per_lap } else { h.lap.saturating_sub(1) * per_lap + h.checkpoints_in_lap },
                finish_ms: s.race_completed.then(|| s.finish_time_ms.unwrap_or(s.race_time_ms as u32)),
            }
        };
        let mut all = vec![obs(p1, p1_start)];
        all.extend(self.riders.iter().map(|r| obs(&r.view, r.sim.shared.start_phase(now))));
        self.mode.update(&all, now, live)
    }

    /// Names and score texts for the scoreboard, the winner first.
    pub fn standings(&self, tr: impl Fn(&str) -> String) -> Vec<(String, Option<String>)> {
        let word = tr("Player");
        self.mode.ranking().into_iter().map(|(k, s)| (self.setup.name(&word, k), s.map(|s| s.text(&tr)))).collect()
    }

    /// Give-up key of player `k` (0 = player 1, whose restart is the caller's); `true` = start again.
    pub fn give_up(&mut self, k: usize) -> bool {
        let again = self.mode.give_up(k);
        if again && k > 0 {
            self.riders[k - 1].restart();
        }
        again
    }

    /// Item buttons of the gamepads; a player whose pad stays away gives up a round or lap race.
    pub fn mode_inputs(&mut self, keys: &KeyState, pad: &mut Pad, blocked: bool) {
        let Some(g) = self.modes.as_mut() else { return };
        g.pads(&self.setup.devices, keys, pad, blocked);
        for k in g.gone() {
            self.mode.give_up(k);
        }
    }

    pub fn stop(&mut self) {
        for r in &mut self.riders {
            r.sim.stop();
        }
    }
}

/// Players 2..N: own simulation, camera and HUD state.
pub struct Rider {
    pub device: Device,
    pub sim: SimThread,
    pub view: SimView,
    pub camera: Camera,
    pub preferred: CamMode,
    pub interp: InterpolatedCar,
    pub diff: InputDiff,
    pub hud_feed: HudFeed,
    pub hud: RaceHud,
    pub run_id: u64,
    pub was_counting: bool,
    pub go_flash_until: Option<Instant>,
    pub respawn_latched: bool,
    /// Gas and brake as last sent (the car sounds' load).
    pub pedals: (bool, bool),
    /// This player's car with the skin of its profile (`skin::player_cars`).
    pub car: Option<CarHandle>,
    pub finished_at: Option<Instant>,
    /// A staggered start not yet given (`Match::begin`).
    begin_at: Option<Instant>,
    /// Latest checkpoint difference to the other players ([`CheckpointBoard`]).
    pub split: Option<tmf_ui::Split>,
    /// This player's particles and skid marks (`None` with car particles off).
    pub fx: Option<crate::fx::ClientFx>,
    /// Looking around, the driver's seat and portals (experiments).
    pub sight: crate::sicht::Sight,
    /// The car turns after a hit (`Modes::spinning`).
    pub spinning: bool,
    /// The track's zones for this player alone (`media::Scope::View`).
    pub clips: Option<crate::media::MediaRun>,
    scratch: Vec<Input>,
}

impl Rider {
    pub fn new(device: Device, sim: SimThread, car: Option<CarHandle>, preferred: CamMode, fx: Option<crate::fx::ClientFx>) -> Rider {
        let view = SimView::new(&sim.shared);
        let mut camera = Camera::new();
        camera.set_mode(preferred);
        camera.snap_chase();
        Rider {
            device,
            sim,
            view,
            camera,
            preferred,
            interp: InterpolatedCar::default(),
            diff: InputDiff::default(),
            hud_feed: HudFeed::default(),
            hud: RaceHud::default(),
            run_id: 0,
            was_counting: false,
            go_flash_until: None,
            respawn_latched: false,
            pedals: (false, false),
            car,
            finished_at: None,
            begin_at: None,
            split: None,
            fx,
            sight: Default::default(),
            spinning: false,
            clips: None,
            scratch: Vec::new(),
        }
    }

    /// Sends this player's control changes; a respawn before the first checkpoint restarts (as for player 1).
    /// `true`: a respawn before the first checkpoint, which counts as giving up ([`Match::give_up`] is the caller's).
    pub fn send_controls(&mut self, mut c: Controls, live: bool) -> bool {
        if self.view.curr.snap.race_completed {
            c = Controls::default();
        }
        self.pedals = (c.gas, c.brake);
        if self.respawn_latched {
            self.respawn_latched = c.respawn;
            c.respawn = false;
        } else if c.respawn && live && !self.diff.respawn_held() && self.view.race.hud.respawn_restarts() {
            self.respawn_latched = true;
            return true;
        }
        self.scratch.clear();
        self.diff.diff(c, &mut self.scratch);
        for i in self.scratch.drain(..) {
            self.sim.send(Cmd::Input(i));
        }
        false
    }

    pub fn restart(&mut self) {
        self.sim.send(Cmd::Restart);
        self.diff.resync();
        self.camera.snap_chase();
        self.finished_at = None;
        if let Some(f) = self.fx.as_mut() {
            f.reset();
        }
    }

    pub fn camera_next(&mut self) {
        let cams = self.interp.cams;
        let next = camera::next_view(self.camera.mode, |c| c == camera::CAM3_INTERNAL || cams[cam_index(c)].is_some());
        self.set_cam(next);
    }

    pub fn set_cam(&mut self, mode: CamMode) {
        let mode = match mode {
            CamMode::Free => return,
            CamMode::Race(c) if c != camera::CAM3_INTERNAL && self.interp.cams[cam_index(c)].is_none() => CamMode::Chase,
            m => m,
        };
        self.preferred = mode;
        self.camera.set_mode(mode);
        if mode == CamMode::Chase {
            self.camera.snap_chase();
        }
    }

    /// New snapshot, interpolation, camera and HUD model for this frame.
    /// `modes`: the game modes of the race and which of their players this is.
    pub fn update(&mut self, now: Instant, dt: f32, countdown: Duration, mode: tmf_rules::GameMode, paused: bool, mut modes: Option<(&mut crate::modes::Modes, usize)>) {
        if self.begin_at.is_some_and(|t| now >= t) {
            self.begin_at = None;
            self.sim.send(Cmd::Begin);
        }
        if self.view.refresh(&self.sim.shared) {
            let ported = self.sight.refreshed(&mut self.view, &mut self.camera);
            if let Some(f) = self.fx.as_mut() {
                if ported {
                    f.reset();
                }
                let (p, c) = (&self.view.prev, &self.view.curr);
                f.observe(&p.snap, p.wheels.as_ref(), p.ground.as_ref());
                f.observe(&c.snap, c.wheels.as_ref(), c.ground.as_ref());
            }
        }
        if self.view.run_id != self.run_id {
            self.run_id = self.view.run_id;
            self.camera.snap_chase();
            self.finished_at = None;
            self.split = None;
        }
        let shown = self.view.alpha_extrapolating(now);
        interp::interpolate(&self.view.prev, &self.view.curr, shown, &mut self.interp);
        let start = self.sim.shared.start_phase(now);
        match start {
            StartPhase::Counting(_) => self.was_counting = true,
            StartPhase::Running if self.was_counting => {
                self.was_counting = false;
                self.go_flash_until = Some(now + Duration::from_millis(500));
            }
            _ => {}
        }
        let car = (Vec3::from_array(self.interp.car.position), Quat::from_array(self.interp.car.rotation));
        let moment = crate::media::Moment {
            dt: if paused { 0.0 } else { dt },
            start,
            finished: self.view.curr.snap.race_completed,
            end_replay: false,
            skip: false,
        };
        let clip_camera = crate::media::follow(self.clips.as_mut(), None, &self.view, &self.interp, moment, &mut self.camera);
        match self.camera.shown_mode() {
            _ if clip_camera.is_some() => {
                if let Some(pose) = &clip_camera {
                    self.camera.set_race_pose(pose);
                }
            }
            CamMode::Race(camera::CAM3_INTERNAL) => {
                let tilt = self.interp.tilt.filter(|_| crate::body_tilt_enabled());
                let body = self.car.as_ref().map_or(glam::Mat4::IDENTITY, |c| c.body_matrix(tilt));
                let pose = self.sight.seat_pose(&self.interp.car, body, self.spinning, dt).unwrap_or_else(|| camera::internal_pose(car.0, car.1));
                self.camera.set_race_pose(&pose);
            }
            CamMode::Race(c) => match self.interp.cams[cam_index(c)] {
                Some(pose) => self.camera.set_race_pose(&pose),
                None => self.camera.set_mode(CamMode::Chase),
            },
            _ => {
                let speed = Vec3::from_array(self.interp.car.linear_velocity).length().max(self.interp.car.signed_speed.abs());
                self.camera.update_chase(dt, car.0, car.1, speed);
            }
        }
        if clip_camera.is_none() {
            self.camera.keep_above_water(car.0, car.1);
            if let Some((m, seat)) = &mut modes {
                m.follow_car(*seat, &mut self.camera, &self.interp.car, dt);
            }
            self.sight.turn(&mut self.camera, car.0, dt, self.run_id);
            if let Some((m, _)) = &modes {
                m.film(&mut self.camera, now);
            }
        }
        let s = &self.view.curr.snap;
        if s.race_completed {
            self.camera.start_finish_clip();
            self.camera.apply_finish_clip(if paused { 0.0 } else { dt });
            self.finished_at.get_or_insert(now);
        } else {
            self.camera.cancel_finish_clip();
        }
        self.hud = race_hud_model(&self.view, start, countdown, self.go_flash_until, now, mode, &self.interp);
        self.hud.split = self.split;
    }

    /// Finish time of the current run.
    pub fn finish_ms(&self) -> Option<u32> {
        let s = &self.view.curr.snap;
        s.race_completed.then(|| s.finish_time_ms.unwrap_or(s.race_time_ms as u32))
    }
}

/// The HUD model of a player from its simulation view (the part of `App::update_hud` that does not depend on records,
/// ghosts or replays).
pub fn race_hud_model(
    view: &SimView,
    start: StartPhase,
    countdown: Duration,
    go_flash_until: Option<Instant>,
    now: Instant,
    mode: tmf_rules::GameMode,
    car: &InterpolatedCar,
) -> RaceHud {
    let s = &view.curr.snap;
    let p = &view.prev.snap;
    let alpha = view.alpha(now);
    let race_ms = if s.race_time_ms >= p.race_time_ms { p.race_time_ms + ((s.race_time_ms - p.race_time_ms) as f32 * alpha) as u64 } else { s.race_time_ms };
    let finished = s.race_completed.then(|| s.finish_time_ms.unwrap_or(s.race_time_ms as u32));
    let phase = match (finished, start) {
        (Some(t), _) => RacePhase::Finished(FinishInfo::race(t, tmf_ui::Medal::None, false, None)),
        (None, StartPhase::Counting(d)) => RacePhase::Countdown(crate::countdown_digit(countdown, d)),
        (None, StartPhase::Waiting) if !countdown.is_zero() => RacePhase::Countdown(3),
        _ if go_flash_until.is_some_and(|t| now < t) => RacePhase::Go,
        _ => RacePhase::Running,
    };
    let speed = Vec3::from_array(car.car.linear_velocity).length().max(car.car.signed_speed.abs());
    let rh = view.race.hud;
    let ahead_ms = if rh.finished { 0 } else { u32::try_from(race_ms.saturating_sub(u64::from(rh.race_time_ms))).unwrap_or(0) };
    RaceHud {
        phase,
        speed_kmh: speed * 3.6,
        time_ms: match start {
            StartPhase::Counting(d) if finished.is_none() => -i32::try_from(d.as_millis()).unwrap_or(0),
            StartPhase::Waiting if finished.is_none() => -i32::try_from(countdown.as_millis()).unwrap_or(0),
            _ => i32::try_from(race_ms).unwrap_or(i32::MAX),
        },
        checkpoint: u16::try_from(if rh.finished { rh.checkpoints_per_lap } else { rh.checkpoints_in_lap }).unwrap_or(u16::MAX),
        checkpoints_total: u16::try_from(rh.checkpoints_per_lap).unwrap_or(u16::MAX),
        split: None,
        best_time_ms: None,
        mode,
        lap: rh.lap,
        laps_total: rh.laps_total,
        show_laps: rh.show_laps,
        lap_time_ms: rh.current_lap_time_ms.saturating_add(ahead_ms),
        respawns: rh.respawns,
        show_respawns: rh.show_respawns,
        stunts_score: rh.stunts_score,
        stunts_time_left_ms: rh.stunts_time_left_ms.map(|l| l - i64::from(ahead_ms)),
    }
}

/// The HUD of one view: no track name line (the track is shown once for the window); the top left holds the view's
/// player card with their best time of this match.
pub fn view_values(mut v: tmf_menu::screens::RaceHudValues, player: &str) -> tmf_menu::screens::RaceHudValues {
    v.challenge_name.clear();
    v.author.clear();
    let score = v.best.clone().unwrap_or_default();
    v.positions = vec![tmf_menu::screens::PositionCard { name: player.to_string(), score, active: true, medal: None, icon: None }];
    v
}

/// Tracker values of a player for its HUD feed.
pub fn tracker_of(view: &SimView, run_id: u64) -> Tracker {
    let rh = view.race.hud;
    Tracker { splits: rh.splits, split_ms: rh.split_ms, split_lap_ms: rh.split_lap_ms, lap: rh.lap, run_id, cards: Vec::new() }
}

/// Checkpoint times of each player's current run; a player passing a checkpoint gets the difference to the fastest
/// other player who already passed it in their current run (negative = ahead).
#[derive(Default)]
pub struct CheckpointBoard {
    times: Vec<Vec<u32>>,
    runs: Vec<u64>,
    seq: u32,
}

impl CheckpointBoard {
    pub fn new(players: usize) -> CheckpointBoard {
        CheckpointBoard { times: vec![Vec::new(); players], runs: vec![0; players], seq: 0 }
    }

    /// Player `k` is at `passed` checkpoints (laps counted through) at `race_ms`; returns a new split when it passed one.
    pub fn observe(&mut self, k: usize, run_id: u64, passed: usize, race_ms: u32) -> Option<tmf_ui::Split> {
        if k >= self.times.len() {
            return None;
        }
        if self.runs[k] != run_id || passed < self.times[k].len() {
            self.runs[k] = run_id;
            self.times[k].clear();
        }
        if passed == 0 || passed <= self.times[k].len() {
            return None;
        }
        self.times[k].resize(passed, race_ms);
        let i = passed - 1;
        let best_other = (0..self.times.len()).filter(|&j| j != k).filter_map(|j| self.times[j].get(i).copied()).min()?;
        self.seq += 1;
        Some(tmf_ui::Split { index: u16::try_from(i).unwrap_or(u16::MAX), diff_ms: race_ms as i32 - best_other as i32, seq: self.seq })
    }
}

/// A car model a player can be shown with: it has a body (a skin with its own geometry may bring only wheels).
pub fn has_body(m: &tmf_scene::CarModel) -> bool {
    m.parts.iter().any(|p| p.body && p.visible)
}

/// Car objects of all players for one view: the viewer's own car is left out in the internal camera.
pub fn push_car(car: Option<&CarHandle>, interp: &InterpolatedCar, tilt: bool, out: &mut Vec<DynamicObject>) {
    if let Some(c) = car {
        c.objects_tilted(&interp.car, interp.wheels, interp.tilt.filter(|_| tilt), [1.0; 4], out);
    }
}

/// Checkpoints a player has passed in the current run, laps counted through (the finish not included).
pub fn passed(h: &tmf_rules::RaceHud) -> usize {
    (h.lap.saturating_sub(1) * h.checkpoints_per_lap + h.checkpoints_in_lap) as usize
}

/// Name of player `k` (0-based) as the HUD and the scoreboard show it: the game's word for "Player" and the seat.
pub fn player_name(word: &str, k: usize) -> String {
    format!("{word} {}", k + 1)
}

/// Puts the mode's values into the HUD of player `k`'s view: the shared time left, on the player's card the best time of
/// the match, in the rounds a card with the points of every player.
pub fn mode_values(v: &mut tmf_menu::screens::RaceHudValues, mode: &crate::split_mode::State, names: &[String], k: usize) {
    v.time_left = mode.time_left_ms().map(tmf_menu::screens::time_left_clock);
    match mode.settings.mode {
        crate::split_mode::Mode::TimeAttack => {
            if let Some(card) = v.positions.first_mut() {
                card.score = mode.best_ms(k).map(tmf_menu::screens::race_clock).unwrap_or_default();
            }
        }
        // The rounds are about places: every view lists all players in the order of the match, its own lit.
        crate::split_mode::Mode::Rounds => {
            let card = |(p, s): (usize, Option<crate::split_mode::Score>)| tmf_menu::screens::PositionCard {
                name: names.get(p).cloned().unwrap_or_default(),
                score: match s {
                    Some(crate::split_mode::Score::Points(n)) => n.to_string(),
                    _ => String::new(),
                },
                active: p == k,
                medal: None,
                icon: None,
            };
            v.positions = mode.ranking().into_iter().map(card).collect();
        }
        _ => {}
    }
}

/// Ranking for the scoreboard: (name, finish time) by time, players without a finish last in seat order.
pub fn ranking(setup: &Setup, word: &str, times: &[Option<u32>]) -> Vec<(String, Option<u32>)> {
    let mut r: Vec<(String, Option<u32>)> = times.iter().enumerate().map(|(i, t)| (setup.name(word, i), *t)).collect();
    r.sort_by_key(|(_, t)| t.unwrap_or(u32::MAX));
    r
}

/// Offsets every quad of a HUD list drawn for one cell into that cell of the whole frame.
/// Moves a HUD drawn for one view into its rectangle `[x, y, w, h]` and clips it there: the original's HUD boxes run
/// past the window edge, which would reach into the neighbouring view.
/// Size the HUD of a view is laid out at: the frame's aspect (the full-screen HUD, not stretched to the view's aspect),
/// scaled by the square root of the view's share of the frame. A quarter view gets the HUD at half size; a half view
/// (side by side or stacked) at 0.71, which still leaves the HUD's groups apart once pinned to the view's edges.
pub fn hud_layout_size(frame: (u32, u32), view: (u32, u32)) -> (u32, u32) {
    let (fw, fh) = (frame.0.max(1) as f32, frame.1.max(1) as f32);
    let s = ((view.0 as f32 * view.1 as f32) / (fw * fh)).sqrt().min(1.0);
    (((fw * s).round() as u32).max(1), ((fh * s).round() as u32).max(1))
}

/// Moves a HUD laid out at `virt` into a view of `size`: each quad keeps its distance to the edge (or centre) of the
/// group it belongs to. Groups by the quad's centre: below 40 % left/top, above 60 % right/bottom, else centre. The HUD's
/// groups (records top left, clock and checkpoint time in the middle column, name and speed on the right) fall well
/// inside these bands, so no element is split.
pub fn pin_to_view(list: &mut tmf_menu::draw::DrawList, virt: (u32, u32), size: (u32, u32)) {
    let shift = |c: f32, v: u32, s: u32| {
        let (v, s) = (v as f32, s as f32);
        if c < 0.4 * v {
            0.0
        } else if c > 0.6 * v {
            s - v
        } else {
            ((s - v) * 0.5).round()
        }
    };
    for q in &mut list.quads {
        let dx = shift((q.rect[0] + q.rect[2]) * 0.5, virt.0, size.0);
        let dy = shift((q.rect[1] + q.rect[3]) * 0.5, virt.1, size.1);
        q.rect = [q.rect[0] + dx, q.rect[1] + dy, q.rect[2] + dx, q.rect[3] + dy];
        if let Some(c) = q.clip.as_mut() {
            *c = [c[0] + dx, c[1] + dy, c[2] + dx, c[3] + dy];
        }
    }
}

/// Rows of the lap counter and the time left in [`hud_group`], on the right edge like the name line, which ends at 0.17 of
/// the height: `FrameLaps` sits at 0.17 to 0.21, `FrameCountDownEndMatch` at 0.25 to 0.31.
const LAPS_ROW: u8 = 3;
const TIME_LEFT_ROW: u8 = 4;
/// Gap of their digits to the left window edge, in their own height.
const EDGE_MARGIN: f32 = 0.4;

/// Group of a quad of a HUD laid out at `virt`: (column, row), 0 = left/top, 1 = centre, 2 = right/bottom, by the bands
/// of [`pin_to_view`]; the lap counter and the time left are groups of their own ([`LAPS_ROW`], [`TIME_LEFT_ROW`]).
fn hud_group(rect: [f32; 4], virt: (u32, u32)) -> (u8, u8) {
    let band = |c: f32, v: u32| {
        let v = v as f32;
        if c < 0.4 * v {
            0
        } else if c > 0.6 * v {
            2
        } else {
            1
        }
    };
    let (x, y) = ((rect[0] + rect[2]) * 0.5, (rect[1] + rect[3]) * 0.5);
    match (band(x, virt.0), band(y, virt.1)) {
        (2, 0) if y > 0.23 * virt.1 as f32 => (2, TIME_LEFT_ROW),
        (2, 0) if y > 0.18 * virt.1 as f32 => (2, LAPS_ROW),
        g => g,
    }
}

fn move_quad(q: &mut tmf_menu::draw::Quad, dx: f32, dy: f32) {
    q.rect = [q.rect[0] + dx, q.rect[1] + dy, q.rect[2] + dx, q.rect[3] + dy];
    if let Some(c) = q.clip.as_mut() {
        *c = [c[0] + dx, c[1] + dy, c[2] + dx, c[3] + dy];
    }
}

fn bounds<'a>(quads: impl Iterator<Item = &'a tmf_menu::draw::Quad>) -> Option<[f32; 4]> {
    quads.fold(None, |b, q| {
        let r = q.rect;
        Some(b.map_or(r, |b: [f32; 4]| [b[0].min(r[0]), b[1].min(r[1]), b[2].max(r[2]), b[3].max(r[3])]))
    })
}

/// The HUD's plates behind a group (the track name, the speed) are one picture each that runs to or past the window
/// edge; the glyphs on them keep a margin to it.
fn at_edge(q: &tmf_menu::draw::Quad, width: f32) -> bool {
    q.rect[2] >= width - 0.5
}

/// Horizontal mirror of a quad in a view `width` wide, picture included.
fn mirror_quad(q: &mut tmf_menu::draw::Quad, width: f32) {
    q.rect = [width - q.rect[2], q.rect[1], width - q.rect[0], q.rect[3]];
    q.uv = [q.uv[2], q.uv[1], q.uv[0], q.uv[3]];
    if let Some(c) = q.clip.as_mut() {
        *c = [width - c[2], c[1], width - c[0], c[3]];
    }
}

/// Vertical mirror of a quad in a view `height` high, picture included.
fn mirror_quad_v(q: &mut tmf_menu::draw::Quad, height: f32) {
    q.rect = [q.rect[0], height - q.rect[3], q.rect[2], height - q.rect[1]];
    q.uv = [q.uv[0], q.uv[3], q.uv[2], q.uv[1]];
    if let Some(c) = q.clip.as_mut() {
        *c = [c[0], height - c[3], c[2], height - c[1]];
    }
}

/// The views of the left column have the speed at their lower left, where the item is: it moves up over what is there.
pub fn above_the_speed(hud: &[tmf_menu::draw::Quad], item: &mut [tmf_menu::draw::Quad], height: f32) {
    let low = |q: &&mut tmf_menu::draw::Quad| q.rect[1] > 0.5 * height;
    let Some(field) = item.first().map(|q| q.rect).filter(|r| r[1] > 0.5 * height) else { return };
    // The sentence beside the field is wide and clear of it.
    let Some(b) = bounds(item.iter().filter(|q| q.rect[0] < field[2] || q.rect[1] >= field[3])) else { return };
    let under = |q: &&tmf_menu::draw::Quad| q.rect[1] > 0.8 * height && q.rect[0] < b[2] && q.rect[2] > b[0];
    let Some(top) = hud.iter().filter(under).map(|q| q.rect[1]).reduce(f32::min) else { return };
    let up = (b[3] - top + 0.01 * height).max(0.0);
    item.iter_mut().filter(low).for_each(|q| move_quad(q, 0.0, -up));
}

/// Where a split-screen view sits in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// The view is in the right column.
    pub right: bool,
    /// The view spans the window's width (two views stacked).
    pub full_width: bool,
    /// Another view is above this one.
    pub bottom: bool,
}

/// Moves HUD group `g` to the opposite side of the view. Its plates (quads covering at least half the group) are
/// mirrored; horizontally the rest keeps its distance from the edge, vertically it keeps its place on the plate.
fn flip_group(list: &mut tmf_menu::draw::DrawList, groups: &[(u8, u8)], g: (u8, u8), (w, h): (f32, f32), horizontal: bool) {
    let members: Vec<usize> = groups.iter().enumerate().filter(|(_, x)| **x == g).map(|(i, _)| i).collect();
    let Some(all) = bounds(members.iter().map(|&i| &list.quads[i])) else { return };
    let area = |r: [f32; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    let (plates, rest): (Vec<usize>, Vec<usize>) = members.into_iter().partition(|&i| area(list.quads[i].rect) >= 0.5 * area(all));
    let rest_bounds = bounds(rest.iter().map(|&i| &list.quads[i]));
    if horizontal {
        if let Some(b) = rest_bounds {
            rest.iter().for_each(|&i| move_quad(&mut list.quads[i], w - b[2] - b[0], 0.0));
        }
        plates.iter().for_each(|&i| mirror_quad(&mut list.quads[i], w));
    } else {
        let dy = match bounds(plates.iter().map(|&i| &list.quads[i])) {
            Some(p) => h - p[3] - p[1],
            None => rest_bounds.map_or(0.0, |b| h - b[3] - b[1]),
        };
        rest.iter().for_each(|&i| move_quad(&mut list.quads[i], 0.0, dy));
        plates.iter().for_each(|&i| mirror_quad_v(&mut list.quads[i], h));
    }
}

/// [`pin_to_view`] for a split-screen view, plus the split layout: the player's card (top left) and the speed (bottom
/// right) go to the view's outer corners at the window edge. The card takes the corner of the view's column and row;
/// the speed stays at the bottom of the outer column (right when the view spans the width) and goes to the top where
/// the card already holds that corner. The lap counter and the time left go to the outer column with the speed.
/// The name line (top right) is dropped: the window shows the track once. A top group that would overlap `clear` (the
/// window's track title, in view pixels) moves down below it.
pub fn arrange_view(list: &mut tmf_menu::draw::DrawList, virt: (u32, u32), size: (u32, u32), place: Place, clear: Option<[f32; 4]>) {
    const CARD: (u8, u8) = (0, 0);
    const SPEED: (u8, u8) = (2, 2);
    const NAME: (u8, u8) = (2, 0);
    let mut groups: Vec<(u8, u8)> = list.quads.iter().map(|q| hud_group(q.rect, virt)).collect();
    pin_to_view(list, virt, size);
    let mut kept = groups.iter().map(|g| *g != NAME);
    list.quads.retain(|_| kept.next().unwrap_or(true));
    groups.retain(|g| *g != NAME);
    let wh = (size.0 as f32, size.1 as f32);
    if place.right {
        flip_group(list, &groups, CARD, wh, true);
    }
    if place.bottom {
        flip_group(list, &groups, CARD, wh, false);
    }
    let speed_left = !place.right && !place.full_width;
    if speed_left {
        flip_group(list, &groups, SPEED, wh, true);
        // At the right edge the icon's own margin keeps the digits clear of it, at the left edge the digits come first.
        let plate = |q: &tmf_menu::draw::Quad| q.rect[0] <= 0.5 && q.rect[2] - q.rect[0] > 2.0 * (q.rect[3] - q.rect[1]);
        for group in [(2, TIME_LEFT_ROW), (2, LAPS_ROW)] {
            flip_group(list, &groups, group, wh, true);
            let on_plate = |(q, g): &(&tmf_menu::draw::Quad, &(u8, u8))| **g == group && !plate(q);
            let Some(b) = bounds(list.quads.iter().zip(&groups).filter(on_plate).map(|(q, _)| q)) else { continue };
            let dx = EDGE_MARGIN * (b[3] - b[1]) - b[0];
            list.quads.iter_mut().zip(&groups).filter(|(q, g)| **g == group && !plate(q)).for_each(|(q, _)| move_quad(q, dx, 0.0));
        }
    }
    if place.bottom && speed_left != place.right {
        flip_group(list, &groups, SPEED, wh, false);
    }
    let Some(c) = clear else { return };
    for col in 0..3u8 {
        let of = |g: &(u8, u8)| *g == (col, 0);
        let Some(b) = bounds(list.quads.iter().zip(&groups).filter(|(_, g)| of(g)).map(|(q, _)| q)) else { continue };
        if b[0] < c[2] && b[2] > c[0] && b[1] < c[3] && b[3] > c[1] {
            let dy = c[3] - b[1];
            list.quads.iter_mut().zip(&groups).filter(|(_, g)| of(g)).for_each(|(q, _)| move_quad(q, 0.0, dy));
        }
    }
}

/// The track title of the window from a HUD drawn at `virt` with nothing but the track name and author: its top right
/// group with each line of text centred in a frame `width` wide. The plate, which runs from the text to the edge, becomes
/// its left part up to the centre and a mirrored copy of it, at the original scale; darker than the original's, since the
/// title lies on the sky of two views. Returns the title's rectangle; the other quads are dropped.
pub fn centre_title(list: &mut tmf_menu::draw::DrawList, virt: (u32, u32), width: u32) -> Option<[f32; 4]> {
    let vw = virt.0 as f32;
    list.quads.retain(|q| hud_group(q.rect, virt) == (2, 0));
    let t = bounds(list.quads.iter().filter(|q| !at_edge(q, vw)))?;
    let centre = width as f32 * 0.5;
    let lines = text_lines(list.quads.iter().filter(|q| !at_edge(q, vw)).map(|q| q.rect));
    let mut out = Vec::with_capacity(list.quads.len() + 1 + 2 * TITLE_DARKER);
    for mut q in list.quads.drain(..) {
        if !at_edge(&q, vw) {
            let l = lines.iter().max_by(|a, b| shared(a, &q.rect).total_cmp(&shared(b, &q.rect))).unwrap_or(&t);
            move_quad(&mut q, (centre - (l[0] + l[2]) * 0.5).round(), 0.0);
            out.push(q);
            continue;
        }
        let [l, _, r, _] = q.rect;
        let half = ((t[0] + t[2]) * 0.5 - l).clamp(0.0, r - l);
        let u = q.uv[0] + (q.uv[2] - q.uv[0]) * half / (r - l).max(1.0);
        q.rect[0] = centre - half;
        q.rect[2] = centre;
        q.uv[2] = u;
        q.clip = None;
        let mut right = q;
        mirror_quad(&mut right, 2.0 * centre);
        for side in [q, right] {
            let mut dark = side;
            dark.color[..3].fill(0.0);
            out.extend(std::iter::repeat_n(dark, TITLE_DARKER));
            out.push(side);
        }
    }
    list.quads = out;
    bounds(list.quads.iter())
}

/// Black copies of the plate under the title. The original's plate covers a fifth of what is behind it, with them it is
/// about three fifths.
const TITLE_DARKER: usize = 3;

/// Height two rectangles have in common.
fn shared(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    a[3].min(b[3]) - a[1].max(b[1])
}

/// Bounds of the text lines glyphs stand in. A descender may reach into the line below.
fn text_lines(glyphs: impl Iterator<Item = [f32; 4]>) -> Vec<[f32; 4]> {
    let high = |r: &[f32; 4]| r[3] - r[1];
    let mut glyphs: Vec<[f32; 4]> = glyphs.collect();
    glyphs.sort_by(|a, b| high(b).total_cmp(&high(a)));
    let mut lines: Vec<[f32; 4]> = Vec::new();
    for g in glyphs {
        match lines.iter_mut().find(|l| shared(l, &g) > 0.5 * high(&g)) {
            Some(l) => *l = [l[0].min(g[0]), l[1].min(g[1]), l[2].max(g[2]), l[3].max(g[3])],
            None => lines.push(g),
        }
    }
    lines
}

pub fn offset_list(list: &mut tmf_menu::draw::DrawList, r: [u32; 4]) {
    let [x, y, w, h] = r.map(|v| v as f32);
    let cell = [x, y, x + w, y + h];
    for q in &mut list.quads {
        q.rect = [q.rect[0] + x, q.rect[1] + y, q.rect[2] + x, q.rect[3] + y];
        let c = q.clip.map_or(cell, |c| [c[0] + x, c[1] + y, c[2] + x, c[3] + y]);
        q.clip = Some([c[0].max(cell[0]), c[1].max(cell[1]), c[2].min(cell[2]), c[3].min(cell[3])]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_split_the_frame_into_equal_views() {
        assert_eq!(cells(2, Layout::SideBySide, (2560, 1440)), vec![[0, 0, 1280, 1440], [1280, 0, 1280, 1440]]);
        assert_eq!(cells(2, Layout::Stacked, (2560, 1440)), vec![[0, 0, 2560, 720], [0, 720, 2560, 720]]);
        assert_eq!(cells(3, Layout::SideBySide, (2560, 1440)).len(), 3);
        assert_eq!(cells(4, Layout::Stacked, (1921, 1081))[3], [961, 541, 960, 540]);
    }

    #[test]
    fn an_item_stands_over_the_speed_on_the_left_and_stays_beside_it_on_the_right() {
        let quad = |x0: f32, y0: f32, x1: f32, y1: f32| tmf_menu::draw::Quad::new([x0, y0, x1, y1], [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
        // A field with its name below and a sentence beside it; the time in the middle of the lower edge.
        let item = || vec![quad(38.0, 880.0, 200.0, 1042.0 - 28.0), quad(38.0, 1014.0, 230.0, 1042.0), quad(240.0, 960.0, 800.0, 1000.0), quad(400.0, 100.0, 500.0, 200.0)];
        let time = quad(400.0, 1040.0, 600.0, 1080.0);
        let mut q = item();
        above_the_speed(&[time.clone(), quad(860.0, 1040.0, 960.0, 1080.0)], &mut q, 1080.0);
        assert!(q.iter().zip(item()).all(|(a, b)| a.rect == b.rect), "nothing is in its way");
        above_the_speed(&[time, quad(0.0, 1020.0, 90.0, 1080.0)], &mut q, 1080.0);
        assert!(q[1].rect[3] < 1020.0 && q[0].rect[1] > 800.0);
        assert_eq!(q[3].rect, item()[3].rect, "the warning stays");
    }

    #[test]
    fn a_wheel_only_skin_is_no_car_for_a_player() {
        let part = |body: bool| tmf_scene::CarPart {
            mesh: 0,
            material: 0,
            wheel: None,
            spins: false,
            transform: glam::Mat4::IDENTITY.to_cols_array_2d(),
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
            name: String::new(),
            body,
        };
        let mut m = tmf_scene::CarModel { parts: vec![part(false), part(false)], ..Default::default() };
        assert!(!has_body(&m));
        m.parts.push(part(true));
        assert!(has_body(&m));
    }

    #[test]
    fn the_hud_keeps_the_frame_aspect_and_its_groups_stay_at_their_edges() {
        assert_eq!(hud_layout_size((2560, 1440), (1280, 720)), (1280, 720));
        assert_eq!(hud_layout_size((2560, 1440), (1280, 1440)), (1810, 1018));
        assert_eq!(hud_layout_size((2560, 1440), (2560, 720)), (1810, 1018));
        assert_eq!(hud_layout_size((2560, 1440), (2560, 1440)), (2560, 1440));
        let quad = |rect: [f32; 4]| tmf_menu::draw::Quad { rect, uv: [0.0; 4], color: [1.0; 4], texture: None, blend: tmf_menu::draw::Blend::Alpha, clip: None, mask: None, mask_uv: [0.0; 4], skew: 0.0, turn: 0 };
        let mut list = tmf_menu::draw::DrawList { width: 1280, height: 720, clear: [0.0; 4], textures: Vec::new(), quads: vec![
            quad([1200.0, 680.0, 1280.0, 720.0]),
            quad([560.0, 680.0, 720.0, 720.0]),
            quad([0.0, 0.0, 100.0, 40.0]),
            quad([600.0, 320.0, 680.0, 400.0]),
        ] };
        pin_to_view(&mut list, (1280, 720), (2560, 720));
        assert_eq!(list.quads[0].rect, [2480.0, 680.0, 2560.0, 720.0], "speed stays bottom right");
        assert_eq!(list.quads[1].rect, [1200.0, 680.0, 1360.0, 720.0], "clock stays centred");
        assert_eq!(list.quads[2].rect, [0.0, 0.0, 100.0, 40.0], "records stay top left");
        pin_to_view(&mut list, (2560, 720), (2560, 1440));
        assert_eq!(list.quads[0].rect[3], 1440.0);
        assert_eq!(list.quads[3].rect[1], 680.0, "the countdown keeps the middle");
    }

    #[test]
    fn cards_and_speed_go_to_the_outer_corners_and_keep_clear_of_the_title() {
        let quad = |rect: [f32; 4]| tmf_menu::draw::Quad { rect, uv: [0.0; 4], color: [1.0; 4], texture: None, blend: tmf_menu::draw::Blend::Alpha, clip: None, mask: None, mask_uv: [0.0; 4], skew: 0.0, turn: 0 };
        let list = |quads| tmf_menu::draw::DrawList { width: 1280, height: 720, clear: [0.0; 4], textures: Vec::new(), quads };
        // Speed (bottom right), card (top left), player name (top right).
        let hud = || list(vec![quad([1180.0, 660.0, 1270.0, 710.0]), quad([10.0, 10.0, 300.0, 60.0]), quad([1100.0, 10.0, 1270.0, 40.0])]);
        let place = |right, full_width, bottom| Place { right, full_width, bottom };
        let rects = |l: &tmf_menu::draw::DrawList| l.quads.iter().map(|q| q.rect).collect::<Vec<_>>();
        let mut l = hud();
        arrange_view(&mut l, (1280, 720), (1280, 720), place(false, false, false), None);
        assert_eq!(rects(&l), [[10.0, 660.0, 100.0, 710.0], [10.0, 10.0, 300.0, 60.0]], "left column: speed left, no name line");
        let mut r = hud();
        arrange_view(&mut r, (1280, 720), (1280, 720), place(true, false, false), None);
        assert_eq!(rects(&r), [[1180.0, 660.0, 1270.0, 710.0], [980.0, 10.0, 1270.0, 60.0]], "right column: card mirrored to the right");
        let mut bl = hud();
        arrange_view(&mut bl, (1280, 720), (1280, 720), place(false, false, true), None);
        assert_eq!(rects(&bl), [[10.0, 10.0, 100.0, 60.0], [10.0, 660.0, 300.0, 710.0]], "bottom left of four: card below, speed above");
        let mut br = hud();
        arrange_view(&mut br, (1280, 720), (1280, 720), place(true, false, true), None);
        assert_eq!(rects(&br), [[1180.0, 10.0, 1270.0, 60.0], [980.0, 660.0, 1270.0, 710.0]]);
        let mut st = hud();
        arrange_view(&mut st, (1280, 720), (1280, 720), place(false, true, true), None);
        assert_eq!(rects(&st), [[1180.0, 660.0, 1270.0, 710.0], [10.0, 660.0, 300.0, 710.0]], "stacked: card bottom left, speed bottom right");
        let mut c = hud();
        arrange_view(&mut c, (1280, 720), (1280, 720), place(true, false, false), Some([900.0, 0.0, 1400.0, 50.0]));
        assert_eq!(c.quads[1].rect, [980.0, 50.0, 1270.0, 100.0], "the card moves below the title");
        let mut t = list(vec![quad([1100.0, 10.0, 1270.0, 40.0]), quad([500.0, 660.0, 700.0, 710.0])]);
        assert_eq!(centre_title(&mut t, (1280, 720), 2560), Some([1195.0, 10.0, 1365.0, 40.0]));
        assert_eq!(t.quads.len(), 1);
        // Lap counter and time left (centres at 0.1875 and 0.28 of the height) stay in every view, at its outer edge.
        let two = || list(vec![quad([1200.0, 125.0, 1270.0, 145.0]), quad([1200.0, 190.0, 1270.0, 210.0])]);
        let mut r = two();
        arrange_view(&mut r, (1280, 720), (1280, 720), place(true, false, false), None);
        assert_eq!(rects(&r), rects(&two()));
        let mut l = two();
        arrange_view(&mut l, (1280, 720), (1280, 720), place(false, false, false), None);
        assert_eq!(rects(&l), [[8.0, 125.0, 78.0, 145.0], [8.0, 190.0, 78.0, 210.0]]);
        // Plates run past the edge: the speed plate is mirrored, the title plate becomes symmetric around the text.
        let plate = |rect| tmf_menu::draw::Quad { uv: [0.0, 0.0, 1.0, 1.0], ..quad(rect) };
        let mut l = list(vec![plate([1150.0, 650.0, 1300.0, 720.0]), quad([1180.0, 660.0, 1270.0, 710.0])]);
        arrange_view(&mut l, (1280, 720), (1280, 720), place(false, false, false), None);
        assert_eq!((l.quads[0].rect, l.quads[0].uv), ([-20.0, 650.0, 130.0, 720.0], [1.0, 0.0, 0.0, 1.0]));
        assert_eq!(l.quads[1].rect, [10.0, 660.0, 100.0, 710.0]);
        let mut t = list(vec![plate([1000.0, 0.0, 1280.0, 80.0]), quad([1100.0, 10.0, 1270.0, 40.0])]);
        assert_eq!(centre_title(&mut t, (1280, 720), 2560), Some([1095.0, 0.0, 1465.0, 80.0]));
        let r: Vec<[f32; 4]> = t.quads.iter().map(|q| q.rect).collect();
        let (left, right) = (TITLE_DARKER, 2 * TITLE_DARKER + 1);
        assert_eq!((r[left], r[right], r[right + 1], r.len()), ([1095.0, 0.0, 1280.0, 80.0], [1280.0, 0.0, 1465.0, 80.0], [1195.0, 10.0, 1365.0, 40.0], right + 2));
        assert!(t.quads[..left].iter().all(|q| q.rect == r[left] && q.color == [0.0, 0.0, 0.0, 1.0]));
        assert!((t.quads[left].uv[2] - 185.0 / 280.0).abs() < 1e-6 && t.quads[right].uv[0] == t.quads[left].uv[2] && t.quads[right].uv[2] == 0.0);
        // Name and author end at the same place in the original; here each has its own middle.
        let mut t = list(vec![quad([1100.0, 10.0, 1180.0, 34.0]), quad([1190.0, 14.0, 1270.0, 38.0]), quad([1250.0, 36.0, 1270.0, 60.0]), quad([1200.0, 40.0, 1240.0, 60.0])]);
        centre_title(&mut t, (1280, 720), 2560);
        assert_eq!(rects(&t), [[1195.0, 10.0, 1275.0, 34.0], [1285.0, 14.0, 1365.0, 38.0], [1295.0, 36.0, 1315.0, 60.0], [1245.0, 40.0, 1285.0, 60.0]]);
    }

    #[test]
    fn every_view_names_its_player_on_its_own_card() {
        let v = tmf_menu::screens::RaceHudValues { challenge_name: "A1".into(), author: "Nadeo".into(), best: Some("0:26.16".into()), ..Default::default() };
        let v = view_values(v, "Player 2");
        assert_eq!((v.challenge_name.as_str(), v.author.as_str()), ("", ""));
        assert_eq!(v.positions.len(), 1);
        assert!(v.positions[0].active && v.positions[0].name == "Player 2" && v.positions[0].score == "0:26.16");
    }

    #[test]
    fn devices_default_to_keyboard_first_then_pads() {
        assert_eq!(default_devices(2, &[]).unwrap(), vec![Device::Wasd, Device::Arrows]);
        assert_eq!(default_devices(2, &[7]).unwrap(), vec![Device::Keyboard, Device::Pad(7)]);
        assert_eq!(default_devices(2, &[7, 9]).unwrap(), vec![Device::Pad(7), Device::Pad(9)]);
        assert_eq!(default_devices(3, &[7]).unwrap(), vec![Device::Wasd, Device::Arrows, Device::Pad(7)]);
        assert_eq!(default_devices(4, &[1, 2, 3, 4]).unwrap().len(), 4);
        assert!(default_devices(3, &[]).is_err());
        assert!(default_devices(4, &[1]).is_err());
    }

    #[test]
    fn three_players_with_one_pad_get_the_keyboard_halves() {
        // Saved seats keyboard + pad, then the player count goes to 3.
        let mut seats = vec![Some(Device::Keyboard), Some(Device::Pad(7)), None];
        assert_eq!(keyboard_for_open_seats(&mut seats, &[None; 3], &[7]), Ok(()));
        assert_eq!(seats, [Some(Device::Wasd), Some(Device::Pad(7)), Some(Device::Arrows)]);
        let mut seats = vec![Some(Device::Pad(7)), None, None];
        assert_eq!(keyboard_for_open_seats(&mut seats, &[None; 3], &[7]), Ok(()));
        assert_eq!(seats, [Some(Device::Pad(7)), Some(Device::Wasd), Some(Device::Arrows)]);
        let mut four = vec![Some(Device::Wasd), Some(Device::Arrows), Some(Device::Pad(7)), None];
        let err = keyboard_for_open_seats(&mut four, &[None; 4], &[7]).unwrap_err();
        assert!(err.starts_with("4 players need at least 2 gamepads (1 connected)"), "{err}");
        // A seat kept for its saved gamepad does not take the keyboard.
        let mut seats = vec![Some(Device::Keyboard), None];
        assert_eq!(keyboard_for_open_seats(&mut seats, &[None, Some(2)], &[]), Ok(()));
        assert_eq!(seats, [Some(Device::Keyboard), None]);
    }

    #[test]
    fn a_seat_drives_on_the_keyboard_until_its_saved_gamepad_is_there() {
        let mut seats = vec![Some(Device::Keyboard), None];
        stand_in(&mut seats, &[None, Some(0)], &[]);
        assert_eq!(seats, [Some(Device::Wasd), Some(Device::Arrows)]);
        end_stand_in(&mut seats, 1, Device::Pad(3));
        assert_eq!(seats, [Some(Device::Keyboard), Some(Device::Pad(3))]);
        // Nothing saved: the seat waits for whoever presses a button.
        let mut seats = vec![Some(Device::Keyboard), None];
        stand_in(&mut seats, &[None; 2], &[]);
        assert_eq!(seats, [Some(Device::Keyboard), None]);
    }

    #[test]
    fn both_halves_of_the_keyboard_have_keys_for_cameras_1_to_3() {
        use KeyCode::*;
        let map = KeyMap::new(crate::input::Layout::WithExtras);
        for (d, other, codes) in [(Device::Wasd, Device::Arrows, [Digit1, Digit2, Digit3]), (Device::Arrows, Device::Wasd, [Digit8, Digit9, Digit0])] {
            for (n, code) in (1..).zip(codes) {
                assert_eq!((key_role(d, code, &map).and_then(view_of), key_role(other, code, &map)), (Some(n), None), "{code:?}");
            }
        }
        assert!(!half_key(&[Device::Keyboard, Device::Pad(0)], Digit1, &map), "one player has the keys of the settings");
    }

    #[test]
    fn the_overview_lists_every_action_of_both_halves() {
        use tmf_ui::key_list::Keys;
        let split = tmf_ui::key_list::SECTIONS.iter().find(|s| s.id == "split").unwrap();
        let of = |r: &tmf_ui::key_list::Row| match r.keys {
            Keys::Left(a) => (a.to_vec(), Vec::new()),
            Keys::Right(a) => (Vec::new(), a.to_vec()),
            _ => Default::default(),
        };
        let (left, right): (Vec<_>, Vec<_>) = split.rows.iter().map(of).unzip();
        for mut half in [left.concat(), right.concat()] {
            half.sort();
            assert_eq!(half, PlayerAction::ALL);
        }
    }

    #[test]
    fn players_drive_with_the_keys_they_chose() {
        let mut c = tmf_ui::settings::Controls::default();
        for (a, k) in [(PlayerAction::Accelerate, "KeyI"), (PlayerAction::SteerLeft, "KeyJ"), (PlayerAction::Brake, "KeyK"), (PlayerAction::SteerRight, "KeyL"), (PlayerAction::Item, "KeyV")] {
            c.set_player_inputs(&Seat::Right, a, vec![k.into()]);
        }
        let mut keys = KeyState::new(crate::input::Layout::WithExtras);
        keys.set_map(KeyMap::with_settings(crate::input::Layout::WithExtras, &c));
        let mut pad = Pad::without_devices();
        keys.set(KeyCode::KeyI, true);
        keys.set(KeyCode::ArrowDown, true);
        let right = controls(Device::Arrows, &keys, &mut pad, false);
        assert!(right.gas && !right.brake, "the arrows are nobody's now");
        assert!(!controls(Device::Wasd, &keys, &mut pad, false).gas);
        assert_eq!(crate::modes::keys::keys(PlayerAction::Item, Device::Arrows, keys.map()), [KeyCode::KeyV]);
        let tr = |t: &str| t.to_string();
        let label = |d| device_label(d, &crate::modes::keys::driving(d, keys.map()), &[], &tr);
        assert_eq!([Device::Wasd, Device::Arrows].map(label), ["Keyboard (W A S D)", "Keyboard (I J K L)"]);
        c.set_player_inputs(&Seat::Right, PlayerAction::Brake, vec!["Numpad5".into()]);
        let map = KeyMap::with_settings(crate::input::Layout::WithExtras, &c);
        assert_eq!(crate::modes::keys::in_words(&crate::modes::keys::driving(Device::Arrows, &map), &tr), "I, J, Num 5, L");
    }

    #[test]
    fn the_free_camera_flies_only_on_keys_no_player_uses() {
        let held = |k: KeyCode| {
            let mut s = KeyState::new(crate::input::Layout::WithExtras);
            s.set(k, true);
            s
        };
        let pads = [Device::Pad(0), Device::Pad(1), Device::Pad(2)];
        let full = [Device::Keyboard, Device::Pad(0), Device::Pad(1)];
        let halves = [Device::Wasd, Device::Arrows, Device::Pad(0)];
        for (code, pads_fly, full_fly, halves_fly) in [
            (KeyCode::KeyW, true, false, false),
            (KeyCode::ArrowUp, true, false, false),
            (KeyCode::Numpad8, true, true, true),
            (KeyCode::PageUp, true, true, true),
        ] {
            let keys = held(code);
            let flies = |d: &[Device]| spectator_move(d, &keys, false).held;
            assert_eq!((flies(&pads), flies(&full), flies(&halves)), (pads_fly, full_fly, halves_fly), "{code:?}");
        }
        // Over the whole frame WASD flies instead of driving the full keyboard's car, the arrows keep driving.
        let mut pad = Pad::default();
        for (code, flying) in [(KeyCode::KeyW, true), (KeyCode::ArrowUp, false)] {
            let keys = held(code);
            assert_eq!(spectator_move(&full, &keys, true).held, flying, "{code:?}");
            assert_eq!(controls(Device::Keyboard, &keys, &mut pad, true).gas, !flying, "{code:?}");
        }
        assert!(!spectator_move(&halves, &held(KeyCode::KeyW), true).held);
    }

    #[test]
    fn keyboard_halves_never_share_a_key() {
        let mut keys = KeyState::new(crate::input::Layout::WithExtras);
        for a in PlayerAction::ALL {
            for k in keys.map().player_keys(&Seat::Left, a) {
                assert_eq!(keys.map().player_actions(&Seat::Right, k).count(), 0, "{k:?}");
            }
        }
        keys.set(KeyCode::KeyW, true);
        keys.set(KeyCode::ArrowLeft, true);
        let mut pad = Pad::default();
        let a = controls(Device::Wasd, &keys, &mut pad, false);
        let b = controls(Device::Arrows, &keys, &mut pad, false);
        assert!(a.gas && !a.left && !b.gas && b.left);
    }

    #[test]
    fn checkpoint_board_compares_with_the_fastest_other_player() {
        let mut b = CheckpointBoard::new(3);
        assert_eq!(b.observe(0, 0, 1, 5000), None);
        let s = b.observe(1, 0, 1, 5400).unwrap();
        assert_eq!((s.index, s.diff_ms), (0, 400));
        let s = b.observe(2, 0, 1, 4900).unwrap();
        assert_eq!(s.diff_ms, -100);
        // A restart forgets the player's own times only.
        assert_eq!(b.observe(0, 1, 0, 0), None);
        let s = b.observe(0, 1, 1, 5000).unwrap();
        assert_eq!(s.diff_ms, 100);
    }

    #[test]
    fn ranking_puts_unfinished_players_last() {
        let mut setup = Setup { layout: Layout::SideBySide, devices: vec![Device::Wasd, Device::Arrows, Device::Pad(0)], names: Vec::new(), mode: Default::default(), extra: Default::default(), stagger_ms: 0 };
        let r = ranking(&setup, "Player", &[None, Some(30_000), Some(29_000)]);
        assert_eq!(r.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["Player 3", "Player 2", "Player 1"]);
        setup.names = vec!["Ann".into(), "Bo".into(), String::new()];
        let r = ranking(&setup, "Player", &[None, Some(30_000), Some(29_000)]);
        assert_eq!(r.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["Player 3", "Bo", "Ann"]);
    }

    #[test]
    fn no_choice_of_devices_gives_one_to_two_players() {
        for (players, pads) in [(2, 0), (2, 1), (3, 1), (3, 4), (4, 2), (4, 3), (4, 4)] {
            let pads: Vec<usize> = (0..pads).map(|p| 10 + p).collect();
            let mut seats: Vec<Option<Device>> = default_devices(players, &pads).unwrap().into_iter().map(Some).collect();
            let mut had = vec![Vec::new(); players];
            // Every order of clicks up to four, one after the other.
            for step in 0..players.pow(4) * 4 {
                let seat = (step / players.pow((step % 4) as u32)) % players;
                assert!(choose_device(&mut seats, seat, &pads));
                for (k, s) in seats.iter().enumerate() {
                    let others: Vec<Device> = seats.iter().enumerate().filter(|(i, _)| *i != k).filter_map(|(_, s)| *s).collect();
                    let d = s.expect("a seat keeps a device");
                    assert!(device_free(d, &others), "{players} players: {seats:?}");
                    if !had[k].contains(&d) {
                        had[k].push(d);
                    }
                }
            }
            for (k, h) in had.iter().enumerate() {
                for d in [Device::Wasd, Device::Arrows].into_iter().chain(pads.iter().map(|p| Device::Pad(*p))) {
                    assert!(h.contains(&d), "{players} players, {} pads: player {} never got {d:?}", pads.len(), k + 1);
                }
            }
        }
    }

    #[test]
    fn a_click_on_the_device_takes_the_next_free_one() {
        let mut s = vec![Some(Device::Wasd), Some(Device::Arrows)];
        assert!(choose_device(&mut s, 0, &[]));
        assert_eq!(s, [Some(Device::Arrows), Some(Device::Wasd)], "two keyboard players trade halves");
        assert!(choose_device(&mut s, 0, &[7, 9]));
        assert_eq!(s, [Some(Device::Pad(7)), Some(Device::Wasd)]);
        assert!(choose_device(&mut s, 1, &[7, 9]));
        assert_eq!(s[1], Some(Device::Arrows));
        assert!(choose_device(&mut s, 1, &[7, 9]));
        assert_eq!(s[1], Some(Device::Pad(9)), "the pad in use is skipped");
        let mut s = vec![Some(Device::Keyboard), None];
        assert!(choose_device(&mut s, 1, &[]));
        assert_eq!(s, [Some(Device::Wasd), Some(Device::Arrows)]);
        let mut s = vec![Some(Device::Wasd), Some(Device::Arrows), None];
        assert!(!choose_device(&mut s, 2, &[]), "nothing left");
        assert_eq!(s[2], None);
    }

    #[test]
    fn seats_are_saved_and_read_back() {
        let p = Party {
            hotseat: vec![Some("Ann".into()), None, Some("Bo Two".into())],
            hotseat_setup: crate::hotseat::Setup { mode: crate::hotseat::Mode::Tries, rounds: 7, ..Default::default() },
            split_layout: Layout::Stacked,
            split_mode: crate::split_mode::Settings { mode: crate::split_mode::Mode::Laps, ..Default::default() },
            split: vec![(Some("Ann".into()), Some(SavedDevice::Wasd)), (Some("Bo Two".into()), Some(SavedDevice::Pad(2))), (None, None)],
        };
        assert_eq!(Party::parse(&p.to_text()), p);
        assert_eq!(Party::parse("split=pad0\tX\nsplit=joystick\t\ngarbage"), Party {
            split: vec![(Some("X".into()), None), (None, None)],
            ..Party::default()
        });
        assert_eq!(SavedDevice::Pad(2).device(&[7, 9]), Some(Device::Pad(9)));
        assert_eq!(SavedDevice::Pad(3).device(&[7, 9]), None, "a gamepad that is not connected leaves the seat waiting");
        assert_eq!(SavedDevice::of(Device::Pad(9), &[7, 9]), Some(SavedDevice::Pad(2)));
    }

    #[test]
    fn car_sounds_follow_the_views() {
        assert_eq!(sound_mix(1, Layout::SideBySide, 0), (1.0, 0.0));
        let (g, l) = sound_mix(2, Layout::SideBySide, 0);
        assert!((g - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6 && l < 0.0);
        assert!(sound_mix(2, Layout::SideBySide, 1).1 > 0.0);
        assert_eq!(sound_mix(2, Layout::Stacked, 1).1, 0.0);
        let four: Vec<f32> = (0..4).map(|k| sound_mix(4, Layout::Stacked, k).1).collect();
        assert!(four[0] < 0.0 && four[1] > 0.0 && four[2] < 0.0 && four[3] > 0.0);
        assert_eq!(sound_mix(4, Layout::Stacked, 2).0, 0.5);
    }

    #[test]
    fn a_device_serves_one_player_and_the_whole_keyboard_excludes_its_halves() {
        assert!(!device_free(Device::Wasd, &[Device::Keyboard]));
        assert!(!device_free(Device::Keyboard, &[Device::Arrows]));
        assert!(device_free(Device::Arrows, &[Device::Wasd, Device::Pad(3)]));
        assert!(!device_free(Device::Pad(3), &[Device::Pad(3)]));
        assert!(device_free(Device::Pad(4), &[Device::Pad(3)]));
        let tr = |m: &str| m.to_string();
        assert_eq!(device_label(Device::Pad(9), "", &[4, 9], &tr), "Gamepad 2");
    }
}
