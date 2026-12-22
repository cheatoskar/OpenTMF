//! Touch buttons for driving (own design, the original has none): gas, brake,
//! left, right, respawn, restart and pause. Placement and size are edited on the pause screen (move by dragging,
//! size by the handle) and kept in `<data>/touch.txt`.
//!
//! With plugins installed a further button opens the plugin menu (docs/PLUGIN-API.md OFFEN-1, the phone's Insert
//! key): placeable while driving, and beside the edit switch on the pause screen. Its icon is Lucide's "puzzle",
//! the icon of horizon-ui-core's Mods tab (`HZ_ICON_PUZZLE`).
//!
//! In the track editor a column of buttons stands for editor keys a phone lacks:
//! rotate, delete, undo, test drive.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    Gas,
    Brake,
    Left,
    Right,
    Respawn,
    Restart,
    Pause,
    /// Opens the plugin menu; never held. Shown only while [`Touch::plugins`] is set.
    Plugins,
}

pub const ALL: [Btn; 8] =
    [Btn::Gas, Btn::Brake, Btn::Left, Btn::Right, Btn::Respawn, Btn::Restart, Btn::Pause, Btn::Plugins];

impl Btn {
    fn index(self) -> usize {
        ALL.iter().position(|b| *b == self).unwrap_or(0)
    }

    fn name(self) -> &'static str {
        match self {
            Btn::Gas => "gas",
            Btn::Brake => "brake",
            Btn::Left => "left",
            Btn::Right => "right",
            Btn::Respawn => "respawn",
            Btn::Restart => "restart",
            Btn::Pause => "pause",
            Btn::Plugins => "plugins",
        }
    }

    /// Icon number in the overlay shader.
    pub fn icon(self) -> u32 {
        match self {
            Btn::Plugins => ICON_PLUGINS,
            _ => self.index() as u32,
        }
    }
}

/// Icons of the edit controls (overlay shader).
pub const ICON_EDIT: u32 = 7;
pub const ICON_DONE: u32 = 8;
pub const ICON_RESET: u32 = 9;
/// Seam setting control (one icon per value) and the zone hint drawn in edit mode.
pub const ICON_SEAM_OFF: u32 = 17;
pub const ICON_SEAM_NARROW: u32 = 18;
pub const ICON_SEAM_WIDE: u32 = 19;
pub const ICON_SEAM_HINT: u32 = 20;
/// Frame rate limit control (one icon per choice of [`FPS_CHOICES`]).
pub const ICON_FPS_30: u32 = 21;
pub const ICON_FPS_60: u32 = 22;
pub const ICON_FPS_120: u32 = 23;
pub const ICON_FPS_MAX: u32 = 24;
pub const ICON_FPS_40: u32 = 25;
pub const ICON_FPS_90: u32 = 26;
/// Plugin menu (Lucide "puzzle").
pub const ICON_PLUGINS: u32 = 27;
/// Frame rate limits of the edit screen (0: none); a lower limit saves battery and heat.
pub const FPS_CHOICES: [u32; 6] = [30, 40, 60, 90, 120, 0];
pub const DEFAULT_FPS: u32 = 60;

pub fn fps_icon(fps: u32) -> u32 {
    match fps {
        30 => ICON_FPS_30,
        40 => ICON_FPS_40,
        60 => ICON_FPS_60,
        90 => ICON_FPS_90,
        120 => ICON_FPS_120,
        _ => ICON_FPS_MAX,
    }
}

/// 30, 60, 120, none, 30, ...
pub fn next_fps(fps: u32) -> u32 {
    let i = FPS_CHOICES.iter().position(|f| *f == fps).unwrap_or(0);
    FPS_CHOICES[(i + 1) % FPS_CHOICES.len()]
}
pub const ICON_DIM: u32 = 255;

/// Editor buttons, a layer over the unchanged editor: each sends one key of the original's editor
/// controls (game manual page 16, `de.mo` tooltips).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EdBtn {
    /// Right Ctrl / right mouse button: turn the block clockwise.
    Rotate,
    /// Delete: remove the block under the cursor.
    Delete,
    /// U: undo.
    Undo,
    /// Enter: racing (test) mode, "Enter racing mode! [Enter]".
    Test,
    /// Arrow keys: move the cursor (relative to the view).
    Up,
    Down,
    Left,
    Right,
    /// Space: place the block at the cursor.
    Place,
    /// Page up/down: raise/lower the cursor ("[Prev. Page]/[Next Page]").
    Raise,
    Lower,
}

pub const ED_ALL: [EdBtn; 11] = [
    EdBtn::Rotate,
    EdBtn::Delete,
    EdBtn::Undo,
    EdBtn::Test,
    EdBtn::Up,
    EdBtn::Down,
    EdBtn::Left,
    EdBtn::Right,
    EdBtn::Place,
    EdBtn::Raise,
    EdBtn::Lower,
];

impl EdBtn {
    pub fn icon(self) -> u32 {
        match self {
            EdBtn::Rotate => 10,
            EdBtn::Delete => 11,
            EdBtn::Undo => 12,
            EdBtn::Test => 13,
            EdBtn::Up => Btn::Gas.icon(),
            EdBtn::Down => Btn::Brake.icon(),
            EdBtn::Left => Btn::Left.icon(),
            EdBtn::Right => Btn::Right.icon(),
            EdBtn::Place => 14,
            EdBtn::Raise => 15,
            EdBtn::Lower => 16,
        }
    }
}

/// Centre as a fraction of the screen width/height, diameter as a fraction of the screen height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

const MIN_SIZE: f32 = 0.06;
const MAX_SIZE: f32 = 0.5;

/// Width of the seam between gas and brake, where one finger holds both.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Seam {
    Off,
    Narrow,
    Wide,
}

impl Seam {
    fn name(self) -> &'static str {
        match self {
            Seam::Off => "off",
            Seam::Narrow => "narrow",
            Seam::Wide => "wide",
        }
    }

    fn from_name(s: &str) -> Option<Seam> {
        [Seam::Off, Seam::Narrow, Seam::Wide].into_iter().find(|v| v.name() == s)
    }

    /// Off, narrow, wide, off, ...
    pub fn next(self) -> Seam {
        match self {
            Seam::Off => Seam::Narrow,
            Seam::Narrow => Seam::Wide,
            Seam::Wide => Seam::Off,
        }
    }

    pub fn icon(self) -> u32 {
        match self {
            Seam::Off => ICON_SEAM_OFF,
            Seam::Narrow => ICON_SEAM_NARROW,
            Seam::Wide => ICON_SEAM_WIDE,
        }
    }

    /// Half the band thickness along the line between the centres, as a fraction of the screen height.
    fn half_thickness(self) -> Option<f32> {
        match self {
            Seam::Off => None,
            Seam::Narrow => Some(0.03),
            Seam::Wide => Some(0.06),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub places: [Place; 8],
    pub seam: Seam,
    /// Frame rate limit, one of [`FPS_CHOICES`].
    pub fps: u32,
}

impl Default for Layout {
    /// Thumbs: steering bottom left, gas/brake bottom right, respawn/restart above them, pause top centre (the
    /// HUD has boxes top left and top right); kept clear of the outer 5 % where a landscape navigation bar sits.
    /// The edit controls take the top row (y 0.08), so the pause button sits below it; the plugin button beside it.
    fn default() -> Layout {
        let p = |x, y, size| Place { x, y, size };
        Layout {
            places: [
                p(0.86, 0.72, 0.26),
                p(0.72, 0.82, 0.20),
                p(0.10, 0.76, 0.24),
                p(0.25, 0.76, 0.24),
                p(0.86, 0.40, 0.15),
                p(0.75, 0.50, 0.12),
                p(0.50, 0.22, 0.11),
                p(0.60, 0.22, 0.09),
            ],
            seam: Seam::Narrow,
            fps: DEFAULT_FPS,
        }
    }
}

impl Layout {
    pub fn parse(text: &str) -> Layout {
        let mut l = Layout::default();
        for line in text.lines() {
            let mut it = line.split_whitespace();
            let Some(name) = it.next() else { continue };
            if name == "seam" {
                if let Some(s) = it.next().and_then(Seam::from_name) {
                    l.seam = s;
                }
                continue;
            }
            if name == "fps" {
                if let Some(f) = it.next().and_then(|v| v.parse().ok()).filter(|f| FPS_CHOICES.contains(f)) {
                    l.fps = f;
                }
                continue;
            }
            let nums: Vec<f32> = it.filter_map(|v| v.parse().ok()).filter(|v: &f32| v.is_finite()).collect();
            if let (Some(b), [x, y, size]) = (ALL.iter().find(|b| b.name() == name), nums.as_slice()) {
                l.places[b.index()] = Place { x: x.clamp(0.0, 1.0), y: y.clamp(0.0, 1.0), size: size.clamp(MIN_SIZE, MAX_SIZE) };
            }
        }
        l
    }

    pub fn to_text(&self) -> String {
        let mut t: String = ALL
            .iter()
            .map(|b| {
                let p = self.places[b.index()];
                format!("{} {:.4} {:.4} {:.4}\n", b.name(), p.x, p.y, p.size)
            })
            .collect();
        t.push_str(&format!("seam {}\n", self.seam.name()));
        t.push_str(&format!("fps {}\n", self.fps));
        t
    }

    pub fn load(path: &Path) -> Layout {
        std::fs::read_to_string(path).map(|t| Layout::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(path, self.to_text())
    }
}

pub fn layout_file() -> Option<PathBuf> {
    tmf_paths::data_dir().map(|d| d.join("touch.txt"))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Menus, replays, loading: touches go to the menu as a mouse.
    Hidden,
    Drive,
    /// Pause screen: only the edit switch (and the plugin button) is shown; other touches go to the menu.
    Paused,
    Edit,
    /// Track editor (building): the editor buttons; other touches go to the editor's gestures.
    Editor,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    One(Btn),
    Seam,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Grab {
    Press(Btn),
    /// In the seam between gas and brake: holds both.
    Seam,
    Move(Btn, [f32; 2]),
    Resize(Btn),
    Ed(EdBtn),
    /// Taken by the overlay without an action (edit switch, done, reset, empty space in edit mode).
    Eaten,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Down,
    Move,
    Up,
}

/// What the client has to do after a touch event.
#[derive(Default, Debug, PartialEq)]
pub struct Outcome {
    /// The overlay took the touch; otherwise it goes on to the menu as a mouse.
    pub consumed: bool,
    /// Buttons whose held state changed.
    pub changed: Vec<(Btn, bool)>,
    /// The edit mode was left: the game should go on showing the pause screen.
    pub edit_done: bool,
    /// Editor buttons pressed by this touch.
    pub editor: Vec<EdBtn>,
    /// The plugin button was pressed: open the plugin menu.
    pub plugin_menu: bool,
}

pub struct Touch {
    pub layout: Layout,
    pub mode: Mode,
    screen: [f32; 2],
    fingers: Vec<(u64, Grab)>,
    file: Option<PathBuf>,
    /// A gamepad drives: the driving buttons are hidden until the next touch.
    pad_active: bool,
    /// The pad can drive in this state (the client's races; the editor's test drive has no pad on the PC either).
    pub pad_drives: bool,
    /// Respawn exists only while racing: not after the finish.
    respawn_off: bool,
    /// The plugin menu can be opened (plugin host running): the plugin button is shown.
    pub plugins: bool,
}

/// Hit radius relative to the drawn radius (thumbs miss small targets).
const HIT_SLACK: f32 = 1.15;

/// The seam exists only while the hit circles of gas and brake are at most this far apart (fraction of the
/// screen height).
const SEAM_MAX_GAP: f32 = 0.06;
/// Half extent of the band across the seam, relative to the smaller hit radius.
const SEAM_SPAN: f32 = 0.6;

/// The seam as a rectangle in pixels: centre, unit axis (gas to brake), half length along the axis, half width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeamZone {
    pub centre: [f32; 2],
    pub axis: [f32; 2],
    pub half_len: f32,
    pub half_width: f32,
}

impl SeamZone {
    pub fn contains(&self, p: [f32; 2]) -> bool {
        let (dx, dy) = (p[0] - self.centre[0], p[1] - self.centre[1]);
        let along = dx * self.axis[0] + dy * self.axis[1];
        let across = dx * -self.axis[1] + dy * self.axis[0];
        along.abs() <= self.half_len && across.abs() <= self.half_width
    }
}

impl Touch {
    pub fn new(file: Option<PathBuf>) -> Touch {
        let layout = file.as_deref().map(Layout::load).unwrap_or_default();
        Touch {
            layout,
            mode: Mode::Hidden,
            screen: [1.0, 1.0],
            fingers: Vec::new(),
            file,
            pad_active: false,
            pad_drives: true,
            respawn_off: false,
            plugins: false,
        }
    }

    pub fn set_screen(&mut self, w: f32, h: f32) {
        self.screen = [w.max(1.0), h.max(1.0)];
    }

    /// Centre and radius in pixels.
    pub fn circle(&self, b: Btn) -> ([f32; 2], f32) {
        let p = self.layout.places[b.index()];
        ([p.x * self.screen[0], p.y * self.screen[1]], p.size * self.screen[1] * 0.5)
    }

    /// Resize handle of a button in edit mode (lower right on the rim).
    pub fn handle(&self, b: Btn) -> ([f32; 2], f32) {
        let (c, r) = self.circle(b);
        let d = r * std::f32::consts::FRAC_1_SQRT_2;
        ([c[0] + d, c[1] + d], (r * 0.3).max(self.screen[1] * 0.025))
    }

    /// Edit switch (pause screen), done, reset and seam setting (edit mode): top centre. The screen edges belong to the system
    /// (navigation bar, edge gestures): touches there never reach the app.
    pub fn control(&self, icon: u32) -> ([f32; 2], f32) {
        let (w, h) = (self.screen[0], self.screen[1]);
        let r = h * 0.045;
        match icon {
            ICON_DONE => ([w * 0.5 - r * 1.5, h * 0.08], r),
            ICON_RESET => ([w * 0.5 + r * 1.5, h * 0.08], r),
            ICON_SEAM_OFF..=ICON_SEAM_WIDE => ([w * 0.5 + r * 4.5, h * 0.08], r),
            ICON_FPS_30..=ICON_FPS_MAX => ([w * 0.5 - r * 4.5, h * 0.08], r),
            // Pause screen only, where the edit switch is the row's single other control.
            ICON_PLUGINS => ([w * 0.5 + r * 3.0, h * 0.08], r),
            _ => ([w * 0.5, h * 0.08], r),
        }
    }

    /// Editor buttons, clear of the editor's own bars (top bar, bottom panels): a column at the right for the
    /// actions, a cross at the left for the cursor with Place in its middle, and raise/lower beside it.
    pub fn ed_circle(&self, b: EdBtn) -> ([f32; 2], f32) {
        let (w, h) = (self.screen[0], self.screen[1]);
        let col = |i: f32| ([w * 0.93, h * (0.14 + 0.145 * i)], h * 0.06);
        let (cx, cy, d, r) = (w * 0.11, h * 0.55, h * 0.125, h * 0.055);
        match b {
            EdBtn::Rotate => col(0.0),
            EdBtn::Delete => col(1.0),
            EdBtn::Undo => col(2.0),
            EdBtn::Test => col(3.0),
            EdBtn::Up => ([cx, cy - d], r),
            EdBtn::Down => ([cx, cy + d], r),
            EdBtn::Left => ([cx - d, cy], r),
            EdBtn::Right => ([cx + d, cy], r),
            EdBtn::Place => ([cx, cy], h * 0.05),
            EdBtn::Raise => ([cx + h * 0.29, cy - h * 0.075], r),
            EdBtn::Lower => ([cx + h * 0.29, cy + h * 0.075], r),
        }
    }

    fn ed_hit(&self, p: [f32; 2]) -> Option<EdBtn> {
        ED_ALL.iter().copied().find(|b| {
            let (c, r) = self.ed_circle(*b);
            Self::inside(c, r * HIT_SLACK, p)
        })
    }

    /// Driving buttons hidden because the pad drives.
    pub fn pad_hides(&self) -> bool {
        self.pad_active && self.pad_drives
    }

    /// The pad was used: the driving buttons go away (and let go of what fingers held on them).
    pub fn pad_used(&mut self) -> Outcome {
        if self.pad_active {
            return Outcome::default();
        }
        self.pad_active = true;
        if !self.pad_hides() || self.mode != Mode::Drive {
            return Outcome::default();
        }
        let before = self.held();
        self.fingers.retain(|(_, g)| !matches!(g, Grab::Press(_) | Grab::Seam));
        Outcome { changed: before.into_iter().map(|b| (b, false)).collect(), ..Outcome::default() }
    }

    /// The pad is gone: the buttons come back.
    pub fn pad_gone(&mut self) {
        self.pad_active = false;
    }

    /// Respawn off after the finish; a held respawn is let go.
    pub fn set_respawn(&mut self, on: bool) -> Outcome {
        if self.respawn_off != on {
            return Outcome::default();
        }
        self.respawn_off = !on;
        let before = self.held();
        if !on {
            self.fingers.retain(|(_, g)| *g != Grab::Press(Btn::Respawn));
        }
        let after = self.held();
        Outcome { changed: before.into_iter().filter(|b| !after.contains(b)).map(|b| (b, false)).collect(), ..Outcome::default() }
    }

    fn shown(&self, b: Btn) -> bool {
        match b {
            Btn::Respawn => !(self.respawn_off && self.mode == Mode::Drive),
            Btn::Plugins => self.plugins,
            _ => true,
        }
    }

    fn inside(c: [f32; 2], r: f32, p: [f32; 2]) -> bool {
        let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
        dx * dx + dy * dy <= r * r
    }

    fn hit(&self, p: [f32; 2]) -> Option<Btn> {
        // Last drawn on top: search in reverse.
        ALL.iter().rev().copied().filter(|b| self.shown(*b)).find(|b| {
            let (c, r) = self.circle(*b);
            Self::inside(c, r * HIT_SLACK, p)
        })
    }

    /// The band between gas and brake where one finger holds both; none when off or when the two buttons are
    /// too far apart for a seam.
    pub fn seam_zone(&self) -> Option<SeamZone> {
        let h = self.screen[1];
        let half = self.layout.seam.half_thickness()? * h;
        let ((cg, rg), (cb, rb)) = (self.circle(Btn::Gas), self.circle(Btn::Brake));
        let (rg, rb) = (rg * HIT_SLACK, rb * HIT_SLACK);
        let (dx, dy) = (cb[0] - cg[0], cb[1] - cg[1]);
        let d = dx.hypot(dy);
        if d <= (rg - rb).abs().max(1.0) || d - rg - rb > SEAM_MAX_GAP * h {
            return None;
        }
        let axis = [dx / d, dy / d];
        // Between the two hit edges (the gap, or the overlap), at least the setting's thickness.
        let (a, b) = (rg.min(d - rb), rg.max(d - rb));
        let mid = (a + b) * 0.5;
        Some(SeamZone {
            centre: [cg[0] + axis[0] * mid, cg[1] + axis[1] * mid],
            axis,
            half_len: ((b - a) * 0.5).max(half),
            half_width: SEAM_SPAN * rg.min(rb),
        })
    }

    /// What a finger at `p` presses: one button, or gas and brake together in the seam. Another button
    /// (respawn, pause) wins over the seam where they overlap.
    fn target(&self, p: [f32; 2]) -> Option<Target> {
        let b = self.hit(p);
        if matches!(b, None | Some(Btn::Gas | Btn::Brake)) && self.seam_zone().is_some_and(|z| z.contains(p)) {
            return Some(Target::Seam);
        }
        b.map(Target::One)
    }

    /// Buttons held by at least one finger, in the order of `ALL`.
    pub fn held(&self) -> Vec<Btn> {
        ALL.into_iter().filter(|b| self.is_held(*b)).collect()
    }

    pub fn is_held(&self, b: Btn) -> bool {
        self.fingers.iter().any(|(_, g)| match g {
            Grab::Press(x) => *x == b,
            Grab::Seam => matches!(b, Btn::Gas | Btn::Brake),
            _ => false,
        })
    }

    pub fn set_mode(&mut self, mode: Mode) -> Outcome {
        if mode == self.mode || (self.mode == Mode::Edit && mode == Mode::Paused) {
            return Outcome::default();
        }
        let before = self.held();
        self.mode = mode;
        self.fingers.clear();
        Outcome { changed: before.into_iter().map(|b| (b, false)).collect(), ..Outcome::default() }
    }

    pub fn on_touch(&mut self, id: u64, phase: Phase, p: [f32; 2]) -> Outcome {
        let before = self.held();
        let mut out = Outcome::default();
        let known = self.fingers.iter().position(|(f, _)| *f == id);
        match (phase, known) {
            (Phase::Down, _) => {
                if let Some(i) = known {
                    self.fingers.remove(i);
                }
                if let Some(g) = self.grab(p, &mut out) {
                    self.fingers.push((id, g));
                    out.consumed = true;
                }
            }
            (Phase::Move, Some(i)) => {
                out.consumed = true;
                match self.fingers[i].1 {
                    // Sliding a thumb from one driving button to the next (brake to gas, left to right).
                    Grab::Press(_) | Grab::Seam => {
                        let was_seam = self.fingers[i].1 == Grab::Seam;
                        match self.target(p) {
                            Some(Target::One(Btn::Pause | Btn::Plugins)) => {}
                            Some(Target::One(b)) => self.fingers[i].1 = Grab::Press(b),
                            Some(Target::Seam) => self.fingers[i].1 = Grab::Seam,
                            // Out of the seam into empty space: keep the nearer of the two.
                            None if was_seam => self.fingers[i].1 = Grab::Press(self.nearer_of_gas_brake(p)),
                            None => {}
                        }
                    }
                    Grab::Move(b, off) => {
                        let pl = &mut self.layout.places[b.index()];
                        pl.x = ((p[0] - off[0]) / self.screen[0]).clamp(0.0, 1.0);
                        pl.y = ((p[1] - off[1]) / self.screen[1]).clamp(0.0, 1.0);
                    }
                    Grab::Resize(b) => {
                        let (c, _) = self.circle(b);
                        let d = ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt();
                        self.layout.places[b.index()].size = (2.0 * d / self.screen[1]).clamp(MIN_SIZE, MAX_SIZE);
                    }
                    Grab::Eaten | Grab::Ed(_) => {}
                }
            }
            (Phase::Up, Some(i)) => {
                out.consumed = true;
                let (_, g) = self.fingers.remove(i);
                if matches!(g, Grab::Move(..) | Grab::Resize(_)) {
                    self.save();
                }
            }
            (_, None) => {}
        }
        let after = self.held();
        out.changed.extend(before.iter().filter(|b| !after.contains(b)).map(|b| (*b, false)));
        out.changed.extend(after.iter().filter(|b| !before.contains(b)).map(|b| (*b, true)));
        out
    }

    fn nearer_of_gas_brake(&self, p: [f32; 2]) -> Btn {
        let dist = |b: Btn| {
            let (c, _) = self.circle(b);
            (p[0] - c[0]).hypot(p[1] - c[1])
        };
        if dist(Btn::Gas) <= dist(Btn::Brake) { Btn::Gas } else { Btn::Brake }
    }

    fn grab(&mut self, p: [f32; 2], out: &mut Outcome) -> Option<Grab> {
        match self.mode {
            Mode::Hidden => None,
            // The first touch after driving with the pad only brings the buttons back.
            Mode::Drive if self.pad_hides() => {
                self.pad_active = false;
                Some(Grab::Eaten)
            }
            Mode::Drive => self.target(p).map(|t| match t {
                Target::One(Btn::Plugins) => {
                    out.plugin_menu = true;
                    Grab::Eaten
                }
                Target::One(b) => Grab::Press(b),
                Target::Seam => Grab::Seam,
            }),
            Mode::Editor => self.ed_hit(p).map(|b| {
                out.editor.push(b);
                Grab::Ed(b)
            }),
            Mode::Paused => {
                let (c, r) = self.control(ICON_PLUGINS);
                if self.plugins && Self::inside(c, r * HIT_SLACK, p) {
                    out.plugin_menu = true;
                    return Some(Grab::Eaten);
                }
                let (c, r) = self.control(ICON_EDIT);
                Self::inside(c, r * HIT_SLACK, p).then(|| {
                    self.mode = Mode::Edit;
                    Grab::Eaten
                })
            }
            Mode::Edit => {
                let (c, r) = self.control(ICON_DONE);
                if Self::inside(c, r * HIT_SLACK, p) {
                    self.mode = Mode::Paused;
                    self.save();
                    out.edit_done = true;
                    return Some(Grab::Eaten);
                }
                let (c, r) = self.control(ICON_RESET);
                if Self::inside(c, r * HIT_SLACK, p) {
                    self.layout = Layout::default();
                    self.save();
                    return Some(Grab::Eaten);
                }
                let (c, r) = self.control(ICON_SEAM_NARROW);
                if Self::inside(c, r * HIT_SLACK, p) {
                    self.layout.seam = self.layout.seam.next();
                    self.save();
                    return Some(Grab::Eaten);
                }
                let (c, r) = self.control(ICON_FPS_60);
                if Self::inside(c, r * HIT_SLACK, p) {
                    self.layout.fps = next_fps(self.layout.fps);
                    self.save();
                    return Some(Grab::Eaten);
                }
                for b in ALL.iter().rev().copied().filter(|b| self.shown(*b)) {
                    let (c, r) = self.handle(b);
                    if Self::inside(c, r * HIT_SLACK, p) {
                        return Some(Grab::Resize(b));
                    }
                }
                Some(match self.hit(p) {
                    Some(b) => {
                        let (c, _) = self.circle(b);
                        Grab::Move(b, [p[0] - c[0], p[1] - c[1]])
                    }
                    None => Grab::Eaten,
                })
            }
        }
    }

    fn save(&self) {
        if let Some(f) = &self.file
            && let Err(e) = self.layout.save(f)
        {
            eprintln!("Touch layout not saved ({}): {e}", f.display());
        }
    }

    /// Bounding squares (x0, y0, x1, y1) of the buttons on screen now, for plugins (`get_hud_rects`).
    pub fn rects(&self) -> Vec<[f32; 4]> {
        self.shapes()
            .into_iter()
            .filter(|(_, r, icon, _)| *r > 0.0 && !matches!(*icon, ICON_DIM | ICON_SEAM_HINT))
            .map(|(c, r, ..)| [c[0] - r, c[1] - r, c[0] + r, c[1] + r])
            .collect()
    }

    /// Circles to draw: centre, radius, icon, flags (bit 0 held, bit 1 edit).
    pub fn shapes(&self) -> Vec<([f32; 2], f32, u32, u32)> {
        let mut v = Vec::new();
        match self.mode {
            Mode::Hidden => {}
            Mode::Drive if self.pad_hides() => {}
            Mode::Drive => {
                for b in ALL.into_iter().filter(|b| self.shown(*b)) {
                    let (c, r) = self.circle(b);
                    v.push((c, r, b.icon(), u32::from(self.is_held(b))));
                }
            }
            Mode::Editor => {
                for b in ED_ALL {
                    let (c, r) = self.ed_circle(b);
                    let held = self.fingers.iter().any(|(_, g)| *g == Grab::Ed(b));
                    v.push((c, r, b.icon(), u32::from(held)));
                }
            }
            Mode::Paused => {
                let (c, r) = self.control(ICON_EDIT);
                v.push((c, r, ICON_EDIT, 0));
                if self.plugins {
                    let (c, r) = self.control(ICON_PLUGINS);
                    v.push((c, r, ICON_PLUGINS, 0));
                }
            }
            Mode::Edit => {
                v.push(([0.0, 0.0], 0.0, ICON_DIM, 0));
                if let Some(z) = self.seam_zone() {
                    let radius = z.half_len.hypot(z.half_width);
                    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
                    let angle = z.axis[1].atan2(z.axis[0]).rem_euclid(std::f32::consts::TAU);
                    let angle = ((angle / std::f32::consts::TAU * 256.0).round() as u32) & 255;
                    let flags = (angle << 8) | (q(z.half_len / radius) << 16) | (q(z.half_width / radius) << 24);
                    v.push((z.centre, radius, ICON_SEAM_HINT, flags));
                }
                for b in ALL.into_iter().filter(|b| self.shown(*b)) {
                    let (c, r) = self.circle(b);
                    v.push((c, r, b.icon(), 2));
                    let (c, r) = self.handle(b);
                    v.push((c, r, ICON_EDIT, 3));
                }
                for icon in [ICON_DONE, ICON_RESET, self.layout.seam.icon(), fps_icon(self.layout.fps)] {
                    let (c, r) = self.control(icon);
                    v.push((c, r, icon, 0));
                }
            }
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Driving buttons shown without plugins (the plugin button is hidden).
    const DRIVING: usize = ALL.len() - 1;

    fn touch() -> Touch {
        let mut t = Touch::new(None);
        t.set_screen(2000.0, 1000.0);
        t
    }

    #[test]
    fn layout_text_round_trip_and_clamps() {
        let mut l = Layout::default();
        l.places[0] = Place { x: 0.5, y: 0.25, size: 0.3 };
        assert_eq!(Layout::parse(&l.to_text()), l);
        let p = Layout::parse("gas 2 -1 9\nunknown 1 1 1\nbrake 0.1 x\n");
        assert_eq!(p.places[0], Place { x: 1.0, y: 0.0, size: MAX_SIZE });
        assert_eq!(p.places[1], Layout::default().places[1]);
    }

    #[test]
    fn rects_are_the_buttons_on_screen() {
        let mut t = touch();
        assert!(t.rects().is_empty(), "hidden layer");
        t.set_mode(Mode::Drive);
        let rects = t.rects();
        assert_eq!(rects.len(), DRIVING);
        let (c, r) = t.circle(Btn::Gas);
        assert!(rects.contains(&[c[0] - r, c[1] - r, c[0] + r, c[1] + r]));
        t.set_mode(Mode::Paused);
        assert_eq!(t.rects().len(), 1, "the edit switch");
    }

    #[test]
    fn press_slide_and_release() {
        let mut t = touch();
        t.set_mode(Mode::Drive);
        let (brake, _) = t.circle(Btn::Brake);
        let (gas, _) = t.circle(Btn::Gas);
        let o = t.on_touch(1, Phase::Down, brake);
        assert!(o.consumed);
        assert_eq!(o.changed, vec![(Btn::Brake, true)]);
        let o = t.on_touch(1, Phase::Move, gas);
        assert_eq!(o.changed, vec![(Btn::Brake, false), (Btn::Gas, true)]);
        let o = t.on_touch(2, Phase::Down, [1000.0, 300.0]);
        assert!(!o.consumed, "empty space goes on to the game");
        let o = t.on_touch(1, Phase::Up, gas);
        assert_eq!(o.changed, vec![(Btn::Gas, false)]);
    }

    #[test]
    fn fingers_hold_their_buttons_independently() {
        let mut t = touch();
        t.set_mode(Mode::Drive);
        let (gas, _) = t.circle(Btn::Gas);
        let (brake, _) = t.circle(Btn::Brake);
        let (left, _) = t.circle(Btn::Left);
        assert_eq!(t.on_touch(10, Phase::Down, gas).changed, vec![(Btn::Gas, true)]);
        assert_eq!(t.on_touch(11, Phase::Down, brake).changed, vec![(Btn::Brake, true)]);
        assert_eq!(t.on_touch(12, Phase::Down, left).changed, vec![(Btn::Left, true)]);
        // Android repeats every finger in each move event; small wobbles change nothing.
        for (id, p) in [(10, gas), (11, brake), (12, left)] {
            assert!(t.on_touch(id, Phase::Move, [p[0] + 3.0, p[1] - 2.0]).changed.is_empty());
        }
        assert!(t.is_held(Btn::Gas) && t.is_held(Btn::Brake) && t.is_held(Btn::Left));
        assert_eq!(t.on_touch(11, Phase::Up, brake).changed, vec![(Btn::Brake, false)]);
        assert!(t.is_held(Btn::Gas) && t.is_held(Btn::Left) && !t.is_held(Btn::Brake));
        assert_eq!(t.on_touch(11, Phase::Down, brake).changed, vec![(Btn::Brake, true)]);
        assert_eq!(t.on_touch(10, Phase::Up, gas).changed, vec![(Btn::Gas, false)]);
        assert!(t.is_held(Btn::Brake) && t.is_held(Btn::Left));
    }

    #[test]
    fn edit_moves_and_resizes() {
        let mut t = touch();
        t.set_mode(Mode::Paused);
        let (sw, _) = t.control(ICON_EDIT);
        assert!(t.on_touch(1, Phase::Down, sw).consumed);
        t.on_touch(1, Phase::Up, sw);
        assert_eq!(t.mode, Mode::Edit);
        let (c, _) = t.circle(Btn::Pause);
        t.on_touch(2, Phase::Down, c);
        t.on_touch(2, Phase::Move, [1000.0, 500.0]);
        t.on_touch(2, Phase::Up, [1000.0, 500.0]);
        let p = t.layout.places[Btn::Pause.index()];
        assert!((p.x - 0.5).abs() < 1e-4 && (p.y - 0.5).abs() < 1e-4);
        let (h, _) = t.handle(Btn::Pause);
        t.on_touch(3, Phase::Down, h);
        t.on_touch(3, Phase::Move, [1000.0, 700.0]);
        assert!((t.layout.places[Btn::Pause.index()].size - 0.4).abs() < 1e-4);
        t.on_touch(3, Phase::Up, [1000.0, 700.0]);
        let (done, _) = t.control(ICON_DONE);
        assert!(t.on_touch(4, Phase::Down, done).edit_done);
        assert_eq!(t.mode, Mode::Paused);
    }

    #[test]
    fn pad_hides_the_driving_buttons_until_a_touch() {
        let mut t = touch();
        t.set_mode(Mode::Drive);
        let (gas, _) = t.circle(Btn::Gas);
        t.on_touch(1, Phase::Down, gas);
        assert_eq!(t.pad_used().changed, vec![(Btn::Gas, false)]);
        assert!(t.shapes().is_empty());
        assert!(t.pad_used().changed.is_empty());
        t.on_touch(1, Phase::Up, gas);
        // The restoring touch presses nothing, even on a button.
        let o = t.on_touch(2, Phase::Down, gas);
        assert!(o.consumed && o.changed.is_empty());
        t.on_touch(2, Phase::Up, gas);
        assert_eq!(t.shapes().len(), DRIVING);
        assert_eq!(t.on_touch(3, Phase::Down, gas).changed, vec![(Btn::Gas, true)]);
        t.on_touch(3, Phase::Up, gas);
        t.pad_used();
        t.pad_gone();
        assert_eq!(t.shapes().len(), DRIVING);
    }

    #[test]
    fn pad_does_not_hide_where_it_cannot_drive() {
        let mut t = touch();
        t.set_mode(Mode::Drive);
        t.pad_drives = false;
        t.pad_used();
        assert_eq!(t.shapes().len(), DRIVING);
        t.pad_drives = true;
        assert!(t.shapes().is_empty());
    }

    #[test]
    fn no_respawn_after_the_finish() {
        let mut t = touch();
        t.set_mode(Mode::Drive);
        let (c, _) = t.circle(Btn::Respawn);
        t.on_touch(1, Phase::Down, c);
        assert_eq!(t.set_respawn(false).changed, vec![(Btn::Respawn, false)]);
        assert_eq!(t.shapes().len(), DRIVING - 1);
        assert!(!t.on_touch(2, Phase::Down, c).changed.contains(&(Btn::Respawn, true)));
        assert!(t.set_respawn(false).changed.is_empty());
        t.set_respawn(true);
        assert_eq!(t.on_touch(3, Phase::Down, c).changed, vec![(Btn::Respawn, true)]);
    }

    #[test]
    fn editor_buttons_fire_on_touch() {
        let mut t = touch();
        t.set_mode(Mode::Editor);
        assert_eq!(t.shapes().len(), ED_ALL.len());
        let (c, _) = t.ed_circle(EdBtn::Undo);
        let o = t.on_touch(1, Phase::Down, c);
        assert!(o.consumed);
        assert_eq!(o.editor, vec![EdBtn::Undo]);
        assert!(o.changed.is_empty());
        assert!(t.on_touch(1, Phase::Up, c).editor.is_empty());
        assert!(!t.on_touch(2, Phase::Down, [1000.0, 500.0]).consumed, "the rest goes to the editor");
    }

    #[test]
    fn editor_buttons_do_not_overlap() {
        let mut t = touch();
        t.set_mode(Mode::Editor);
        for a in ED_ALL {
            let (c, _) = t.ed_circle(a);
            assert_eq!(t.ed_hit(c), Some(a), "{a:?}");
            for b in ED_ALL.into_iter().filter(|b| *b != a) {
                let ((p, r1), (q, r2)) = (t.ed_circle(a), t.ed_circle(b));
                assert!((p[0] - q[0]).hypot(p[1] - q[1]) > r1 + r2, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn leaving_drive_releases_held_buttons() {
        let mut t = touch();
        t.set_mode(Mode::Drive);
        let (c, _) = t.circle(Btn::Left);
        t.on_touch(7, Phase::Down, c);
        assert_eq!(t.set_mode(Mode::Hidden).changed, vec![(Btn::Left, false)]);
        assert!(t.held().is_empty());
    }
}
