//! Settings as TOML under `%LOCALAPPDATA%\tmnf-rust\settings.toml`.
//!
//! Every field has a default (`#[serde(default)]`): missing fields and newer versions do not break old files.
//! Unknown fields are ignored. `normalize()` fills in missing bindings and clamps values.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Bindable actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameAction {
    Accelerate,
    Brake,
    SteerLeft,
    SteerRight,
    Respawn,
    Restart,
    CameraNext,
    Horn,
}

impl GameAction {
    pub const ALL: [GameAction; 8] = [
        GameAction::Accelerate,
        GameAction::Brake,
        GameAction::SteerLeft,
        GameAction::SteerRight,
        GameAction::Respawn,
        GameAction::Restart,
        GameAction::CameraNext,
        GameAction::Horn,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GameAction::Accelerate => "Accelerate",
            GameAction::Brake => "Brake / reverse",
            GameAction::SteerLeft => "Steer left",
            GameAction::SteerRight => "Steer right",
            GameAction::Respawn => "Back to checkpoint",
            GameAction::Restart => "Restart",
            GameAction::CameraNext => "Switch camera",
            GameAction::Horn => "Horn",
        }
    }

    /// The action's name in the original's table ([`INPUT_ACTIONS`]); `CameraNext` is a client extra.
    pub fn original_name(self) -> Option<&'static str> {
        Some(match self {
            GameAction::Accelerate => "Accelerate",
            GameAction::Brake => "Brake",
            GameAction::SteerLeft => "Steer left",
            GameAction::SteerRight => "Steer right",
            GameAction::Respawn => "Respawn",
            GameAction::Restart => "Give up",
            GameAction::Horn => "Horn",
            GameAction::CameraNext => return None,
        })
    }
}

/// Gamepad buttons, named as in gilrs (`South` = A, `East` = B, `West` = X, `North` = Y).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum GpButton {
    South,
    East,
    North,
    West,
    LeftTrigger,
    LeftTrigger2,
    RightTrigger,
    RightTrigger2,
    Select,
    Start,
    Mode,
    LeftThumb,
    RightThumb,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
}

impl GpButton {
    pub const ALL: [GpButton; 17] = [
        GpButton::South,
        GpButton::East,
        GpButton::North,
        GpButton::West,
        GpButton::LeftTrigger,
        GpButton::LeftTrigger2,
        GpButton::RightTrigger,
        GpButton::RightTrigger2,
        GpButton::Select,
        GpButton::Start,
        GpButton::Mode,
        GpButton::LeftThumb,
        GpButton::RightThumb,
        GpButton::DPadUp,
        GpButton::DPadDown,
        GpButton::DPadLeft,
        GpButton::DPadRight,
    ];

    /// The button of its `Debug` name (as the binding list stores it).
    pub fn from_name(name: &str) -> Option<GpButton> {
        GpButton::ALL.into_iter().find(|b| format!("{b:?}") == name)
    }

    /// Display name (Xbox labelling).
    pub fn label(self) -> &'static str {
        match self {
            GpButton::South => "A",
            GpButton::East => "B",
            GpButton::North => "Y",
            GpButton::West => "X",
            GpButton::LeftTrigger => "LB",
            GpButton::LeftTrigger2 => "LT",
            GpButton::RightTrigger => "RB",
            GpButton::RightTrigger2 => "RT",
            GpButton::Select => "Back",
            GpButton::Start => "Start",
            GpButton::Mode => "Guide",
            GpButton::LeftThumb => "L3",
            GpButton::RightThumb => "R3",
            GpButton::DPadUp => "Pad up",
            GpButton::DPadDown => "Pad down",
            GpButton::DPadLeft => "Pad left",
            GpButton::DPadRight => "Pad right",
        }
    }
}

/// Key name in the TOML: the `Debug` name of `winit::keyboard::KeyCode` (`ArrowUp`, `KeyW`, `Enter`, `Space`, ...).
pub fn key_name(code: winit::keyboard::KeyCode) -> String {
    format!("{code:?}")
}

/// Readable label for a key name (`KeyW` -> `W`, `ArrowUp` -> `Arrow up`).
pub fn key_label(name: &str) -> String {
    if let Some(l) = name.strip_prefix("Key")
        && l.len() == 1 {
            return l.to_string();
        }
    if let Some(d) = name.strip_prefix("Digit") {
        return d.to_string();
    }
    if let Some(d) = name.strip_prefix("Numpad") {
        return format!("Num {d}");
    }
    match name {
        "ArrowUp" => "Arrow up",
        "ArrowDown" => "Arrow down",
        "ArrowLeft" => "Arrow left",
        "ArrowRight" => "Arrow right",
        "Enter" => "Enter",
        "Space" => "Space",
        "ShiftLeft" => "Left Shift",
        "ShiftRight" => "Right Shift",
        "ControlLeft" => "Left Ctrl",
        "ControlRight" => "Right Ctrl",
        "AltLeft" => "Left Alt",
        "AltRight" => "Right Alt",
        "Backspace" => "Backspace",
        "Delete" => "Del",
        "Insert" => "Ins",
        "PageUp" => "Page up",
        "PageDown" => "Page down",
        "Backquote" => "^",
        other => other,
    }
    .to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Off,
    Low,
    Medium,
    High,
}

impl Quality {
    pub const ALL: [Quality; 4] = [Quality::Off, Quality::Low, Quality::Medium, Quality::High];
    pub fn label(self) -> &'static str {
        match self {
            Quality::Off => "Off",
            Quality::Low => "Low",
            Quality::Medium => "Medium",
            Quality::High => "High",
        }
    }
}

/// Atlas size of the lightmap bake (`bake::Quality` in tmf-lightmap, `TMF_LIGHTMAP_QUALITY`). 2k like the game's caches;
/// 8k fails on machines with little memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightmapQuality {
    Off,
    K2,
    K4,
    K8,
}

impl LightmapQuality {
    pub const ALL: [LightmapQuality; 4] = [LightmapQuality::Off, LightmapQuality::K2, LightmapQuality::K4, LightmapQuality::K8];
    pub fn label(self) -> &'static str {
        match self {
            LightmapQuality::Off => "Off",
            LightmapQuality::K2 => "2k\u{00B2}",
            LightmapQuality::K4 => "4k\u{00B2}",
            LightmapQuality::K8 => "8k\u{00B2}",
        }
    }
    /// Value for `TMF_LIGHTMAP_QUALITY`.
    pub fn env_value(self) -> &'static str {
        match self {
            LightmapQuality::Off => "off",
            LightmapQuality::K2 => "2k",
            LightmapQuality::K4 => "4k",
            LightmapQuality::K8 => "8k",
        }
    }
}

/// Texture resolution (`TexturesQuality` of the original): mip levels skipped when a texture is loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextureDetail {
    Full,
    Half,
    Quarter,
}

impl TextureDetail {
    pub const ALL: [TextureDetail; 3] = [TextureDetail::Full, TextureDetail::Half, TextureDetail::Quarter];
    pub fn label(self) -> &'static str {
        match self {
            TextureDetail::Full => "Full",
            TextureDetail::Half => "Half",
            TextureDetail::Quarter => "Quarter",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Graphics {
    pub resolution: [u32; 2],
    pub fullscreen: bool,
    pub vsync: bool,
    /// 0 = unbegrenzt.
    pub fps_limit: u32,
    /// 1 = off, otherwise 2, 4, 8.
    pub msaa: u8,
    /// 1 = off, otherwise 2, 4, 8, 16.
    pub anisotropy: u8,
    /// Real-time shadows: `Off` disables them; the levels go 1:1 to `SceneRenderer::set_quality`.
    pub shadows: Quality,
    /// Geometry details: particle quality and `RenderQuality::detail`.
    pub detail: Quality,
    /// Shader quality (`RenderQuality::shader_quality`).
    pub shader_quality: Quality,
    /// Dynamic colours (`RenderQuality::dynamic_colors`).
    pub dynamic_colors: bool,
    /// Motion blur (original configuration), the renderer effect follows.
    pub motion_blur: bool,
    /// Water as geometry (`RenderQuality::water_geometry`).
    pub water_geometry: bool,
    /// High-quality trees (`RenderQuality::high_quality_trees`).
    pub high_quality_trees: bool,
    /// Atlas size of the own lightmap bake (tracks without a game cache); applies from the next start.
    pub lightmap_quality: LightmapQuality,
    /// Texture resolution (`TexturesQuality`); applies to textures loaded afterwards (next race).
    pub texture_detail: TextureDetail,
    /// Post-processing (`PostFxEnable`, `ForceFxBloom`): `tmf_render::Settings::post_fx`.
    pub post_fx: bool,
    /// Car particle quality (`TmCarParticlesQuality`): tyre smoke, sparks, dust.
    pub car_particles: Quality,
    /// Target monitor name (`None` = system primary monitor).
    pub monitor: Option<String>,
    /// Force bloom pass (`ForceFxBloom` in original display config).
    pub force_bloom: bool,
    /// Stadium water geometry (`StadiumWater` in original display config).
    pub stadium_water_geometry: bool,
    /// Improved look (`SceneRenderer::set_improved`): soft sun shadows, light shafts, water glint, neon and lamp
    /// glow, night sky. Not in the original, so off by default and not part of the quality presets.
    pub improved_look: bool,
    /// Strength of each effect of the improved look; not in the menu (the menu has one switch).
    pub improved_strength: ImprovedStrength,
}

/// Strength per effect of the improved look in percent (`tmf_render::ImprovedStrength`): 100 = default, 0 = off,
/// 200 = twice as strong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImprovedStrength {
    /// Soft sun shadows (penumbra width).
    pub shadows: u16,
    /// Light shafts towards the sun.
    pub shafts: u16,
    /// Clearer water mirror and sun glint.
    pub water: u16,
    /// Glow of lamps, floodlights and neon strips.
    pub glow: u16,
    /// Milky way and stars at night.
    pub night_sky: u16,
    /// Contact shadows (ambient occlusion).
    pub ao: u16,
    /// How much darker the night is.
    pub grade: u16,
    /// Shadows of the floodlights at night.
    pub spot_shadows: u16,
    pub clouds: u16,
    pub beams: u16,
}

impl Default for ImprovedStrength {
    fn default() -> Self {
        ImprovedStrength {
            shadows: 100,
            shafts: 100,
            water: 100,
            glow: 100,
            night_sky: 100,
            ao: 100,
            grade: 100,
            spot_shadows: 100,
            clouds: 100,
            beams: 100,
        }
    }
}

impl Default for Graphics {
    fn default() -> Self {
        Graphics {
            resolution: [1920, 1080],
            fullscreen: false,
            vsync: false,
            fps_limit: 0,
            msaa: 8,
            anisotropy: 16,
            shadows: Quality::High,
            detail: Quality::High,
            shader_quality: Quality::High,
            dynamic_colors: true,
            motion_blur: false,
            water_geometry: true,
            high_quality_trees: true,
            lightmap_quality: LightmapQuality::K2,
            texture_detail: TextureDetail::Full,
            // On like the original profile (PostFxEnable); also fills the field in older settings files.
            post_fx: true,
            car_particles: Quality::High,
            monitor: None,
            force_bloom: false,
            stadium_water_geometry: true,
            improved_look: false,
            improved_strength: ImprovedStrength::default(),
        }
    }
}

impl Graphics {
    /// Full optics preset used as initial graphics configuration for fresh installs.
    pub fn maximum() -> Self {
        Graphics {
            msaa: 8,
            anisotropy: 16,
            shadows: Quality::High,
            detail: Quality::High,
            shader_quality: Quality::High,
            dynamic_colors: true,
            motion_blur: true,
            water_geometry: true,
            high_quality_trees: true,
            lightmap_quality: LightmapQuality::K4,
            texture_detail: TextureDetail::Full,
            post_fx: true,
            car_particles: Quality::High,
            force_bloom: true,
            stadium_water_geometry: true,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraView {
    Chase,
    Cockpit,
    Far,
}

impl CameraView {
    pub const ALL: [CameraView; 3] = [CameraView::Chase, CameraView::Cockpit, CameraView::Far];
    pub fn label(self) -> &'static str {
        match self {
            CameraView::Chase => "Behind the car",
            CameraView::Cockpit => "Cockpit",
            CameraView::Far => "Far behind",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera {
    /// Vertical field of view in degrees.
    pub fov_deg: f32,
    pub default_view: CameraView,
    /// Distance of the chase camera in metres.
    pub distance: f32,
    pub height: f32,
    /// 0 = rigid, 1 = very sluggish.
    pub smoothing: f32,
    pub shake: bool,
}

/// Original chase camera values (`CHASE_*` and `FOV_Y_DEG` in tmf-client `camera.rs`); the settings of older versions
/// stored 90 / 8 / 2.5 as defaults, `normalize` maps those to these.
pub const DEFAULT_FOV_DEG: f32 = 75.0;
pub const DEFAULT_CHASE_DISTANCE: f32 = 7.0;
pub const DEFAULT_CHASE_HEIGHT: f32 = 2.4;
pub const DEFAULT_SMOOTHING: f32 = 0.35;

impl Default for Camera {
    fn default() -> Self {
        Camera {
            fov_deg: DEFAULT_FOV_DEG,
            default_view: CameraView::Chase,
            distance: DEFAULT_CHASE_DISTANCE,
            height: DEFAULT_CHASE_HEIGHT,
            smoothing: DEFAULT_SMOOTHING,
            shake: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// Sound on/off; off = no audio device is opened.
    pub enabled: bool,
    pub master: f32,
    pub effects: f32,
    pub music: f32,
    pub engine: f32,
    pub mute_in_background: bool,
    /// Name of the output device (`tmf_audio::output_devices`); `None` = system default.
    #[serde(default)]
    pub device: Option<String>,
}

impl Default for Audio {
    fn default() -> Self {
        Audio { enabled: true, master: 0.8, effects: 1.0, music: 0.5, engine: 0.9, mute_in_background: true, device: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Interface {
    /// Extra factor on the UI size (1.0 = fits the window height).
    pub ui_scale: f32,
    pub show_fps: bool,
    /// Add-ons and news in the middle of the main menu; off = empty as in the original offline.
    pub start_pages: bool,
    /// The menu of mods and add-ons (Insert) also without any switched on; with one it is always there.
    pub mod_menu: bool,
}

impl Default for Interface {
    fn default() -> Self {
        Interface { ui_scale: 1.0, show_fps: false, start_pages: true, mod_menu: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    /// Keyboard bindings: action -> key names (`key_name`). Up to two per action in the UI.
    pub keyboard: BTreeMap<GameAction, Vec<String>>,
    /// Gamepad bindings: action -> buttons (triggers count as buttons). Analogue steering is fixed to the left stick.
    #[serde(deserialize_with = "known_buttons")]
    pub gamepad: BTreeMap<GameAction, Vec<GpButton>>,
    /// Dead zone of the left stick as in the game's `SetAnalogSensitivity` (0.01..0.9, original 0.1).
    pub dead_zone: f32,
    /// Stick sensitivity as in the game (1..10, original 1): the stick reaches full lock earlier.
    pub sensitivity: f32,
    /// Preferred gamepad device name (`None` = automatic).
    pub preferred_gamepad: Option<String>,
    /// Enable gamepad vibration / rumble (`InputsEnableRumble` in original config).
    pub rumble: bool,
    /// Freeze unused analog axes (`InputsFreezeUnusedAxes` in original config).
    pub freeze_unused_axes: bool,
    /// The original's binding list of the inputs page (all actions, keyboard and pad, in list order). The entries
    /// of the [`GameAction`]s mirror `keyboard`/`gamepad`; see [`Controls::sync_list`] and [`Controls::sync_maps`].
    pub bindings: Vec<Binding>,
    /// What the players changed beside that list: split screen, single controllers, the keys of the added modes.
    pub players: crate::player_keys::Players,
}

/// A button of another version or a typing mistake costs only itself, not the whole file. An action left without any gets
/// its default ([`Settings::normalize`]).
fn known_buttons<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<GameAction, Vec<GpButton>>, D::Error> {
    let all = BTreeMap::<GameAction, Vec<String>>::deserialize(d)?;
    let known = |v: Vec<String>| {
        let good: Vec<GpButton> = v.iter().filter_map(|n| GpButton::from_name(n)).collect();
        (v.is_empty() || !good.is_empty()).then_some(good)
    };
    Ok(all.into_iter().filter_map(|(a, v)| Some((a, known(v)?))).collect())
}

/// Ranges of the original pad settings (analysis of the original executable).
pub const DEAD_ZONE_RANGE: (f32, f32) = (0.01, 0.9);
pub const SENSITIVITY_RANGE: (f32, f32) = (1.0, 10.0);
pub const DEFAULT_DEAD_ZONE: f32 = 0.1;
pub const DEFAULT_SENSITIVITY: f32 = 1.0;

impl Default for Controls {
    fn default() -> Self {
        use GameAction::*;
        let k = |names: &[&str]| names.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        // The original table (`ORIGINAL_KEYS` in tmf-client) without the client extras (WASD): an action whose
        // keys equal this default keeps the extras, any other binding replaces all keys of the action.
        let keyboard = BTreeMap::from([
            (Accelerate, k(&["ArrowUp", "ShiftRight"])),
            (Brake, k(&["ArrowDown"])),
            (SteerLeft, k(&["ArrowLeft"])),
            (SteerRight, k(&["ArrowRight"])),
            (Respawn, k(&["Enter", "ControlRight"])),
            (Restart, k(&["Delete", "Backspace"])),
            (Horn, k(&["Numpad0"])),
            // No key: the original has no "next camera" action (47-entry table, analysis of the original executable only knows the
            // camera keys) and its C is "Open/close chat".
            (CameraNext, Vec::new()),
        ]);
        let gamepad = BTreeMap::from([
            (Accelerate, vec![GpButton::RightTrigger2, GpButton::South]),
            (Brake, vec![GpButton::LeftTrigger2, GpButton::West]),
            (SteerLeft, vec![]),
            (SteerRight, vec![]),
            (Respawn, vec![GpButton::North]),
            (Restart, vec![GpButton::East]),
            (CameraNext, vec![GpButton::RightThumb]),
            (Horn, vec![GpButton::Start]),
        ]);
        Controls {
            keyboard,
            gamepad,
            dead_zone: DEFAULT_DEAD_ZONE,
            sensitivity: DEFAULT_SENSITIVITY,
            preferred_gamepad: None,
            rumble: true,
            freeze_unused_axes: true,
            bindings: default_bindings(),
            players: Default::default(),
        }
    }
}

impl Controls {
    /// The pad table of versions before the pad bindings took effect (nothing read it then).
    fn legacy_gamepad() -> BTreeMap<GameAction, Vec<GpButton>> {
        use GameAction::*;
        BTreeMap::from([
            (Accelerate, vec![GpButton::RightTrigger2]),
            (Brake, vec![GpButton::LeftTrigger2]),
            (SteerLeft, vec![GpButton::DPadLeft]),
            (SteerRight, vec![GpButton::DPadRight]),
            (Respawn, vec![GpButton::North]),
            (Restart, vec![GpButton::Select]),
            (CameraNext, vec![GpButton::West]),
        ])
    }

    pub fn keys(&self, a: GameAction) -> &[String] {
        self.keyboard.get(&a).map_or(&[], Vec::as_slice)
    }

    pub fn buttons(&self, a: GameAction) -> &[GpButton] {
        self.gamepad.get(&a).map_or(&[], Vec::as_slice)
    }

    /// Which actions does this key have? (A key belongs to at most one action, see `bind_key`.)
    pub fn action_for_key(&self, code: winit::keyboard::KeyCode) -> Option<GameAction> {
        let name = key_name(code);
        self.keyboard.iter().find(|(_, v)| v.contains(&name)).map(|(a, _)| *a)
    }

    pub fn action_for_button(&self, b: GpButton) -> Option<GameAction> {
        self.gamepad.iter().find(|(_, v)| v.contains(&b)).map(|(a, _)| *a)
    }

    /// Binds slot `slot` (0 or 1) of the action to `key`; removes the key from every other binding.
    pub fn bind_key(&mut self, action: GameAction, slot: usize, key: &str) {
        for v in self.keyboard.values_mut() {
            v.retain(|k| k != key);
        }
        let v = self.keyboard.entry(action).or_default();
        if slot < v.len() {
            v[slot] = key.to_string();
        } else {
            v.push(key.to_string());
        }
        v.truncate(2);
    }

    pub fn clear_key(&mut self, action: GameAction, slot: usize) {
        if let Some(v) = self.keyboard.get_mut(&action)
            && slot < v.len() {
                v.remove(slot);
            }
    }

    /// Binds the gamepad button of the action (one per action); removes it from other actions.
    pub fn bind_button(&mut self, action: GameAction, b: GpButton) {
        for v in self.gamepad.values_mut() {
            v.retain(|x| *x != b);
        }
        self.gamepad.insert(action, vec![b]);
    }

    pub fn clear_button(&mut self, action: GameAction) {
        self.gamepad.insert(action, Vec::new());
    }

    /// Inputs of `action` on `device`, in list order.
    pub fn inputs(&self, action: &str, device: BindDevice) -> Vec<String> {
        self.bindings.iter().filter(|b| b.action == action && b.device == device).map(|b| b.input.clone()).collect()
    }

    /// When the bindings are cleared in the original: every binding of the action on the device goes; the original fills
    /// each hole with the last entry, which reorders the list.
    fn clear_bindings(&mut self, action: &str, device: BindDevice) {
        let mut i = 0;
        while i < self.bindings.len() {
            if self.bindings[i].action == action && self.bindings[i].device == device {
                self.bindings.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }

    /// Binding an input as the original does: an input that is bound already changes its action in place,
    /// a new one is appended.
    fn set_binding(&mut self, action: &str, device: BindDevice, input: &str) {
        match self.bindings.iter_mut().find(|b| b.device == device && b.input == input) {
            Some(b) => b.action = action.to_string(),
            None => self.bindings.push(Binding { action: action.to_string(), device, input: input.to_string() }),
        }
    }

    /// Pad buttons that open the menu in a race; Start as long as none is bound.
    pub fn menu_buttons(&self) -> Vec<GpButton> {
        let bound: Vec<GpButton> = self.inputs("Menu", BindDevice::Pad).iter().filter_map(|n| GpButton::from_name(n)).collect();
        if bound.is_empty() { vec![GpButton::Start] } else { bound }
    }

    /// The action an input is bound to (the first entry with this input).
    pub fn binding_owner(&self, device: BindDevice, input: &str) -> Option<&str> {
        self.bindings.iter().find(|b| b.device == device && b.input == input).map(|b| b.action.as_str())
    }

    /// Assigning a binding as the original does: the action keeps the new input and, unless the new input was
    /// one of them, the first of its old inputs on that device; an input of another action moves over.
    pub fn assign(&mut self, action: &str, device: BindDevice, input: &str) {
        self.players.take(device, input);
        let old = self.inputs(action, device);
        let found = old.iter().any(|o| o == input);
        self.clear_bindings(action, device);
        self.set_binding(action, device, input);
        if let Some(first) = old.first().filter(|_| !found) {
            self.set_binding(action, device, first);
        }
        self.sync_maps();
    }

    /// Removes every input of `action` on `device` (as the original's `ClearBindings`), for editors of the whole list
    /// such as the launcher.
    pub fn clear(&mut self, action: &str, device: BindDevice) {
        self.clear_bindings(action, device);
        self.sync_maps();
    }

    /// "Default": all bindings
    /// go, then every device gets the defaults.
    pub fn restore_defaults(&mut self) {
        self.bindings = default_bindings();
        self.players.keyboard.clear();
        self.players.pads.clear();
        self.sync_maps();
    }

    /// The action's bindings in the order of the inputs page: list order,
    /// sorted by device kind (keyboard 0, pad 2, a pad that is not connected 3) with a `qsort`, then
    /// only connected devices. Up to eight entries `qsort` is a selection sort that swaps the largest to the end, and
    /// the comparator never returns 0, so two keys of a device change places. Longer lists use the same sort
    /// here (the original would use its quicksort; assigning never makes more than two per device).
    pub fn shown_bindings(&self, action: &str, pad: bool) -> Vec<&Binding> {
        let mut v: Vec<(&Binding, u8)> = self
            .bindings
            .iter()
            .filter(|b| b.action == action)
            .map(|b| (b, if b.device == BindDevice::Keyboard { 0 } else if pad { 2 } else { 3 }))
            .collect();
        sort_by_device_kind(&mut v);
        v.into_iter().filter(|(_, k)| *k != 3).map(|(b, _)| b).collect()
    }

    /// List -> `keyboard`/`gamepad` for the actions the client drives with.
    pub fn sync_maps(&mut self) {
        for a in GameAction::ALL {
            let Some(name) = a.original_name() else { continue };
            let keys = self.inputs(name, BindDevice::Keyboard);
            self.keyboard.insert(a, keys);
            let pad = self.inputs(name, BindDevice::Pad).iter().filter_map(|n| GpButton::from_name(n)).collect();
            self.gamepad.insert(a, pad);
        }
    }

    /// `keyboard`/`gamepad` -> list, for each action whose inputs differ as a set (another tool, the launcher,
    /// changed the maps). Inputs of other actions move over as in the original.
    pub fn sync_list(&mut self) {
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v
        };
        for a in GameAction::ALL {
            let Some(name) = a.original_name() else { continue };
            let pad: Vec<String> = self.buttons(a).iter().map(|b| format!("{b:?}")).collect();
            for (device, want) in [(BindDevice::Keyboard, self.keys(a).to_vec()), (BindDevice::Pad, pad)] {
                if sorted(want.clone()) != sorted(self.inputs(name, device)) {
                    // Not an exe operation: stable removal, the maps' order, other actions' entries stay put.
                    self.bindings.retain(|b| b.device != device || (b.action != name && !want.contains(&b.input)));
                    self.bindings.extend(want.iter().map(|i| Binding { action: name.to_string(), device, input: i.clone() }));
                }
            }
        }
    }
}

/// Marker in the data folder: whether the bindings follow the original's profile (`... adopted`) or are the player's own
/// (`... own`, never overwritten by the profile again); read by `tmf-client` `profile_keys`.
pub const KEYS_MARKER_FILE: &str = "keys-adopted";
pub const KEYS_MARKER_OWN: &str = "keys-adopted v3 pad own\n";

pub fn keys_marker_path() -> Option<PathBuf> {
    tmf_paths::data_dir().map(|d| d.join(KEYS_MARKER_FILE))
}

/// The player changed the bindings (client inputs page or launcher).
pub fn mark_bindings_own() {
    if let Some(m) = keys_marker_path() {
        let _ = std::fs::write(m, KEYS_MARKER_OWN);
    }
}

/// The original's sort of one action's bindings by device kind (a `qsort`):
/// for up to eight entries a selection sort that swaps the largest kind to the end; the comparator returns 1 or -1,
/// never 0, so entries of the same kind change places.
pub fn sort_by_device_kind<T>(v: &mut [(T, u8)]) {
    let mut hi = v.len();
    while hi > 1 {
        let mut max = 0;
        for p in 1..hi {
            if v[p].1 > v[max].1 {
                max = p;
            }
        }
        v.swap(max, hi - 1);
        hi -= 1;
    }
}

/// Device of a binding of the inputs page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindDevice {
    Keyboard,
    Pad,
}

/// One entry of the original's binding list (analysis of the original executable: action, device, object). A key is the
/// winit `KeyCode` name ([`key_name`]), a pad input a gilrs button ([`GpButton`]) or axis name (`LeftStickX`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "(String, BindDevice, String)", into = "(String, BindDevice, String)")]
pub struct Binding {
    pub action: String,
    pub device: BindDevice,
    pub input: String,
}

impl From<(String, BindDevice, String)> for Binding {
    fn from((action, device, input): (String, BindDevice, String)) -> Self {
        Binding { action, device, input }
    }
}

impl From<Binding> for (String, BindDevice, String) {
    fn from(b: Binding) -> Self {
        (b.action, b.device, b.input)
    }
}

/// The game's action table: name and
/// whether it is analog. Names with `_` are not listed on the inputs page and their inputs are reserved.
pub const INPUT_ACTIONS: [(&str, bool); 47] = [
    ("Menu", false),
    ("Give up", false),
    ("Respawn", false),
    ("Accelerate", false),
    ("Brake", false),
    ("Accelerate (analog)", true),
    ("Steer left", false),
    ("Steer right", false),
    ("Steer (analog)", true),
    ("Horn", false),
    ("Chat", false),
    ("_Vote Yes", false),
    ("_Vote No", false),
    ("Do screenShot", false),
    ("Save replay", false),
    ("Open/close chat", false),
    ("Show/hide ghost", false),
    ("Show/hide opponents", false),
    ("Enable head track", false),
    ("Show/hide scores", false),
    ("Show/hide car names", false),
    ("CameraUp", false),
    ("CameraDown", false),
    ("CameraResetParams", false),
    ("SwitchInterface", false),
    ("CameraPanMode", false),
    ("Decrease cam fov", false),
    ("Increase cam fov", false),
    ("Spectator camera : Follow", false),
    ("Spectator camera : Free", false),
    ("Spectator camera : Replay", false),
    ("Spectator camera free : Save preset", false),
    ("Camera key 1", false),
    ("Camera Key 2", false),
    ("Camera Key 3", false),
    ("Camera Key 4", false),
    ("Camera Key 5", false),
    ("Camera Key 6", false),
    ("Camera Key 7", false),
    ("Camera Key 8", false),
    ("Camera Key 9", false),
    ("Camera Key 0", false),
    ("Prev score page ", false),
    ("Next score page ", false),
    ("Analyzer", false),
    ("_FakeFinishLine", false),
    ("_FakeIsRaceRunning", false),
];

/// Actions of the race's free camera (camera key 7) in the order forward, back, left, right, up, down
/// (analysis of the original executable: Camera Key 8/5/4/6 as its secondary keys, CameraUp/CameraDown).
pub const FREE_CAMERA_ACTIONS: [&str; 6] = ["Camera Key 8", "Camera Key 5", "Camera Key 4", "Camera Key 6", "CameraUp", "CameraDown"];

/// The rows of the inputs page: the actions without `_`, in table order.
pub fn page_actions() -> impl Iterator<Item = (&'static str, bool)> {
    INPUT_ACTIONS.into_iter().filter(|(n, _)| !n.starts_with('_'))
}

/// Keyboard defaults of the original (mode 0) in its order, as DirectInput names.
const DEFAULT_KEYS: [(&str, &[&str]); 45] = [
    ("Menu", &["ESCAPE"]),
    ("Give up", &["DELETE", "BACK"]),
    ("Respawn", &["RETURN", "RCONTROL"]),
    ("Accelerate", &["UP", "RSHIFT"]),
    ("Brake", &["DOWN"]),
    ("Steer left", &["LEFT"]),
    ("Steer right", &["RIGHT"]),
    ("Horn", &["NUMPAD0"]),
    ("Chat", &["SPACE"]),
    ("_Vote Yes", &["F1"]),
    ("_Vote No", &["F2"]),
    ("Do screenShot", &["F10"]),
    ("Save replay", &["S"]),
    ("Open/close chat", &["C"]),
    ("Show/hide ghost", &["G"]),
    ("Show/hide opponents", &["O"]),
    ("Enable head track", &["H"]),
    ("Show/hide scores", &["TAB"]),
    ("Show/hide car names", &["GRAVE"]),
    ("CameraUp", &["PRIOR"]),
    ("CameraDown", &["NEXT"]),
    ("CameraResetParams", &["DIVIDE"]),
    ("SwitchInterface", &["MULTIPLY"]),
    ("CameraPanMode", &["LMENU"]),
    ("Decrease cam fov", &["SUBTRACT"]),
    ("Increase cam fov", &["ADD"]),
    ("Spectator camera : Follow", &["F5"]),
    ("Spectator camera : Free", &["F6"]),
    ("Spectator camera : Replay", &["F7"]),
    ("Spectator camera free : Save preset", &["LCONTROL"]),
    ("Camera key 1", &["1", "NUMPAD1"]),
    ("Camera Key 2", &["2", "NUMPAD2"]),
    ("Camera Key 3", &["3", "NUMPAD3"]),
    ("Camera Key 4", &["4", "NUMPAD4"]),
    ("Camera Key 5", &["5", "NUMPAD5"]),
    ("Camera Key 6", &["6", "NUMPAD6"]),
    ("Camera Key 7", &["7", "NUMPAD7"]),
    ("Camera Key 8", &["8", "NUMPAD8"]),
    ("Camera Key 9", &["9", "NUMPAD9"]),
    ("Camera Key 0", &["0"]),
    ("Prev score page ", &["HOME"]),
    ("Next score page ", &["END"]),
    ("Analyzer", &["MINUS"]),
    ("_FakeFinishLine", &[]),
    ("_FakeIsRaceRunning", &[]),
];

/// Pad defaults. The original's (DirectInput buttons 0/6 gas, 1/4 brake, 2 respawn, 5 give up, 7 horn, 8 menu, X axis
/// steering) do not fit an XInput pad; these are the client's choice.
const DEFAULT_PAD: [(&str, &[&str]); 6] = [
    ("Give up", &["East"]),
    ("Respawn", &["North"]),
    ("Accelerate", &["RightTrigger2", "South"]),
    ("Brake", &["LeftTrigger2", "West"]),
    ("Steer (analog)", &["LeftStickX"]),
    ("Horn", &["Start"]),
];

/// The list after "Default": the keyboard, then the pad (the original walks
/// keyboards, mice, pads).
pub fn default_bindings() -> Vec<Binding> {
    let mut v = Vec::new();
    for (device, table) in [(BindDevice::Keyboard, &DEFAULT_KEYS[..]), (BindDevice::Pad, &DEFAULT_PAD[..])] {
        for (action, inputs) in table {
            for i in *inputs {
                let input = if device == BindDevice::Keyboard { dik_to_winit(i).unwrap_or_default() } else { i.to_string() };
                v.push(Binding { action: action.to_string(), device, input });
            }
        }
    }
    v
}

/// The original's key table (0x90 entries sorted by DirectInput name):
/// a keyboard object number of a profile binding is an index into it.
pub const KEY_TABLE: [&str; 144] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "A", "ABNT_C1", "ABNT_C2", "ADD", "APOSTROPHE", "APPS", "AT",
    "AX", "B", "BACK", "BACKSLASH", "C", "CALCULATOR", "CAPITAL", "COLON", "COMMA", "CONVERT", "D", "DECIMAL",
    "DELETE", "DIVIDE", "DOWN", "E", "END", "EQUALS", "ESCAPE", "F", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8",
    "F9", "F10", "F11", "F12", "F13", "F14", "F15", "G", "GRAVE", "H", "HOME", "I", "INSERT", "J", "K", "KANA",
    "KANJI", "L", "LBRACKET", "LCONTROL", "LEFT", "LMENU", "LSHIFT", "LWIN", "M", "MAIL", "MEDIASELEC", "MEDIASTOP",
    "MINUS", "MULTIPLY", "MUTE", "MYCOMPUTER", "N", "NEXT", "NEXTTRACK", "NOCONVERT", "NUMLOCK", "NUMPAD0",
    "NUMPAD1", "NUMPAD2", "NUMPAD3", "NUMPAD4", "NUMPAD5", "NUMPAD6", "NUMPAD7", "NUMPAD8", "NUMPAD9", "NUMPADCOMMA",
    "NUMPADENTER", "NUMPADEQUALS", "O", "OEM_102", "P", "PAUSE", "PERIOD", "PLAYPAUSE", "POWER", "PREVTRACK",
    "PRIOR", "Q", "R", "RBRACKET", "RCONTROL", "RETURN", "RIGHT", "RMENU", "RSHIFT", "RWIN", "S", "SCROLL",
    "SEMICOLON", "SLASH", "SLEEP", "SPACE", "STOP", "SUBTRACT", "SYSRQ", "T", "TAB", "U", "UNDERLINE", "UNLABELED",
    "UP", "V", "VOLUMEDOWN", "VOLUMEUP", "W", "WAKE", "WEBBACK", "WEBFAVORITES", "WEBFORWARD", "WEBHOME",
    "WEBREFRESH", "WEBSEARCH", "WEBSTOP", "X", "Y", "YEN", "Z",
];

/// DirectInput key name to the winit `KeyCode` name ([`key_name`]).
pub fn dik_to_winit(dik: &str) -> Option<String> {
    let s = match dik {
        "ADD" => "NumpadAdd",
        "APOSTROPHE" => "Quote",
        "BACK" => "Backspace",
        "BACKSLASH" => "Backslash",
        "CAPITAL" => "CapsLock",
        "COMMA" => "Comma",
        "DECIMAL" => "NumpadDecimal",
        "DELETE" => "Delete",
        "DIVIDE" => "NumpadDivide",
        "DOWN" => "ArrowDown",
        "END" => "End",
        "EQUALS" => "Equal",
        "ESCAPE" => "Escape",
        "GRAVE" => "Backquote",
        "HOME" => "Home",
        "INSERT" => "Insert",
        "LBRACKET" => "BracketLeft",
        "LCONTROL" => "ControlLeft",
        "LEFT" => "ArrowLeft",
        "LMENU" => "AltLeft",
        "LSHIFT" => "ShiftLeft",
        "MINUS" => "Minus",
        "MULTIPLY" => "NumpadMultiply",
        "NEXT" => "PageDown",
        "NUMLOCK" => "NumLock",
        "NUMPADCOMMA" => "NumpadComma",
        "NUMPADENTER" => "NumpadEnter",
        "NUMPADEQUALS" => "NumpadEqual",
        "OEM_102" => "IntlBackslash",
        "PAUSE" => "Pause",
        "PERIOD" => "Period",
        "PRIOR" => "PageUp",
        "RBRACKET" => "BracketRight",
        "RCONTROL" => "ControlRight",
        "RETURN" => "Enter",
        "RIGHT" => "ArrowRight",
        "RMENU" => "AltRight",
        "RSHIFT" => "ShiftRight",
        "SCROLL" => "ScrollLock",
        "SEMICOLON" => "Semicolon",
        "SLASH" => "Slash",
        "SPACE" => "Space",
        "SUBTRACT" => "NumpadSubtract",
        "SYSRQ" => "PrintScreen",
        "TAB" => "Tab",
        "UP" => "ArrowUp",
        d => {
            if let Some(n) = d.strip_prefix("NUMPAD").filter(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit()) {
                return Some(format!("Numpad{n}"));
            }
            if d.len() == 1 {
                let c = d.as_bytes()[0];
                if c.is_ascii_digit() {
                    return Some(format!("Digit{d}"));
                }
                if c.is_ascii_uppercase() {
                    return Some(format!("Key{d}"));
                }
            }
            if let Some(n) = d.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=12).contains(n)) {
                return Some(format!("F{n}"));
            }
            return None;
        }
    };
    Some(s.to_string())
}

/// A DirectInput key name as the original's inputs page shows it (reference: ESC, BACKSPACE, "Right Ctrl", ENTER,
/// "RIGHT SHIFT", "SHIFT", "NUM 0"; the others keep the table name, unverified).
pub fn dik_label(dik: &str) -> String {
    match dik {
        "ESCAPE" => "ESC".into(),
        "BACK" => "BACKSPACE".into(),
        "RCONTROL" => "Right Ctrl".into(),
        "LCONTROL" => "Left Ctrl".into(),
        "RETURN" => "ENTER".into(),
        "RSHIFT" => "RIGHT SHIFT".into(),
        "LSHIFT" => "SHIFT".into(),
        d => match d.strip_prefix("NUMPAD").filter(|n| n.len() == 1) {
            Some(n) => format!("NUM {n}"),
            None => d.to_string(),
        },
    }
}

/// A winit key name as the original's inputs page shows it ([`dik_label`]); keys outside the original's table keep their
/// winit name.
pub fn original_key_label(winit: &str) -> String {
    KEY_TABLE
        .iter()
        .find(|d| dik_to_winit(d).as_deref() == Some(winit))
        .map_or_else(|| winit.to_string(), |d| dik_label(d))
}

/// The buttons of an XInput pad in the order of DirectInput: button `n` of the original.
pub const PAD_BUTTONS: [&str; 10] =
    ["South", "East", "West", "North", "LeftTrigger", "RightTrigger", "Select", "Start", "LeftThumb", "RightThumb"];

/// A pad input as DirectInput names the objects of an XInput pad on a Windows with German UI language (as the reference shows
/// `Taste 9 (Pad 1)`, `X-Achse (Pad 1)`): buttons A, B, X, Y, LB, RB, Back, Start, L3, R3 are 0..9, both triggers
/// share the Z axis. Client mapping, not from the original.
pub fn original_pad_label(input: &str) -> String {
    let name = match input {
        "LeftStickX" => "X-Achse".to_string(),
        "LeftStickY" => "Y-Achse".to_string(),
        "LeftTrigger2" | "RightTrigger2" | "LeftZ" | "RightZ" => "Z-Achse".to_string(),
        "RightStickX" => "X-Rotation".to_string(),
        "RightStickY" => "Y-Rotation".to_string(),
        "DPadUp" | "DPadDown" | "DPadLeft" | "DPadRight" => "POV 1".to_string(),
        b => match PAD_BUTTONS.iter().position(|n| *n == b) {
            Some(i) => format!("Taste {i}"),
            None => b.to_string(),
        },
    };
    format!("{name} (Pad 1)")
}

/// Opponents in the race (`TmOpponents`, `TmMaxOpponents` of the original's system configuration).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Game {
    /// Draw opponent ghosts (key O toggles); the own ghost hangs on `Profile::show_ghosts`.
    pub opponents: bool,
    /// Maximum number of opponents drawn besides the first ghost (0..=`MAX_OPPONENTS`).
    pub max_opponents: u8,
    /// "Hide Too Close" of the original, there and here on at first: cars that stand in the own one are not drawn.
    pub hide_close: bool,
    /// Show what a server puts at the edge of the screen (key P toggles).
    pub server_panels: bool,
    /// Splits compare with the own best run although opponents run along (own option; the original has the first
    /// ghost).
    pub own_splits: bool,
    /// Attempts on the track in the race display (own option).
    pub count_tries: bool,
    /// Every attempt becomes a replay, unfinished ones too (own option).
    pub save_tries: bool,
    /// So many of a track at most, then the oldest go.
    pub keep_tries: u32,
    /// Autosaves have a folder for each track; else all lie side by side, as in the original.
    pub sort_autosaves: bool,
}

/// As many ghosts as can be chosen (`MAX_GHOSTS` in tmf-client).
pub const MAX_OPPONENTS: u8 = 8;
/// The limit, and with it the default, up to 0.4.
const OLD_MAX_OPPONENTS: u8 = 3;

impl Default for Game {
    fn default() -> Self {
        Game { opponents: true, max_opponents: MAX_OPPONENTS, hide_close: true, server_panels: true, own_splits: false, count_tries: false, save_tries: false, keep_tries: 1000, sort_autosaves: true }
    }
}

/// Options of the original page "Advanced" in the profile (`FrameProfileAdvanced`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// Colour of the trail as a hue (0..1), like the original's colour picker.
    pub trail_hue: f32,
    /// "Ask for opponents" (`AskOpponents`): show the ghost quick-select after loading a track. Default on:
    /// the original sets this profile field to 1.
    pub solo_opponents: bool,
    /// Version of the profile data; older files reset the opponent question once to the original default (on).
    #[serde(default = "profile_version_zero")]
    pub version: u8,
    /// Online options (stored, only effective with a multiplayer mode).
    pub show_avatars: bool,
    pub chat: bool,
    pub custom_car_models: bool,
    pub unlimited_horns: bool,
    /// Chosen skin per car folder (`StadiumCar` -> `GER.zip`), from `Skins\Vehicles`.
    pub skins: std::collections::BTreeMap<String, String>,
    /// Display name in the profile (local, no account).
    pub nickname: String,
    /// Avatar as a game path (`Skins\Avatars\Flags\GER.dds`), empty = none.
    pub avatar: String,
    /// Horn as a game path (`Skins\Horns\hornA1.wav`), empty = default.
    pub horn: String,
    /// Coppers from campaign medals (local per profile; the amounts are our own rule).
    pub coppers: u32,
    /// Rewards already paid out (`file:medal`) and tracks reported as unlocked.
    pub copper_claims: Vec<String>,
    pub unlock_seen: Vec<String>,
    /// Race helps (`FrameDialogRaceHelp`) the player has switched off (mode frame as `FrameLaps`).
    pub help_off: Vec<String>,
    /// Show race helps at all (`IsDisplayRaceHelp`).
    pub display_race_help: bool,
    /// Own ghost and opponent ghosts visible (`IsShowPlayerGhost`); the keys G and O toggle.
    pub show_ghosts: bool,
    /// Name tags over opponent ghosts (`ForceDisplayNames`, per race kind in the original's profile; the solo
    /// slot starts off in `CTrackManiaPlayerProfile`'s analysis of the original executable).
    pub show_opponent_names: bool,
    /// Chosen own opponent ghosts per track (lower-case track path -> replay paths), like
    /// `SChallengeOpponents` in the original's profile. With an entry the game does not ask after loading
    /// any more (the original then holds back the quick-select).
    pub chosen_opponents: std::collections::BTreeMap<String, Vec<String>>,
}

/// Version written by this build; see [`Profile::migrate`].
pub const PROFILE_VERSION: u8 = 2;

fn profile_version_zero() -> u8 {
    0
}

impl Default for Profile {
    fn default() -> Self {
        Profile {
            trail_hue: 0.55,
            solo_opponents: true,
            version: PROFILE_VERSION,
            show_avatars: true,
            chat: true,
            custom_car_models: true,
            unlimited_horns: false,
            skins: Default::default(),
            nickname: "Player".into(),
            avatar: String::new(),
            horn: String::new(),
            coppers: 0,
            copper_claims: Vec::new(),
            unlock_seen: Vec::new(),
            help_off: Vec::new(),
            display_race_help: true,
            show_ghosts: true,
            show_opponent_names: false,
            chosen_opponents: Default::default(),
        }
    }
}

impl Profile {
    /// Profiles below version 2 carry "Ask for opponents" as our former default (off, never a proven original value):
    /// it goes to the original default (on) once.
    pub fn migrate(&mut self) {
        if self.version < 2 {
            self.solo_opponents = true;
        }
        self.version = PROFILE_VERSION;
    }

    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string(self).map_err(|e| format!("profile cannot be serialized: {e}"))
    }

    pub fn from_toml(text: &str) -> Result<Profile, String> {
        let mut p: Profile = toml::from_str(text).map_err(|e| format!("profile.toml invalid: {e}"))?;
        p.migrate();
        Ok(p)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub graphics: Graphics,
    pub controls: Controls,
    pub camera: Camera,
    pub audio: Audio,
    pub interface: Interface,
    pub game: Game,
    pub profile: Profile,
    pub updates: Updates,
    pub network: Network,
    pub addons: crate::addons::Addons,
    pub race_modes: crate::addons::RaceChoice,
}

/// Network play between OpenTMF clients (own feature).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    /// Addresses joined last, newest first; the menu can clear them.
    pub last_addresses: Vec<String>,
    /// The public list of servers, "name#key"; empty = ask none, missing = the usual one.
    pub server_list: Option<String>,
}

impl Network {
    pub const KEPT: usize = 8;

    pub fn joined(&mut self, address: &str) {
        self.last_addresses.retain(|a| !a.eq_ignore_ascii_case(address));
        self.last_addresses.insert(0, address.to_string());
        self.last_addresses.truncate(Self::KEPT);
    }
}

/// Update notice of the Android app (own feature, not in the original; the PC launcher keeps its own
/// `launcher.toml`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// Ask GitHub for the latest release when the app starts.
    pub check_on_start: bool,
    /// Release the player answered "Later" for; only a newer one is offered again.
    pub skipped_version: Option<String>,
}

impl Default for Updates {
    fn default() -> Self {
        Updates { check_on_start: true, skipped_version: None }
    }
}

impl Settings {
    /// Fill missing bindings with defaults, clamp values to sensible ranges.
    pub fn normalize(&mut self) {
        let def = Controls::default();
        let legacy = Controls::legacy_gamepad();
        if self.controls.gamepad.iter().filter(|(a, _)| **a != GameAction::Horn).eq(legacy.iter()) {
            self.controls.gamepad = def.gamepad.clone();
        }
        // C was the client's camera key before it went back to the original's "Open/close chat".
        if self.controls.keys(GameAction::CameraNext) == ["KeyC"] {
            self.controls.keyboard.insert(GameAction::CameraNext, Vec::new());
            if !self.controls.bindings.iter().any(|b| b.device == BindDevice::Keyboard && b.input == "KeyC") {
                self.controls.bindings.push(Binding { action: "Open/close chat".into(), device: BindDevice::Keyboard, input: "KeyC".into() });
            }
        }
        for a in GameAction::ALL {
            // Keys nobody knows here, of another version or a typing mistake.
            if let Some(v) = self.controls.keyboard.get(&a)
                && !v.is_empty()
                && v.iter().all(|k| crate::player_keys::parse_key(k).is_none())
            {
                self.controls.keyboard.remove(&a);
            }
            self.controls.keyboard.entry(a).or_insert_with(|| def.keys(a).to_vec());
            self.controls.gamepad.entry(a).or_insert_with(|| def.buttons(a).to_vec());
            if let Some(v) = self.controls.keyboard.get_mut(&a) {
                v.truncate(2);
            }
        }
        self.controls.sync_list();
        let g = &mut self.graphics;
        g.resolution = [g.resolution[0].clamp(320, 16384), g.resolution[1].clamp(240, 16384)];
        if !matches!(g.msaa, 1 | 2 | 4 | 8) {
            g.msaa = 4;
        }
        if !matches!(g.anisotropy, 1 | 2 | 4 | 8 | 16) {
            g.anisotropy = 16;
        }
        g.fps_limit = if g.fps_limit == 0 { 0 } else { g.fps_limit.clamp(20, 1000) };
        let c = &mut self.camera;
        if (c.fov_deg, c.distance, c.height) == (90.0, 8.0, 2.5) {
            (c.fov_deg, c.distance, c.height) = (DEFAULT_FOV_DEG, DEFAULT_CHASE_DISTANCE, DEFAULT_CHASE_HEIGHT);
        }
        c.fov_deg = c.fov_deg.clamp(40.0, 140.0);
        c.distance = c.distance.clamp(2.0, 30.0);
        c.height = c.height.clamp(0.0, 10.0);
        c.smoothing = c.smoothing.clamp(0.0, 1.0);
        let a = &mut self.audio;
        for v in [&mut a.master, &mut a.effects, &mut a.music, &mut a.engine] {
            *v = v.clamp(0.0, 1.0);
        }
        self.profile.migrate();
        self.interface.ui_scale = self.interface.ui_scale.clamp(0.5, 2.5);
        self.game.max_opponents = self.game.max_opponents.min(MAX_OPPONENTS);
        let c = &mut self.controls;
        c.dead_zone = if c.dead_zone.is_finite() { c.dead_zone.clamp(DEAD_ZONE_RANGE.0, DEAD_ZONE_RANGE.1) } else { DEFAULT_DEAD_ZONE };
        c.sensitivity =
            if c.sensitivity.is_finite() { c.sensitivity.clamp(SENSITIVITY_RANGE.0, SENSITIVITY_RANGE.1) } else { DEFAULT_SENSITIVITY };
        let h = self.profile.trail_hue;
        self.profile.trail_hue = if h.is_finite() { h.clamp(0.0, 1.0) } else { Profile::default().trail_hue };
        // Catch NaN from hand-written files.
        if !self.camera.fov_deg.is_finite() {
            self.camera = Camera::default();
        }
    }

    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string(self).map_err(|e| format!("settings cannot be serialized: {e}"))
    }

    pub fn from_toml(text: &str) -> Result<Settings, String> {
        let mut s: Settings = toml::from_str(text).map_err(|e| format!("settings.toml invalid: {e}"))?;
        // Files without the newer keys mean "all" by the old limit.
        if s.game.max_opponents == OLD_MAX_OPPONENTS && by_0_4(text) {
            s.game.max_opponents = MAX_OPPONENTS;
        }
        s.race_modes.forget_what_was_off(&mut s.addons);
        s.normalize();
        Ok(s)
    }

    /// `%LOCALAPPDATA%\tmnf-rust\settings.toml` (Linux `$XDG_DATA_HOME/tmnf-rust`, macOS
    /// `~/Library/Application Support/tmnf-rust`), siehe `tmf_paths::settings_file`.
    pub fn default_path() -> PathBuf {
        tmf_paths::settings_file().unwrap_or_else(|| Path::new(tmf_paths::APP_DIR).join("settings.toml"))
    }

    /// Loads the file; if it is missing the defaults apply (not an error). A broken file gives `Err`,
    /// the caller then takes `Settings::default()`; the next save puts the file aside.
    pub fn load(path: &Path) -> Result<Settings, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => {
                let mut s = Settings::from_toml(&t)?;
                if by_0_4(&t)
                    && let Some(known) = std::fs::read_to_string(beside(path)).ok().and_then(|t| Settings::from_toml(&t).ok())
                {
                    s.take_newer(known);
                }
                Ok(s)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn load_or_default() -> Settings {
        Settings::load(&Settings::default_path()).unwrap_or_else(|e| {
            eprintln!("tmf-ui: {e}; using defaults");
            Settings::default()
        })
    }

    /// Writes atomically (`.tmp` first, then rename), creates the folder. A file nobody could read stays beside it as `.old`;
    /// what another version put into it stays in it.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut text = self.to_toml()?;
        if let Some(more) = std::fs::read_to_string(path).ok().and_then(|old| self.with_unknown_of(&old)) {
            text = more;
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        if Settings::load(path).is_err() {
            let _ = std::fs::copy(path, path.with_extension("toml.old"));
        }
        let write = |to: &Path| {
            let tmp = to.with_extension("toml.tmp");
            std::fs::write(&tmp, &text).map_err(|e| format!("{}: {e}", tmp.display()))?;
            std::fs::rename(&tmp, to).map_err(|e| format!("{}: {e}", to.display()))
        };
        write(path)?;
        // Only of use after a visit to 0.4: no reason to call the settings unsaved.
        let _ = write(&beside(path));
        Ok(())
    }

    /// The file for `self` with the entries of `old` that no setting of this version reads; `None` without any.
    fn with_unknown_of(&self, old: &str) -> Option<String> {
        let known = toml::Table::try_from(Settings::from_toml(old).ok()?).ok()?;
        let mut out = toml::Table::try_from(self).ok()?;
        add_unknown(&mut out, &old.parse().ok()?, &known).then(|| toml::to_string(&out).ok()).flatten()
    }

    /// What 0.4 does not know and leaves out when it saves.
    fn take_newer(&mut self, known: Settings) {
        self.interface.mod_menu = known.interface.mod_menu;
        self.controls.players = known.controls.players;
        self.network.server_list = known.network.server_list;
        self.addons.used = known.addons.used;
        let (g, k) = (&mut self.game, known.game);
        (g.hide_close, g.server_panels, g.own_splits) = (k.hide_close, k.server_panels, k.own_splits);
        (g.count_tries, g.save_tries, g.keep_tries, g.sort_autosaves) = (k.count_tries, k.save_tries, k.keep_tries, k.sort_autosaves);
    }

    /// Saves what differs from `base`, the state this program last read or wrote; everything else stays as the file has it
    /// by now (the launcher beside the running game).
    pub fn save_changes(&self, base: &Settings, path: &Path) -> Result<(), String> {
        let theirs = Settings::load(path).ok().filter(|t| t != base && path.is_file());
        theirs.and_then(|t| self.merged(base, &t)).as_ref().unwrap_or(self).save(path)
    }

    fn merged(&self, base: &Settings, theirs: &Settings) -> Option<Settings> {
        let table = |s: &Settings| toml::Table::try_from(s).ok();
        let mut out = table(self)?;
        take_theirs(&mut out, &table(base)?, &table(theirs)?);
        let mut s: Settings = out.try_into().ok()?;
        s.normalize();
        Some(s)
    }

    /// When the file last changed. The launcher and the game both keep the settings in memory: whoever sees another time than
    /// that of their own last look reads the file again before writing it.
    pub fn stamp(path: &Path) -> Option<std::time::SystemTime> {
        std::fs::metadata(path).ok()?.modified().ok()
    }

    pub fn save_default(&self) -> Result<(), String> {
        self.save(&Settings::default_path())
    }
}

/// The settings as this version last saved them.
fn beside(path: &Path) -> PathBuf {
    path.with_extension("0.5.toml")
}

fn by_0_4(text: &str) -> bool {
    !text.contains("count_tries")
}

/// Puts what is in `file` but not in `known` into `mine`; `true`: there was something.
fn add_unknown(mine: &mut toml::Table, file: &toml::Table, known: &toml::Table) -> bool {
    let mut any = false;
    for (k, v) in file {
        match (known.get(k), v, mine.get_mut(k)) {
            (None, _, None) => {
                mine.insert(k.clone(), v.clone());
                any = true;
            }
            (Some(toml::Value::Table(known)), toml::Value::Table(v), Some(toml::Value::Table(m))) => any |= add_unknown(m, v, known),
            _ => {}
        }
    }
    any
}

/// Every value of `mine` that is still that of `base` becomes the one of `theirs`.
fn take_theirs(mine: &mut toml::Table, base: &toml::Table, theirs: &toml::Table) {
    // `None` is a missing key.
    let keys: std::collections::BTreeSet<String> = mine.keys().chain(theirs.keys()).cloned().collect();
    for k in keys {
        let (b, t) = (base.get(&k), theirs.get(&k));
        if mine.get(&k) == b {
            match t {
                Some(t) => _ = mine.insert(k, t.clone()),
                None => _ = mine.remove(&k),
            }
        // Its parts repeat each other (`Controls::sync_list`), so they stay together.
        } else if k != "controls"
            && let (Some(toml::Value::Table(m)), Some(toml::Value::Table(b)), Some(toml::Value::Table(t))) = (mine.get_mut(&k), b, t)
        {
            take_theirs(m, b, t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_nobody_here_knows_stay_in_the_file() {
        let dir = std::env::temp_dir().join(format!("tmf-ui-unknown-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        let text = "later = 3\n[graphics]\nmsaa = 8\nrays = true\n[profile.skins]\nStadiumCar = \"a.zip\"\n[hovercraft]\nlift = 0.5\n[addons]\nadded = [\"kart\", \"later\"]\n[race_modes.solo]\nmodes = [\"items\"]\n";
        std::fs::write(&path, text).unwrap();
        let base = Settings::load(&path).unwrap();
        let mut s = base.clone();
        s.graphics.msaa = 2;
        s.profile.skins.clear();
        s.save_changes(&base, &path).unwrap();
        s.save(&path).unwrap();
        let t: toml::Table = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!((t["later"].as_integer(), t["graphics"]["rays"].as_bool(), t["hovercraft"]["lift"].as_float()), (Some(3), Some(true), Some(0.5)));
        let again = Settings::load(&path).unwrap();
        assert_eq!(again.graphics.msaa, 2);
        assert!(again.profile.skins.is_empty(), "what was taken out stays out");
        assert_eq!(again.addons.added, ["kart", "later"]);
        assert!(again.race_modes.solo.has("items"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_another_program_changed_meanwhile_stays() {
        let dir = std::env::temp_dir().join(format!("tmf-ui-both-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.toml");
        let mut base = Settings::default();
        base.audio.device = Some("Speakers".into());
        let mut game = base.clone();
        game.audio.music = 0.25;
        game.save_changes(&base, &path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), game, "no file yet: everything");
        let base = game.clone();

        let mut launcher = Settings::load(&path).unwrap();
        (launcher.graphics.msaa, launcher.audio.effects, launcher.audio.device) = (2, 0.5, None);
        launcher.controls.dead_zone = 0.3;
        launcher.save(&path).unwrap();
        game.audio.music = 0.75;
        game.graphics.vsync ^= true;
        game.save_changes(&base, &path).unwrap();
        let mut both = launcher.clone();
        (both.audio.music, both.graphics.vsync) = (0.75, game.graphics.vsync);
        assert_eq!(Settings::load(&path).unwrap(), both);

        // The next save of the game knows no more of it than before.
        let base = game.clone();
        game.audio.music = 0.5;
        both.audio.music = 0.5;
        game.save_changes(&base, &path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), both);
        // Changed in both: the one saving last.
        game.graphics.msaa = 1;
        game.save_changes(&base, &path).unwrap();
        assert_eq!(Settings::load(&path).unwrap().graphics.msaa, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_visit_to_0_4_costs_no_setting() {
        let dir = std::env::temp_dir().join(format!("tmf-ui-visit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.toml");
        let mut s = Settings::default();
        s.interface.mod_menu ^= true;
        let g = &mut s.game;
        (g.hide_close, g.server_panels, g.own_splits, g.count_tries, g.save_tries, g.sort_autosaves) =
            (!g.hide_close, !g.server_panels, !g.own_splits, !g.count_tries, !g.save_tries, !g.sort_autosaves);
        g.keep_tries = 77;
        s.network.server_list = Some("list.example:23600".into());
        s.addons.set("machines", true);
        s.controls.set_player_inputs(&crate::player_keys::Seat::Keyboard, crate::player_keys::PlayerAction::Jump, vec!["KeyB".into()]);
        s.save(&path).unwrap();

        // 0.4 saves only what it knows, here with another volume.
        let mut old = toml::Table::try_from(&s).unwrap();
        let of = |t: &mut toml::Table, name: &str, keys: &[&str]| {
            let Some(toml::Value::Table(t)) = t.get_mut(name) else { panic!("{name}") };
            keys.iter().for_each(|k| assert!(t.remove(*k).is_some(), "{k}"));
        };
        of(&mut old, "network", &["server_list"]);
        of(&mut old, "addons", &["used"]);
        of(&mut old, "interface", &["mod_menu"]);
        of(&mut old, "controls", &["players"]);
        of(&mut old, "game", &["hide_close", "server_panels", "own_splits", "count_tries", "save_tries", "keep_tries", "sort_autosaves"]);
        let Some(toml::Value::Table(audio)) = old.get_mut("audio") else { panic!() };
        audio.insert("music".into(), 0.25.into());
        std::fs::write(&path, old.to_string()).unwrap();
        s.audio.music = 0.25;
        assert_eq!(Settings::load(&path).unwrap(), s);

        // Nothing is brought back that this version took away itself.
        s.network.server_list = None;
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrip_default() {
        let s = Settings::default();
        let t = s.to_toml().unwrap();
        let back = Settings::from_toml(&t).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_kept_beside_the_new_one() {
        let dir = std::env::temp_dir().join(format!("tmf-ui-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, old) = (dir.join("settings.toml"), dir.join("settings.toml.old"));
        std::fs::write(&path, "[graphics]\nquality = \"of a later version\"\nbroken").unwrap();
        assert!(Settings::load(&path).is_err());
        Settings::default().save(&path).unwrap();
        assert!(std::fs::read_to_string(&old).unwrap().ends_with("broken"));
        assert_eq!(Settings::load(&path).unwrap(), Settings::default());
        std::fs::remove_file(&old).unwrap();
        Settings::default().save(&path).unwrap();
        assert!(!old.exists(), "a good one is not kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn audio_device_is_optional_and_roundtrips() {
        let old = Settings::from_toml("[audio]
master = 0.5
").unwrap();
        assert_eq!(old.audio.device, None);
        let mut s = Settings::default();
        s.audio.device = Some("Headphones".into());
        assert_eq!(Settings::from_toml(&s.to_toml().unwrap()).unwrap().audio.device.as_deref(), Some("Headphones"));
    }

    #[test]
    fn files_without_profile_get_its_defaults() {
        let s = Settings::from_toml("[interface]\nshow_fps = true\n").unwrap();
        assert!(s.interface.show_fps);
        assert_eq!(s.profile, Profile::default());
    }

    #[test]
    fn old_graphics_without_launcher_fields_get_defaults() {
        let s = Settings::from_toml("[graphics]\nmsaa = 8\ndetail = \"low\"\n").unwrap();
        let g = &s.graphics;
        assert_eq!((g.msaa, g.detail), (8, Quality::Low));
        assert_eq!(g.shader_quality, Quality::High);
        assert!(g.dynamic_colors && !g.motion_blur && g.water_geometry && g.high_quality_trees);
        assert_eq!((g.shadows, g.lightmap_quality), (Quality::High, LightmapQuality::K2));
    }

    #[test]
    fn asking_for_opponents_is_on_by_default_and_reset_once_for_old_profiles() {
        assert!(Profile::default().solo_opponents);
        let old = Profile::from_toml("version = 1
solo_opponents = false
nickname = \"A\"
").unwrap();
        assert!(old.solo_opponents && old.version == PROFILE_VERSION);
        let chosen = Profile::from_toml(&format!("version = {PROFILE_VERSION}
solo_opponents = false
")).unwrap();
        assert!(!chosen.solo_opponents, "a choice made with this version stays");
        let s = Settings::from_toml("[profile]
solo_opponents = false
").unwrap();
        assert!(s.profile.solo_opponents);
    }

    #[test]
    fn the_old_limit_of_opponents_means_all_once() {
        let max = |t: &str| Settings::from_toml(t).unwrap().game.max_opponents;
        assert_eq!([max(""), max("[game]\nmax_opponents = 3\n"), max("[game]\nmax_opponents = 2\n")], [8, 8, 2]);
        let mut s = Settings::default();
        assert!(!s.game.own_splits && !s.game.count_tries && !s.game.save_tries, "the original's look");
        s.game.max_opponents = 3;
        assert_eq!(max(&s.to_toml().unwrap()), 3, "a choice made with this version stays");
    }

    #[test]
    fn roundtrip_modified() {
        let mut s = Settings::default();
        s.graphics.resolution = [2560, 1440];
        s.graphics.fullscreen = true;
        s.graphics.msaa = 8;
        s.graphics.shadows = Quality::Off;
        s.camera.default_view = CameraView::Cockpit;
        s.audio.music = 0.0;
        s.interface.show_fps = true;
        s.profile.trail_hue = 0.25;
        s.profile.solo_opponents = true;
        s.controls.bind_key(GameAction::Respawn, 0, "Space");
        s.controls.bind_button(GameAction::Respawn, GpButton::LeftThumb);
        s.normalize();
        let back = Settings::from_toml(&s.to_toml().unwrap()).unwrap();
        assert_eq!(s, back);
        assert_eq!(back.controls.keys(GameAction::Respawn), ["Space".to_string(), "ControlRight".to_string()]);
    }

    #[test]
    fn toml_shape_is_readable() {
        let t = Settings::default().to_toml().unwrap();
        assert!(t.contains("[graphics]"));
        assert!(t.contains("[controls.keyboard]"));
        assert!(t.contains("accelerate = [\"ArrowUp\", \"ShiftRight\"]"), "{t}");
        assert!(t.contains("shadows = \"high\""), "{t}");
        assert!(t.contains("lightmap_quality = \"k2\""), "{t}");
    }

    #[test]
    fn missing_fields_and_actions_get_defaults() {
        let s = Settings::from_toml("[graphics]\nvsync = true\n\n[controls.keyboard]\nbrake = [\"KeyX\"]\n").unwrap();
        assert!(s.graphics.vsync);
        assert_eq!(s.graphics.msaa, 8);
        assert_eq!(s.controls.keys(GameAction::Brake), ["KeyX".to_string()]);
        assert_eq!(s.controls.keys(GameAction::Accelerate), ["ArrowUp".to_string(), "ShiftRight".to_string()]);
        assert_eq!(s.controls.buttons(GameAction::Accelerate), [GpButton::RightTrigger2, GpButton::South]);
        assert_eq!(s.controls.keys(GameAction::Horn), ["Numpad0".to_string()]);
        assert_eq!(s.controls.buttons(GameAction::Horn), [GpButton::Start]);
    }

    #[test]
    fn old_pad_table_and_camera_defaults_migrate() {
        let old = "[controls.gamepad]
accelerate = [\"RightTrigger2\"]
brake = [\"LeftTrigger2\"]
steer_left = [\"DPadLeft\"]
steer_right = [\"DPadRight\"]
respawn = [\"North\"]
restart = [\"Select\"]
camera_next = [\"West\"]
[camera]
fov_deg = 90.0
distance = 8.0
height = 2.5
";
        let s = Settings::from_toml(old).unwrap();
        assert_eq!(s.controls.gamepad, Controls::default().gamepad);
        assert_eq!((s.camera.fov_deg, s.camera.distance, s.camera.height), (DEFAULT_FOV_DEG, DEFAULT_CHASE_DISTANCE, DEFAULT_CHASE_HEIGHT));
        let changed = Settings::from_toml("[controls.gamepad]
accelerate = [\"South\"]
[camera]
fov_deg = 100.0
").unwrap();
        assert_eq!(changed.controls.buttons(GameAction::Accelerate), [GpButton::South]);
        assert_eq!(changed.camera.fov_deg, 100.0);
    }

    #[test]
    fn new_graphics_and_profile_fields_default_for_old_files() {
        let s = Settings::from_toml("[graphics]
msaa = 2
[profile]
nickname = \"X\"
").unwrap();
        assert_eq!((s.graphics.texture_detail, s.graphics.post_fx, s.graphics.car_particles), (TextureDetail::Full, true, Quality::High));
        assert!(s.profile.display_race_help && s.profile.show_ghosts);
    }

    #[test]
    fn unknown_fields_are_ignored_and_values_clamped() {
        let s = Settings::from_toml("zukunft = 1\n[camera]\nfov_deg = 500.0\nneu = true\n[audio]\nmaster = -3.0\n[graphics]\nmsaa = 3\n").unwrap();
        assert_eq!(s.camera.fov_deg, 140.0);
        assert_eq!(s.audio.master, 0.0);
        assert_eq!(s.graphics.msaa, 4);
    }

    #[test]
    fn broken_file_is_an_error_not_a_panic() {
        assert!(Settings::from_toml("graphics = [[[").is_err());
        assert!(Settings::from_toml("[graphics]\nvsync = \"vielleicht\"\n").is_err());
    }

    #[test]
    fn binding_a_taken_key_steals_it() {
        let mut c = Controls::default();
        c.bind_key(GameAction::Respawn, 0, "ShiftRight");
        assert_eq!(c.keys(GameAction::Respawn), ["ShiftRight".to_string(), "ControlRight".to_string()]);
        assert_eq!(c.keys(GameAction::Accelerate), ["ArrowUp".to_string()]);
        c.bind_key(GameAction::Brake, 1, "KeyM");
        assert_eq!(c.keys(GameAction::Brake), ["ArrowDown".to_string(), "KeyM".to_string()]);
        c.bind_button(GameAction::Brake, GpButton::RightTrigger2);
        assert_eq!(c.buttons(GameAction::Accelerate), [GpButton::South]);
    }

    #[test]
    fn pad_settings_are_clamped_to_the_original_ranges() {
        let s = Settings::from_toml("[controls]
dead_zone = 5.0
sensitivity = 0.2
").unwrap();
        assert_eq!((s.controls.dead_zone, s.controls.sensitivity), (0.9, 1.0));
        let s = Settings::from_toml("[controls]
dead_zone = 0.0
sensitivity = 99.0
").unwrap();
        assert_eq!((s.controls.dead_zone, s.controls.sensitivity), (0.01, 10.0));
        let d = Settings::default().controls;
        assert_eq!((d.dead_zone, d.sensitivity), (0.1, 1.0));
    }

    #[test]
    fn joined_addresses_are_kept_once_newest_first() {
        let mut n = Network::default();
        for i in 0..20 {
            n.joined(&format!("192.168.0.{i}"));
        }
        n.joined("192.168.0.15");
        assert_eq!(n.last_addresses.len(), Network::KEPT);
        assert_eq!(n.last_addresses[..3], ["192.168.0.15", "192.168.0.19", "192.168.0.18"]);
    }

    #[test]
    fn save_and_load_via_file() {
        let dir = std::env::temp_dir().join(format!("tmf-ui-test-{}", std::process::id()));
        let path = dir.join("sub").join("settings.toml");
        let mut s = Settings::default();
        s.graphics.fps_limit = 144;
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), s);
        assert_eq!(Settings::load(&dir.join("fehlt.toml")).unwrap(), Settings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn key_labels() {
        assert_eq!(key_label("KeyW"), "W");
        assert_eq!(key_label("Digit3"), "3");
        assert_eq!(key_label("ArrowUp"), "Arrow up");
        assert_eq!(key_label("F5"), "F5");
    }

    #[test]
    fn launcher_additive_fields_default_and_roundtrip() {
        let old = Settings::from_toml("[graphics]\nmsaa = 2\n[controls]\ndead_zone = 0.2\n").unwrap();
        assert_eq!(old.graphics.monitor, None);
        assert!(!old.graphics.force_bloom);
        assert!(old.graphics.stadium_water_geometry);
        assert!(!old.graphics.improved_look);
        assert_eq!(old.controls.preferred_gamepad, None);
        assert!(old.controls.rumble);
        assert!(old.controls.freeze_unused_axes);

        let mut s = Settings::default();
        s.graphics.monitor = Some("Display 2".into());
        s.graphics.force_bloom = true;
        s.graphics.stadium_water_geometry = false;
        s.graphics.improved_look = !s.graphics.improved_look;
        s.controls.preferred_gamepad = Some("Xbox Controller".into());
        s.controls.rumble = false;
        s.controls.freeze_unused_axes = false;
        let back = Settings::from_toml(&s.to_toml().unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn graphics_maximum_enables_full_optics_and_roundtrips() {
        let mut s = Settings::default();
        s.graphics = Graphics::maximum();
        assert_eq!(s.graphics.msaa, 8);
        assert_eq!(s.graphics.lightmap_quality, LightmapQuality::K4);
        assert!(s.graphics.post_fx && s.graphics.force_bloom && s.graphics.motion_blur);
        let back = Settings::from_toml(&s.to_toml().unwrap()).unwrap();
        assert_eq!(back.graphics, s.graphics);
    }

    fn shown(c: &Controls, action: &str, pad: bool) -> Vec<String> {
        c.shown_bindings(action, pad).iter().map(|b| b.input.clone()).collect()
    }

    #[test]
    fn free_camera_actions_are_bindable_and_clearable() {
        let mut c = Controls::default();
        for a in FREE_CAMERA_ACTIONS {
            assert!(page_actions().any(|(n, _)| n == a), "{a}");
        }
        assert_eq!(c.inputs("Camera Key 8", BindDevice::Keyboard), ["Digit8", "Numpad8"]);
        c.clear("Camera Key 8", BindDevice::Keyboard);
        assert!(c.inputs("Camera Key 8", BindDevice::Keyboard).is_empty());
        c.clear("Accelerate", BindDevice::Keyboard);
        assert!(c.keys(GameAction::Accelerate).is_empty(), "the maps follow");
    }

    #[test]
    fn default_list_is_the_exe_table_and_the_maps() {
        let c = Controls::default();
        assert_eq!(c.inputs("Give up", BindDevice::Keyboard), ["Delete", "Backspace"]);
        assert_eq!(c.inputs("Brake", BindDevice::Keyboard), ["ArrowDown"]);
        assert_eq!(c.inputs("Save replay", BindDevice::Keyboard), ["KeyS"]);
        assert_eq!(c.inputs("Camera Key 0", BindDevice::Keyboard), ["Digit0"]);
        assert_eq!(c.inputs("_Vote Yes", BindDevice::Keyboard), ["F1"]);
        assert!(c.bindings.iter().all(|b| !b.input.is_empty()));
        let mut synced = c.clone();
        synced.sync_maps();
        assert_eq!(synced, c, "the default maps are the default list");
        assert_eq!(page_actions().count(), 43);
    }

    #[test]
    fn page_order_swaps_two_keys_and_puts_the_pad_last() {
        let c = Controls::default();
        // List DELETE, BACK -> the original shows "BACKSPACE , DELETE" (reference shot).
        assert_eq!(shown(&c, "Give up", false), ["Backspace", "Delete"]);
        assert_eq!(shown(&c, "Respawn", true), ["ControlRight", "Enter", "North"]);
        assert_eq!(shown(&c, "Accelerate", true), ["ShiftRight", "ArrowUp", "South", "RightTrigger2"]);
        assert_eq!(shown(&c, "Accelerate", false), ["ShiftRight", "ArrowUp"]);
        assert!(shown(&c, "Accelerate (analog)", true).is_empty());
    }

    #[test]
    fn assigning_keeps_the_first_old_key_and_moves_a_taken_one() {
        let mut c = Controls::default();
        c.assign("Brake", BindDevice::Keyboard, "ShiftLeft");
        assert_eq!(c.inputs("Brake", BindDevice::Keyboard), ["ShiftLeft", "ArrowDown"]);
        // The pad's two (not connected: kind 3) come first in the list and turn the keys round once more.
        assert_eq!(shown(&c, "Brake", false), ["ShiftLeft", "ArrowDown"]);
        assert_eq!(c.keys(GameAction::Brake), ["ShiftLeft", "ArrowDown"]);
        // A third key drops the second: the new one plus the first old one.
        c.assign("Brake", BindDevice::Keyboard, "KeyB");
        assert_eq!(c.inputs("Brake", BindDevice::Keyboard), ["KeyB", "ShiftLeft"]);
        // A key that is already the action's own leaves it alone.
        c.assign("Brake", BindDevice::Keyboard, "KeyB");
        assert_eq!(c.inputs("Brake", BindDevice::Keyboard), ["KeyB"]);
        // A key of another action moves over (after the yes of the question).
        assert_eq!(c.binding_owner(BindDevice::Keyboard, "KeyG"), Some("Show/hide ghost"));
        c.assign("Horn", BindDevice::Keyboard, "KeyG");
        assert_eq!(c.binding_owner(BindDevice::Keyboard, "KeyG"), Some("Horn"));
        assert!(c.inputs("Show/hide ghost", BindDevice::Keyboard).is_empty());
        assert_eq!(c.keys(GameAction::Horn), ["KeyG", "Numpad0"]);
        // The pad of an action is separate from its keys.
        c.assign("Brake", BindDevice::Pad, "East");
        assert_eq!(c.buttons(GameAction::Brake), [GpButton::East, GpButton::LeftTrigger2]);
        assert!(c.buttons(GameAction::Restart).is_empty());
        c.restore_defaults();
        assert_eq!(c, Controls::default());
    }

    #[test]
    fn launcher_changes_reach_the_list_and_the_list_roundtrips() {
        let mut s = Settings::default();
        s.controls.assign("Save replay", BindDevice::Keyboard, "KeyX");
        s.controls.bind_key(GameAction::Respawn, 0, "Space");
        let back = Settings::from_toml(&s.to_toml().unwrap()).unwrap();
        assert_eq!(back.controls.inputs("Respawn", BindDevice::Keyboard).len(), 2);
        assert_eq!(back.controls.binding_owner(BindDevice::Keyboard, "Space"), Some("Respawn"));
        assert_eq!(back.controls.inputs("Save replay", BindDevice::Keyboard), ["KeyX", "KeyS"]);
        assert_eq!(back.controls.keys(GameAction::Respawn), s.controls.keys(GameAction::Respawn));
        // Files from before the list get the default list with their own keys.
        let old = Settings::from_toml("[controls.keyboard]\nbrake = [\"KeyX\"]\n").unwrap();
        assert_eq!(old.controls.inputs("Brake", BindDevice::Keyboard), ["KeyX"]);
        assert_eq!(old.controls.binding_owner(BindDevice::Keyboard, "KeyX"), Some("Brake"));
    }

    #[test]
    fn page_labels_follow_the_reference() {
        assert_eq!(original_key_label("Escape"), "ESC");
        assert_eq!(original_key_label("ShiftLeft"), "SHIFT");
        assert_eq!(original_key_label("ControlRight"), "Right Ctrl");
        assert_eq!(original_key_label("Numpad0"), "NUM 0");
        assert_eq!(original_key_label("KeyX"), "X");
        assert_eq!(original_pad_label("East"), "Taste 1 (Pad 1)");
        assert_eq!(original_pad_label("LeftStickX"), "X-Achse (Pad 1)");
    }

    #[test]
    fn the_menu_opens_with_its_button() {
        let mut c = Controls::default();
        assert_eq!(c.menu_buttons(), [GpButton::Start]);
        c.assign("Menu", BindDevice::Pad, "RightThumb");
        assert_eq!(c.menu_buttons(), [GpButton::RightThumb], "Start is only the horn then");
        for d in KEY_TABLE {
            if let Some(w) = dik_to_winit(d) {
                assert_eq!(original_key_label(&w), dik_label(d), "{d}");
            }
        }
    }
}
