//! Editor overlay with egui: menu bar on top, block toolbar at the bottom, drive HUD.

use egui::{Color32, Pos2, Rect, RichText};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

use tmf_menu::scene::Catalog;
use tmf_ui::Painter;
use crate::barlayout::BarLayout;
use crate::state::EditorState;

#[derive(Clone, Debug, PartialEq)]
pub enum UiAction {
    Rename(String),
    /// A block of the simple editor's strip (slot index from 0).
    SimpleSlot(usize),
    /// A block of the puzzle stock (slot index from 0).
    PuzzleSlot(usize),
    Save,
    Undo,
    Redo,
    ToggleErase,
    ToggleSkin,
    /// Picture chosen for the block of the skin chooser (`None` removes the skin).
    SkinPick(Option<String>),
    /// Eyedropper: take the block under the cursor.
    Pipette,
    /// "Erase all blocks" of the editor menu.
    EraseAll,
    /// "Show/Hide helpers" of the editor menu.
    ToggleHelpers,
    /// "Keep track" of the leaving question: save, then leave.
    QuitKeep,
    /// "Discard changes": leave without saving.
    QuitDiscard,
    Rotate,
    TestDrive,
    /// The car button and Enter: test mode on or off (`ButtonPlayOnClick`).
    ToggleTestMode,
    BackToEditor,
    /// Save under the name chosen in the save dialog (also the track's name).
    SaveNamed(String),
    /// Close the race menu and drive on.
    ResumeDrive,
    /// "Retry" of the race result: the test drive starts over.
    RetryDrive,
    /// Camera turn from the camera pad: (yaw, pitch) in radians.
    Orbit(f32, f32),
    Category(usize),
    Folder(usize),
    Block(usize),
    /// A tile of the folder strip.
    Entry(crate::state::Entry),
    /// Back to the parent folder.
    FolderUp,
    /// Cursor height step.
    Height(i32),
    /// Leave the editor: asks first (`FrameDialogQuitEditor`).
    Quit,
    /// Back out of the car painter screen.
    TogglePainter,
    /// Test drive that validates the track (the flag button).
    Validate,
    /// Underground mode: the terrain of the play area is hidden.
    Underground,
    /// Free look as a toggle (the magnifier button), like holding Alt.
    Freelook,
    /// Camera distance factor (zoom arrows).
    Zoom(f32),
    SetMedals(i32, i32, i32),
    SetComments(String),
    /// The track's own music (stored path), `None` for the game's.
    SetMusic(Option<String>),
    SetTimeLimit(i32),
    SetLaps(u32),
    SetPassword(String),
    ComputeShadows,
    AbortShadows,
    /// The panel of the added objects.
    Objects(crate::placing::Act),
    /// The panel and the tiles of the own blocks.
    Own(crate::pieces::Act),
    /// A box of cells.
    Region(crate::region_run::Act),
    /// A group of the added tools.
    Tab(crate::toolbox::Tab),
    /// The next click takes the block under the pointer into the hand.
    Take,
}

/// UI-only switches.
#[derive(Default)]
pub struct ViewFlags {
    pub camera_pad: bool,
    /// Developer line with cursor, preview timing and fps (F1).
    pub dev: bool,
    /// Objectives window.
    pub objectives: bool,
    /// Open editor dialog (menu, help, leaving question).
    pub dialog: Option<crate::dialogs::Kind>,
    /// The save dialog (`FrameDialogSaveAs`) is open.
    pub save_as: bool,
    /// Progress of the running shadow computation (set by the app every frame).
    pub shadows_progress: f32,
}

/// What the overlay shows besides the editor state.
pub struct HudInfo<'a> {
    pub underground: bool,
    /// The editor's test mode is on (car button selected).
    pub test_mode: bool,
    pub freelook: bool,
    pub fps: f32,
    pub preview: &'a str,
    /// `Some` while driving.
    pub drive: Option<crate::racehud::DriveHud>,
    /// Helper geometry (the ground grid) is shown.
    pub helpers: bool,
    /// Undo and redo of blocks and added things together; the blocks' own otherwise.
    pub undo: Option<[bool; 2]>,
    /// Names over the added objects, in window pixels.
    pub labels: Vec<([f32; 2], tmf_place::Text)>,
    pub region: Option<crate::region_run::Shown>,
    /// `Some` in the editor with our additions.
    pub own: Option<crate::toolbox::Shown>,
}

pub struct Overlay {
    ctx: egui::Context,
    painter: Painter,
    jobs: Vec<egui::ClippedPrimitive>,
    events: Vec<egui::Event>,
    size_px: [u32; 2],
    ppp: f32,
    mods: ModifiersState,
    pointer: Option<Pos2>,
    /// Panel rectangles of the last frame (points); clicks there belong to the UI.
    panels: Vec<Rect>,
    start: std::time::Instant,
    name_edit: String,
    wants_keys: bool,
    /// Toolbar icons by block name.
    icons: std::collections::HashMap<String, egui::TextureHandle>,
    /// The game's own texts (tooltips, placement errors) in the chosen language.
    tr: Catalog,
    layout: Option<BarLayout>,
    pub view: ViewFlags,
    /// The game's own MediaTracker interface; loaded when the replay editor first draws.
    pub(crate) orig: Option<Box<crate::orig::OrigUi>>,
    mt: Option<Box<crate::mt::MtScreen>>,
    objectives: Option<Box<crate::objectives::Objectives>>,
    paint_ui: Option<Box<crate::painter::PainterUi>>,
    dialog: Option<Box<crate::dialogs::Dialog>>,
    /// The race interface of the test drive (HUD, race menu, result).
    pub race: crate::racehud::RaceUi,
    save: Option<Box<crate::savedlg::SaveDialog>>,
    painter_on: bool,
    mt_source: Option<(std::path::PathBuf, String)>,
    mt_failed: bool,
    /// Rectangle (points) of the 3D view inside the MediaTracker frame; the scene is drawn into it.
    mt_view: Option<Rect>,
}

fn egui_key(code: KeyCode) -> Option<egui::Key> {
    use egui::Key as K;
    Some(match code {
        KeyCode::Backspace => K::Backspace,
        KeyCode::Delete => K::Delete,
        KeyCode::ArrowLeft => K::ArrowLeft,
        KeyCode::ArrowRight => K::ArrowRight,
        KeyCode::ArrowUp => K::ArrowUp,
        KeyCode::ArrowDown => K::ArrowDown,
        KeyCode::Home => K::Home,
        KeyCode::End => K::End,
        KeyCode::Enter | KeyCode::NumpadEnter => K::Enter,
        KeyCode::Escape => K::Escape,
        KeyCode::Tab => K::Tab,
        KeyCode::KeyA => K::A,
        KeyCode::KeyC => K::C,
        KeyCode::KeyV => K::V,
        KeyCode::KeyX => K::X,
        _ => return None,
    })
}

/// The game's msgid for one of our placement refusals (unknown reasons stay as they are).
/// The game's text (msgid) for a refusal of ours; `None` for refusals the game shows no text for (ours were
/// English and invented, e.g. "no block selected").
pub(crate) fn original_reason(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "outside the map" => "The block is out of\nthe construction area",
        "cell taken" => "This block can't be placed here",
        "this block needs the ground" => "This block must be placed\non the ground",
        "no ground variant" => "This block must be placed\nin the air",
        "the track already has a start" => "You can only place one start line.",
        "out of stock" => "Out of stock!",
        "not on this terrain" => "The block can't be placed\non this terrain",
        _ => return None,
    })
}

pub(crate) fn short(name: &str) -> &str {
    name.strip_prefix("Stadium").filter(|s| !s.is_empty()).unwrap_or(name)
}

impl Overlay {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Overlay {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        Overlay {
            ctx,
            painter: Painter::new(device, queue, format),
            jobs: Vec::new(),
            events: Vec::new(),
            size_px: [1, 1],
            ppp: 1.0,
            mods: ModifiersState::empty(),
            pointer: None,
            panels: Vec::new(),
            start: std::time::Instant::now(),
            name_edit: String::new(),
            wants_keys: false,
            icons: Default::default(),
            tr: Catalog::default(),
            layout: None,
            view: ViewFlags::default(),
            orig: None,
            mt: None,
            objectives: None,
            paint_ui: None,
            dialog: None,
            race: Default::default(),
            save: None,
            painter_on: false,
            mt_source: None,
            mt_failed: false,
            mt_view: None,
        }
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        self.size_px = [w.max(1), h.max(1)];
        self.ppp = points(h);
    }

    fn mods(&self) -> egui::Modifiers {
        let m = self.mods;
        egui::Modifiers { alt: m.alt_key(), ctrl: m.control_key(), shift: m.shift_key(), mac_cmd: false, command: m.control_key() }
    }

    /// `true` if the pointer is over a panel (window events there are for the UI only).
    pub fn over_ui(&self) -> bool {
        self.pointer.is_some_and(|p| self.panels.iter().any(|r| r.contains(p)))
    }

    /// Feeds pointer events to egui; returns `true` if the event belongs to the UI.
    pub fn on_event(&mut self, ev: &WindowEvent) -> bool {
        match ev {
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                false
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = Pos2::new(position.x as f32 / self.ppp, position.y as f32 / self.ppp);
                self.pointer = Some(p);
                self.events.push(egui::Event::PointerMoved(p));
                false
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed && event.physical_key == PhysicalKey::Code(KeyCode::F1) {
                    self.view.dev = !self.view.dev;
                    return true;
                }
                if !self.wants_keys {
                    return false;
                }
                let pressed = event.state == ElementState::Pressed;
                if let PhysicalKey::Code(code) = event.physical_key
                    && let Some(key) = egui_key(crate::keys::shortcut(code, &event.logical_key, self.mods.control_key()))
                {
                    self.events.push(egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed,
                        repeat: event.repeat,
                        modifiers: self.mods(),
                    });
                }
                if pressed
                    && !self.mods.control_key()
                    && let Some(t) = event.text.as_deref().filter(|t| !t.chars().any(char::is_control))
                {
                    self.events.push(egui::Event::Text(t.to_string()));
                }
                true
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                self.events.push(egui::Event::PointerGone);
                false
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let b = match button {
                    MouseButton::Left => egui::PointerButton::Primary,
                    MouseButton::Right => egui::PointerButton::Secondary,
                    MouseButton::Middle => egui::PointerButton::Middle,
                    _ => return false,
                };
                let over = self.over_ui();
                if let Some(pos) = self.pointer {
                    self.events.push(egui::Event::PointerButton {
                        pos,
                        button: b,
                        pressed: *state == ElementState::Pressed,
                        modifiers: self.mods(),
                    });
                }
                over
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if !self.over_ui() {
                    return false;
                }
                let (unit, d) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (egui::MouseWheelUnit::Line, egui::vec2(*x, *y)),
                    MouseScrollDelta::PixelDelta(p) => {
                        (egui::MouseWheelUnit::Point, egui::vec2(p.x as f32, p.y as f32) / self.ppp)
                    }
                };
                self.events.push(egui::Event::MouseWheel {
                    unit,
                    delta: d,
                    modifiers: self.mods(),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                });
                true
            }
            _ => false,
        }
    }

    pub fn set_catalog(&mut self, tr: Catalog) {
        self.tr = tr;
    }

    /// Where the game's interface data comes from (packs folder and language).
    pub fn set_interface_source(&mut self, packs: std::path::PathBuf, lang: String) {
        self.mt_source = Some((packs, lang));
    }

    /// Scene viewport inside the window as `(aspect, [centre x, centre y, half width, half height])` in clip
    /// space, when the replay editor shows the scene inside the MediaTracker frame. The aspect is the one in the menus' 4:3
    /// space: the original stretches this view over the window with the frame (references 01, 10, 11: 1.337 at 16:9).
    pub fn scene_view(&self) -> Option<(f32, [f32; 4])> {
        let v = self.mt_view?;
        let s = Rect::from_min_size(Pos2::ZERO, egui::vec2(self.size_px[0] as f32 / self.ppp, self.size_px[1] as f32 / self.ppp));
        let (c, w, h) = (v.center(), s.width(), s.height());
        (v.width() > 8.0 && v.height() > 8.0).then(|| (v.width() / w / (v.height() / h) * (4.0 / 3.0), [c.x / w * 2.0 - 1.0, 1.0 - c.y / h * 2.0, v.width() / w, v.height() / h]))
    }

    /// Text of the open ask-string dialog (scripts); `false` when none is open.
    pub fn set_dialog_value(&mut self, v: &str) -> bool {
        self.dialog.as_mut().filter(|d| d.kind == crate::dialogs::Kind::Comments).map(|d| d.set_value(v)).is_some()
    }

    /// Name in the open save dialog (scripts); `false` when no dialog is open.
    pub fn set_save_name(&mut self, name: &str) -> bool {
        self.save.as_mut().map(|d| d.name = name.to_string()).is_some()
    }

    /// Escape in the race of Solo > Puzzle; whether the race menu is open now (`None`: no interface data).
    pub fn toggle_race_menu(&mut self) -> Option<bool> {
        self.ensure_interface();
        self.race.toggle_menu(self.orig.as_deref()?);
        Some(self.race.menu_open())
    }

    /// Centre of a control of the open race menu or result (window pixels), for scripted clicks.
    pub fn race_control_px(&self, id: &str) -> Option<[f32; 2]> {
        let s = Rect::from_min_size(Pos2::ZERO, egui::vec2(self.size_px[0] as f32 / self.ppp, self.size_px[1] as f32 / self.ppp));
        self.race.center_of(s, id).map(|p| [p.x * self.ppp, p.y * self.ppp])
    }

    /// Loads the game's interface frames (about a second) the first time one is needed.
    fn ensure_interface(&mut self) {
        if self.orig.is_some() || self.mt_failed {
            return;
        }
        let Some((packs, lang)) = &self.mt_source else { return };
        match crate::orig::OrigUi::load(packs, lang) {
            Ok(o) => {
                for w in &o.warnings {
                    eprintln!("interface: {w}");
                }
                self.orig = Some(Box::new(o));
            }
            Err(e) => {
                eprintln!("game interface not available, using plain panels: {e}");
                self.mt_failed = true;
            }
        }
    }

    /// Scripts: window pixel of the centre of a MediaTracker control.
    pub fn mt_center(&self, id: &str) -> Option<[f32; 2]> {
        let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(self.size_px[0] as f32 / self.ppp, self.size_px[1] as f32 / self.ppp));
        let p = if let Some(d) = self.save.as_ref() {
            d.center_of(screen, id)?
        } else if let Some(d) = self.dialog.as_ref() {
            d.center_of(screen, id)?
        } else if self.painter_on {
            self.paint_ui.as_ref()?.center_of(screen, id)?
        } else {
            match self.objectives.as_ref().filter(|_| self.view.objectives) {
                Some(o) => o.center_of(screen, id)?,
                None => self.mt.as_ref()?.center_of(&crate::orig::Map::stretched(screen), id)?,
            }
        };
        Some([p.x * self.ppp, p.y * self.ppp])
    }

    /// Scripts: window pixel of a point of the painter's skin view given as fractions of the texture.
    pub fn painter_point(&self, f: [f32; 2]) -> Option<[f32; 2]> {
        let r = self.paint_ui.as_ref()?.view_rect()?;
        Some([(r.left() + r.width() * f[0]) * self.ppp, (r.top() + r.height() * f[1]) * self.ppp])
    }

    /// The replay editor can put a question to the player.
    pub(crate) fn mt_asks(&self) -> bool {
        self.mt.is_some() && self.orig.is_some()
    }

    /// Scripts: types `text` into the focused text box (replacing its content) and presses Enter.
    pub fn type_text(&mut self, text: &str) {
        let key = |key, pressed, modifiers| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        self.events.push(key(egui::Key::A, true, ctrl));
        self.events.push(key(egui::Key::A, false, ctrl));
        self.events.push(egui::Event::Text(text.to_string()));
        self.events.push(key(egui::Key::Enter, true, egui::Modifiers::NONE));
        self.events.push(key(egui::Key::Enter, false, egui::Modifiers::NONE));
    }

    /// Scripts: sets an entry of the MediaTracker inspector like typing it.
    pub fn mt_set(&mut self, rm: &mut crate::replay::ReplayMode, id: &str, text: &str) -> bool {
        if id == "EntryFileName"
            && let (Some(m), Some(o)) = (self.mt.as_mut(), self.orig.as_ref())
        {
            return m.name_file(o, text);
        }
        match self.mt.as_mut() {
            Some(m) => {
                m.commit(rm, id, text);
                true
            }
            None => false,
        }
    }

    pub fn mt_pick_block(&mut self, i: usize) {
        if let Some(m) = self.mt.as_mut() {
            m.pick_block(i);
        }
    }

    pub fn set_layout(&mut self, layout: Option<BarLayout>) {
        self.layout = layout;
    }

    pub fn has_icon(&self, name: &str) -> bool {
        self.icons.contains_key(name)
    }

    pub fn set_icons(&mut self, icons: Vec<(String, crate::icons::Icon)>) {
        for (name, i) in icons {
            let img = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
            let tex = self.ctx.load_texture(format!("icon-{name}"), img, egui::TextureOptions::LINEAR);
            self.icons.insert(name, tex);
        }
    }

    pub fn frame(
        &mut self,
        st: &EditorState,
        hud: &HudInfo,
        replay: Option<&mut crate::replay::ReplayMode>,
        mut paint: Option<&mut crate::painter::PainterMode>,
        mut placing: Option<&mut crate::placing::Placing>,
        mut pieces: Option<&mut crate::pieces::OwnBlocks>,
    ) -> Vec<UiAction> {
        let ppp = self.ppp;
        self.ctx.set_pixels_per_point(ppp);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(self.size_px[0] as f32 / ppp, self.size_px[1] as f32 / ppp),
            )),
            time: Some(self.start.elapsed().as_secs_f64()),
            max_texture_side: Some(8192),
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        self.painter_on = paint.is_some();
        // Always: the editor's info texts are drawn in the menus' font (about a second, once).
        self.ensure_interface();
        let mut actions = Vec::new();
        let mut panels = Vec::new();
        let mut name = std::mem::take(&mut self.name_edit);
        let mut replay = replay;
        let labels: Vec<_> = hud.labels.iter().map(|([x, y], t)| (Pos2::new(x / ppp, y / ppp), t.clone())).collect();
        // Of the added panels and notices.
        let mut mine = Vec::new();
        let mut full = self.ctx.run_ui(raw, |ui| {
            if let Some(pm) = paint.as_deref_mut() {
                if self.paint_ui.is_none()
                    && let Some(orig) = self.orig.as_mut()
                {
                    self.paint_ui = crate::painter::PainterUi::load(orig).map(Box::new);
                }
                match (self.paint_ui.as_mut(), self.orig.as_mut()) {
                    (Some(p), Some(orig)) => {
                        if p.ui(orig, ui, pm, &self.tr, &mut panels) {
                            actions.push(UiAction::TogglePainter);
                        }
                    }
                    _ => {
                        ui.label("painter interface not available");
                        if ui.button("Back").clicked() {
                            actions.push(UiAction::TogglePainter);
                        }
                    }
                }
            } else if let Some(rm) = replay.as_deref_mut() {
                if self.mt.is_none()
                    && let Some(orig) = self.orig.as_mut()
                {
                    match crate::mt::MtScreen::load(orig) {
                        Ok(m) => self.mt = Some(Box::new(m)),
                        Err(e) => eprintln!("MediaTracker interface not available, using the plain panels: {e}"),
                    }
                }
                match (self.mt.as_mut(), self.orig.as_mut()) {
                    (m, orig) if rm.filming.is_some() => {
                        ui.painter().rect_filled(ui.max_rect(), 0.0, Color32::BLACK);
                        if let (Some(m), Some(orig)) = (m, orig) {
                            m.wait_ui(orig, ui, rm, &mut panels);
                        }
                    }
                    // Preview: the scene fills the window, no interface.
                    _ if rm.fullscreen => {
                        self.mt_view = None;
                        crate::replay::paint_overlays(ui, rm, ui.max_rect());
                    }
                    (Some(m), Some(orig)) => m.ui(orig, ui, rm, &mut self.mt_view, &mut panels),
                    _ => crate::replay::ui(ui, rm, &mut panels),
                }
            } else if let Some(d) = hud.drive.as_ref() {
                if let Some(p) = placing.as_deref() {
                    // Egui may lay out twice; only the last pass counts.
                    mine.clear();
                    let mut kit = crate::panel::Kit { orig: None, tr: &self.tr };
                    notices(ui, Some(p), None, &mut kit, &mut mine, &mut panels);
                }
                if let Some(orig) = self.orig.as_mut() {
                    match self.race.ui(orig, ui, d, &mut panels) {
                        crate::racehud::Outcome::None => {}
                        crate::racehud::Outcome::Resume => actions.push(UiAction::ResumeDrive),
                        crate::racehud::Outcome::Retry => actions.push(UiAction::RetryDrive),
                        crate::racehud::Outcome::BackToEditor => actions.push(UiAction::BackToEditor),
                        crate::racehud::Outcome::Leave => actions.extend([UiAction::BackToEditor, UiAction::Quit]),
                    }
                }
            } else {
                // The objectives dialog of the game replaces our plain window once the interface data is loaded.
                let dialog = self.view.objectives && self.orig.is_some();
                if dialog {
                    self.view.objectives = false;
                }
                editor_ui(ui, st, hud, &mut self.view, &self.icons, self.layout.as_ref(), &self.tr, &mut name, &mut actions, &mut panels, self.orig.as_deref_mut(), placing.as_deref(), pieces.as_deref());
                mine.clear();
                let mut kit = crate::panel::Kit { orig: None, tr: &self.tr };
                if let Some(own) = &hud.own {
                    let pill = pill_rect(ui.max_rect());
                    crate::toolbox::ui(ui, st, hud, own, &mut self.view, placing.as_deref_mut(), pieces.as_deref_mut(), &mut kit, pill, &labels, &mut mine, &mut panels);
                }
                notices(ui, placing.as_deref(), pieces.as_deref(), &mut kit, &mut mine, &mut panels);
                if !self.view.save_as {
                    self.save = None;
                } else if let Some(orig) = self.orig.as_mut() {
                    if self.save.is_none() {
                        let files = crate::savedlg::track_files(crate::state::tracks_dir().as_deref());
                        self.save = crate::savedlg::SaveDialog::open(orig, &crate::state::display_name(&st.map.challenge.name), files).map(Box::new);
                    }
                    let other = |n: &str| st.would_replace(&crate::state::tracks_dir()?, n);
                    match self.save.as_mut().map(|d| d.ui(orig, ui, &mut panels)) {
                        Some(crate::savedlg::Outcome::Open) => {}
                        Some(crate::savedlg::Outcome::Save(n))
                            if other(&n).is_some_and(|file| self.save.as_mut().is_some_and(|d| d.ask(orig, &file))) => {}
                        Some(crate::savedlg::Outcome::Save(n) | crate::savedlg::Outcome::Replace(n)) => {
                            actions.push(UiAction::SaveNamed(n));
                            self.view.save_as = false;
                        }
                        _ => self.view.save_as = false,
                    }
                }
                if let Some(kind) = self.view.dialog {
                    if self.dialog.as_ref().is_none_or(|d| d.kind != kind) {
                        self.dialog = self.orig.as_ref().and_then(|o| crate::dialogs::Dialog::open(o, kind, hud.helpers, &st.map.challenge)).map(Box::new);
                        if let Some(d) = self.dialog.as_mut().filter(|d| d.kind == crate::dialogs::Kind::Comments) {
                            d.set_value(&st.map.challenge.comments);
                        }
                        if self.dialog.is_none() {
                            self.view.dialog = None;
                        }
                    }
                    if let (Some(d), Some(orig)) = (self.dialog.as_mut(), self.orig.as_mut()) {
                        use crate::dialogs::{Kind, Outcome};
                        d.set_progress(self.view.shadows_progress);
                        match d.ui(orig, ui, &mut panels) {
                            Outcome::ComputeShadows => {
                                actions.push(UiAction::ComputeShadows);
                                self.view.dialog = Some(Kind::Wait);
                            }
                            Outcome::AbortShadows => {
                                actions.push(UiAction::AbortShadows);
                                self.view.dialog = None;
                            }
                            Outcome::None => {}
                            Outcome::Close => self.view.dialog = None,
                            Outcome::Open(k) => self.view.dialog = Some(k),
                            Outcome::CommentsOk => {
                                if let Some(d) = self.dialog.as_ref() {
                                    actions.push(UiAction::SetComments(d.value().to_string()));
                                }
                                self.view.dialog = None;
                            }
                            Outcome::MusicChosen => {
                                if let Some(d) = self.dialog.as_ref() {
                                    actions.push(UiAction::SetMusic(d.music().map(String::from)));
                                }
                                self.view.dialog = None;
                            }
                            Outcome::EraseAll => {
                                actions.push(UiAction::EraseAll);
                                self.view.dialog = None;
                            }
                            Outcome::ToggleHelpers => {
                                actions.push(UiAction::ToggleHelpers);
                                self.dialog = None;
                            }
                            Outcome::KeepAndQuit => {
                                // Another track of that name is there: the save dialog asks for a new one.
                                let other = crate::state::tracks_dir().and_then(|d| st.would_replace(&d, &st.map.challenge.name));
                                if other.is_some() {
                                    self.view.save_as = true;
                                } else {
                                    actions.push(UiAction::QuitKeep);
                                }
                                self.view.dialog = None;
                            }
                            Outcome::DiscardAndQuit => {
                                actions.push(UiAction::QuitDiscard);
                                self.view.dialog = None;
                            }
                        }
                        let _ = Kind::Menu;
                    }
                } else {
                    self.dialog = None;
                }
                if dialog {
                    // The toolbar button toggles the flag: set means it was clicked, so the dialog closes.
                    self.view.objectives = !self.view.objectives;
                    if self.view.objectives
                        && let Some(orig) = self.orig.as_mut()
                    {
                        if self.objectives.is_none() {
                            self.objectives = crate::objectives::Objectives::load(orig).map(Box::new);
                        }
                        if let Some(o) = self.objectives.as_mut() {
                            self.view.objectives = o.ui(orig, ui, st, &mut actions, &mut panels);
                        }
                    }
                }
            }
        });
        actions.extend(mine);
        self.name_edit = name;
        self.wants_keys = self.ctx.egui_wants_keyboard_input() || replay.is_some_and(|r| r.takes_keys);
        self.panels = panels;
        self.painter.apply_textures(&full.textures_delta);
        // Debug builds of egui ask for it.
        full.textures_delta.clear();
        self.jobs = self.ctx.tessellate(full.shapes, full.pixels_per_point);
        actions
    }

    pub fn render(&mut self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        self.painter.prepare(&self.jobs, self.size_px, self.ppp);
        draw_over(&self.painter, enc, view);
    }
}

/// Pixels per point in a picture of this height.
pub(crate) fn points(height: u32) -> f32 {
    (height as f32 / 1080.0).clamp(0.8, 2.0)
}

/// What `painter` has prepared, over the picture.
pub(crate) fn draw_over(painter: &Painter, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("editor-ui"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    painter.render(&mut pass);
}

/// What the player is told about objects and own blocks, one below the other.
fn notices(
    ui: &mut egui::Ui,
    placing: Option<&crate::placing::Placing>,
    pieces: Option<&crate::pieces::OwnBlocks>,
    kit: &mut crate::panel::Kit,
    out: &mut Vec<UiAction>,
    panels: &mut Vec<Rect>,
) {
    let (mut objects, mut own) = (Vec::new(), Vec::new());
    let before = panels.len();
    if let Some(p) = placing {
        crate::placing_ui::notice(ui, p, kit, &mut objects, panels);
    }
    let above = panels.get(before).copied();
    if let Some(o) = pieces {
        crate::pieces_ui::notice(ui, o, kit, above, &mut own, panels);
    }
    out.extend(objects.into_iter().map(UiAction::Objects));
    out.extend(own.into_iter().map(UiAction::Own));
}

/// Picture on the folder of the own blocks.
pub(crate) const OWN_FOLDER: &str = "own:folder";

type Icons = std::collections::HashMap<String, egui::TextureHandle>;

/// Flat colours used when the original bar textures are missing.
const BAR: Color32 = Color32::from_rgb(88, 90, 92);
const BAR_EDGE: Color32 = Color32::from_rgb(150, 152, 154);
const INSET: Color32 = Color32::from_rgb(184, 186, 186);
const INK: Color32 = Color32::from_rgb(18, 18, 18);
const FOLDER: Color32 = Color32::from_rgb(250, 228, 0);

/// `EditorBackground` (2048x512): the pill sits top left, the bar below it. Control positions come
/// from the game's own layout (`barlayout`).
mod bg {
    pub const W: f32 = 2048.0;
    pub const H: f32 = 512.0;
    pub const PILL: [f32; 4] = [0.0, 0.0, 262.0, 94.0];
    pub const BAR: [f32; 4] = [0.0, 94.0, 2048.0, 512.0];
}

/// Window rectangle of the whole `EditorBackground` image. The original lays it out in a 2048x1536 (4:3) space
/// stretched over the window: full width, bottom edge on the window's, a third of the window high. Measured on the
/// reference shots at 1080x607 and 2554x1371 (`Bloc1Directory` and the pill top land within 3 px of that rule).
fn bar_image_rect(screen: Rect) -> Rect {
    let h = screen.height() * bg::H / (bg::W * 0.75);
    Rect::from_min_max(Pos2::new(screen.left(), screen.bottom() - h), screen.right_bottom())
}

/// The small bar with leave, save and help.
fn pill_rect(screen: Rect) -> Rect {
    let image = bar_image_rect(screen);
    let (sx, sy) = (image.width() / bg::W, image.height() / bg::H);
    let [x0, y0, x1, y1] = bg::PILL;
    Rect::from_min_max(image.min + egui::vec2(x0 * sx, y0 * sy), image.min + egui::vec2(x1 * sx, y1 * sy))
}

/// Maps pixel rectangles of the background image onto the screen rectangle `to` showing `from`.
struct BgMap {
    from: [f32; 4],
    to: Rect,
}

impl BgMap {
    fn pos(&self, x: f32, y: f32) -> Pos2 {
        let [x0, y0, x1, y1] = self.from;
        Pos2::new(
            self.to.left() + (x - x0) / (x1 - x0) * self.to.width(),
            self.to.top() + (y - y0) / (y1 - y0) * self.to.height(),
        )
    }
    fn rect(&self, r: [f32; 4]) -> Rect {
        Rect::from_min_max(self.pos(r[0], r[1]), self.pos(r[2], r[3]))
    }
    fn uv(&self) -> Rect {
        let [x0, y0, x1, y1] = self.from;
        Rect::from_min_max(Pos2::new(x0 / bg::W, y0 / bg::H), Pos2::new(x1 / bg::W, y1 / bg::H))
    }
}

/// Paints the part `map.from` of the background image, or a flat panel without it.
fn paint_bg(ui: &egui::Ui, icons: &Icons, map: &BgMap, radius: f32) {
    match icons.get("ed:bg") {
        Some(t) => {
            ui.painter().image(t.id(), map.to, map.uv(), Color32::WHITE);
        }
        None => {
            ui.painter().rect(map.to, radius, BAR, egui::Stroke::new(2.0, BAR_EDGE), egui::StrokeKind::Inside);
        }
    }
}

/// Camera pad (arrows around the camera icon), shown with the camera mode button.
fn camera_pad(ui: &mut egui::Ui, at: Pos2, icons: &Icons, out: &mut Vec<UiAction>, panels: &mut Vec<Rect>) {
    let step = 0.3;
    let r = egui::Area::new(egui::Id::unique("camera-pad"))
        .fade_in(false)
        .constrain(false)
        .fixed_pos(at)
        .show(ui.ctx(), |ui| {
            egui::Frame::new().fill(BAR).corner_radius(8.0).stroke(egui::Stroke::new(2.0, BAR_EDGE)).inner_margin(6.0).show(ui, |ui| {
                let img = |n: &str| icons.get(&format!("ui:{n}")).map(|t| egui::Image::new((t.id(), egui::vec2(30.0, 30.0))));
                let mut pad = |ui: &mut egui::Ui, n: &str, text: &str, a: UiAction| {
                    let b = match img(n) {
                        Some(i) => egui::Button::image(i),
                        None => egui::Button::new(text),
                    };
                    if ui.add(b.frame(false)).on_hover_text("camera").clicked() {
                        out.push(a);
                    }
                };
                egui::Grid::new("pad").spacing([2.0, 2.0]).show(ui, |ui| {
                    ui.label("");
                    pad(ui, "Up", "^", UiAction::Orbit(0.0, step));
                    ui.label("");
                    ui.end_row();
                    pad(ui, "Left", "<", UiAction::Orbit(-step, 0.0));
                    match img("Camera") {
                        Some(i) => {
                            ui.add(i);
                        }
                        None => {
                            ui.label("cam");
                        }
                    }
                    pad(ui, "Right", ">", UiAction::Orbit(step, 0.0));
                    ui.end_row();
                    ui.label("");
                    pad(ui, "Down", "v", UiAction::Orbit(0.0, -step));
                    ui.label("");
                    ui.end_row();
                });
            });
        });
    panels.push(r.response.rect);
}

/// Quads of the game's bar layout (`barlayout`) in pixels of the background image.
#[derive(Clone, Copy)]
struct Lay<'a>(&'a BarLayout);

impl Lay<'_> {
    fn px(&self, name: &str) -> Option<[f32; 4]> {
        self.0.image_rect(self.0.get(name)?, [bg::W, bg::H])
    }
    /// Texture rectangle of the quad on its sheet (egui's v grows downward, the file's upward).
    fn uv(&self, name: &str) -> Option<Rect> {
        let q = self.0.get(name)?;
        Some(Rect::from_min_max(Pos2::new(q.uv[0], 1.0 - q.uv[3]), Pos2::new(q.uv[2], 1.0 - q.uv[1])))
    }
}

/// Draws the sheet region of quad `name` into `rect`; `variant` is `""`, `":on"`, `":hover"` or `":grey"`.
fn paint_quad(ui: &egui::Ui, icons: &Icons, lay: Lay, name: &str, rect: Rect, variant: &str) -> bool {
    let (Some(uv), Some(tex)) = (lay.uv(name), icons.get(&format!("ed:sheet{variant}")).or_else(|| icons.get("ed:sheet"))) else {
        return false;
    };
    ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
    true
}

/// A button of the bar: the quad `name` of the game's layout, drawn from the sheet of its state.
struct Tool<'a> {
    name: &'a str,
    /// Stands in for the icon when the sheets are missing.
    text: &'a str,
    hint: String,
    enabled: bool,
    selected: bool,
}

fn tool<'a>(name: &'a str, text: &'a str, hint: String, enabled: bool, selected: bool) -> Tool<'a> {
    Tool { name, text, hint, enabled, selected }
}

fn quad_tool(ui: &mut egui::Ui, map: &BgMap, lay: Lay, icons: &Icons, t: Tool) -> egui::Response {
    let Some(px) = lay.px(t.name) else { return ui.interact(Rect::NOTHING, egui::Id::unique(("tool", t.name)), egui::Sense::hover()) };
    let rect = map.rect(px);
    let hit = Rect::from_center_size(rect.center(), rect.size().max(egui::vec2(26.0, 26.0)));
    let r = ui.interact(hit, egui::Id::unique(("tool", t.name)), if t.enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let variant = if !t.enabled {
        ":grey"
    } else if t.selected {
        ":on"
    } else if r.hovered() {
        ":hover"
    } else {
        ""
    };
    if !paint_quad(ui, icons, lay, t.name, rect, variant) {
        let c = if !t.enabled { Color32::from_gray(120) } else if t.selected { FOLDER } else { Color32::from_gray(225) };
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, t.text, egui::FontId::proportional(rect.height() * 0.35), c);
    }
    r.on_hover_text(t.hint)
}

/// Author shown in the track info: the login of the track's author (for a new track the profile name).
pub(crate) fn author_of(st: &EditorState) -> String {
    let a = st.map.challenge.author.as_ref().map(|a| a.login.clone()).filter(|l| !l.is_empty());
    crate::state::display_name(&a.unwrap_or_else(|| tmf_editor::ids::collection_name(&st.map.challenge.ident.author)))
}

/// Track info like the original `FrameInfos` (its icons are part of the background image): name
/// (editable), author, author time ("???" until a test drive validates the track) and price.
#[allow(clippy::too_many_arguments)]
fn info_box(ui: &mut egui::Ui, map: &BgMap, lay: Lay, st: &EditorState, icons: &Icons, name: &mut String, out: &mut Vec<UiAction>, mut orig: Option<&mut crate::orig::OrigUi>) {
    let flat = !icons.contains_key("ed:bg");
    let row = |n: &str| lay.px(n).map(|p| map.rect(p));
    let (Some(r_name), Some(r_time), Some(r_cost)) = (row("OverlayChallengeName"), row("OverlayBestTime"), row("OverlayCost")) else { return };
    if flat && let Some(r_author) = row("OverlayAuthorName") {
        ui.painter().rect_filled(r_name.union(r_cost).union(r_author).expand(6.0), 8.0, INSET);
    }
    // Menu font, measured on the original (002658, 1371 px high): digits 29 px high = 1.06 row heights, "???" 0.71
    // as wide as the font's page aspect gives, pure black, starting at the row's left edge. egui's font keeps its
    // earlier size and inset.
    let menu = orig.is_some();
    let size = if menu { r_name.height() * 1.06 } else { (r_name.height() * 0.62).clamp(11.0, 26.0) };
    let pad = if menu { 0.0 } else { size * 0.35 };
    let text_rect = |r: Rect| Rect::from_min_max(r.min + egui::vec2(pad, 0.0), r.max);
    // Texts in the menus' font (egui's font differed from the original); the name
    // field shows egui's text only while it is being edited.
    let mut text = |ui: &egui::Ui, s: &str, at: Pos2| {
        if orig.as_deref_mut().and_then(|o| o.text(ui.painter(), s, at, size, 0.71, Color32::BLACK, false)).is_none() {
            ui.painter().text(at, egui::Align2::LEFT_CENTER, s, egui::FontId::proportional(size), INK);
        }
    };
    let name_id = egui::Id::unique("editor-name");
    let editing = ui.memory(|m| m.has_focus(name_id));
    let edit = ui.put(
        text_rect(r_name),
        egui::TextEdit::singleline(name).id(name_id).frame(egui::Frame::NONE).font(egui::FontId::proportional(size)).text_color(if editing { INK } else { Color32::TRANSPARENT }),
    );
    if !editing {
        text(ui, name, text_rect(r_name).left_center());
    }
    if edit.lost_focus() && !name.trim().is_empty() && name.trim() != st.map.challenge.name {
        out.push(UiAction::Rename(name.trim().to_string()));
    } else if !edit.has_focus() && *name != st.map.challenge.name {
        name.clone_from(&st.map.challenge.name);
    }
    let p = &st.map.challenge.parameters;
    // The puzzle editor keeps the puzzle's author time while blocks are placed (reference captures at 14/20 and
    // 0/20 pieces left still show 0:07.07 on PuzzleA1).
    let validated = (st.is_validated() || st.puzzle.is_some()) && p.author_time > 0;
    let t = text_rect(r_time);
    let time = if validated { format_time(p.author_time as u64) } else { "???".into() };
    text(ui, &time, t.left_center());
    // No hover texts here: the original has tooltips on buttons only.
    let t = text_rect(r_cost);
    let cost = st.map.challenge.info.cost;
    let cost = if cost > 0 { cost.to_string() } else { "-".into() };
    text(ui, &cost, t.left_center());
    if let Some(r_author) = row("OverlayAuthorName") {
        text(ui, &author_of(st), text_rect(r_author).left_center());
    }
}

/// One slot of the block strip: the folder cell of the sheet with the icon of its first block, or
/// a block icon on its frame; the slot number sits where the game's `Bloc<n>ShortCut` quad is.
struct Slot {
    rect: Rect,
    number: Rect,
    shared: bool,
}

#[allow(clippy::too_many_arguments)]
fn folder_tile(ui: &mut egui::Ui, s: &Slot, lay: Lay, n: usize, icons: &Icons, icon: Option<&egui::TextureHandle>, label: &str, named: bool) -> egui::Response {
    let r = ui.interact(s.rect, egui::Id::unique(("slot", n)), egui::Sense::click());
    let size = s.rect.size();
    if !paint_quad(ui, icons, lay, "Bloc1Directory", s.rect, if r.hovered() { ":hover" } else { "" }) {
        let p = ui.painter();
        let edge = egui::Stroke::new(1.5, Color32::from_rgb(120, 100, 0));
        let tab = Rect::from_min_size(s.rect.min + egui::vec2(size.x * 0.08, 0.0), egui::vec2(size.x * 0.55, size.y * 0.12));
        p.rect(tab, 3.0, FOLDER, edge, egui::StrokeKind::Inside);
        p.rect(Rect::from_min_max(s.rect.min + egui::vec2(0.0, size.y * 0.08), s.rect.max), 3.0, FOLDER, edge, egui::StrokeKind::Inside);
    }
    // The folder drawing fills the cell from about 4 % to 98 % across and 18 % to 98 % down.
    let body = Rect::from_min_max(s.rect.min + egui::vec2(size.x * 0.06, size.y * 0.2), s.rect.max - egui::vec2(size.x * 0.04, size.y * 0.04));
    let line = if named { body.height() * 0.24 } else { 0.0 };
    let above = body.with_max_y(body.bottom() - line);
    if let Some(t) = icon {
        let side = above.height().min(above.width()) * 0.95;
        let ir = Rect::from_center_size(above.center(), egui::vec2(side, side));
        egui::Image::new((t.id(), ir.size())).paint_at(ui, ir);
    }
    if named {
        let at = |size: f32| ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(size), INK);
        let full = line * 0.95;
        let shown = at(full * ((body.width() - 4.0) / at(full).size().x).min(1.0));
        ui.painter().galley(egui::pos2(body.center().x - shown.size().x * 0.5, body.bottom() - (line + shown.size().y) * 0.5), shown, INK);
    }
    number_label(ui, s, n);
    r.on_hover_text(label)
}

fn number_label(ui: &egui::Ui, s: &Slot, n: usize) {
    // Tiles that share the nine slots: no key picks the ones past the tenth.
    if n > 9 && s.shared {
        return;
    }
    let key = if n == 9 && s.shared { 0 } else { n % 9 + 1 };
    ui.painter().text(s.number.left_top(), egui::Align2::LEFT_TOP, key.to_string(), egui::FontId::proportional(s.rect.height() * 0.24), INK);
}

fn block_tile(ui: &mut egui::Ui, s: &Slot, n: usize, icons: &Icons, icon: Option<&egui::TextureHandle>, label: &str, selected: bool) -> egui::Response {
    let r = ui.interact(s.rect, egui::Id::unique(("slot", n)), egui::Sense::click());
    let frame = if selected {
        icons.get("ed:BlocSel")
    } else if r.hovered() {
        icons.get("ed:BlocSelHover")
    } else {
        None
    };
    match frame {
        Some(t) => {
            ui.painter().image(t.id(), s.rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        None if selected || r.hovered() => {
            let c = if selected { FOLDER } else { Color32::from_gray(235) };
            ui.painter().rect_stroke(s.rect, 4.0, egui::Stroke::new(if selected { 3.0 } else { 1.5 }, c), egui::StrokeKind::Inside);
        }
        None => {}
    }
    match icon {
        Some(t) => egui::Image::new((t.id(), s.rect.size() * 0.92)).paint_at(ui, Rect::from_center_size(s.rect.center(), s.rect.size() * 0.92)),
        None => {
            ui.painter().text(s.rect.center(), egui::Align2::CENTER_CENTER, short(label), egui::FontId::proportional(11.0), INK);
        }
    }
    number_label(ui, s, n);
    r.on_hover_text(label)
}

/// The block strip: categories, then folders and blocks, in the nine slots of the game's layout
/// (`Bloc1Directory` ... `Bloc9Directory`); more than nine tiles scroll sideways.
///
/// Added to the original's pages: the objects of the add-ons as one more folder at the end, opened like the others.
#[allow(clippy::too_many_arguments)]
/// The game's own picture for a block of the game.
fn own_icon<'a>(icons: &'a Icons, e: &crate::pieces::Entry) -> Option<&'a egui::TextureHandle> {
    let game = e.ready.file.block().and_then(|b| icons.get(&b.name));
    game.or_else(|| icons.get(&e.key()))
}

fn strip(ui: &mut egui::Ui, map: &BgMap, lay: Lay, st: &EditorState, icons: &Icons, out: &mut Vec<UiAction>, tr: &Catalog, objects: Option<&crate::placing::Placing>, models: Option<&crate::pieces::OwnBlocks>) {
    let row = |n: &str| lay.px(n).map(|p| map.rect(p));
    let (Some(d1), Some(d2), Some(d9), Some(sc)) = (row("Bloc1Directory"), row("Bloc2Directory"), row("Bloc9Directory"), row("Bloc1ShortCut")) else {
        return;
    };
    if !icons.contains_key("ed:bg") && let Some(tips) = row("OverlayToolTips") {
        ui.painter().rect_filled(Rect::from_min_max(d1.min, egui::pos2(d9.right(), d1.bottom())).expand(4.0).union(tips.shrink(30.0)), 6.0, INSET);
    }
    let t = &st.toolbar;
    let inside = objects.filter(|p| p.open);
    let tools = inside.map_or(Vec::new(), crate::placing::Placing::bar);
    let own = models.filter(|o| o.open && o.listed);
    let entries = if inside.is_some() || own.is_some() { Vec::new() } else { t.entries() };
    let folder = objects.filter(|p| !p.open && t.depth == 0 && own.is_none());
    let more = models.filter(|_| own.is_none() && t.depth == 0 && inside.is_none());
    let tiles = entries.len() + tools.len() + own.map_or(0, |o| o.tiles()) + usize::from(folder.is_some()) + usize::from(more.is_some());
    // Our folders are in sight at once: more than nine share the nine slots.
    let small = if folder.is_some() || more.is_some() || inside.is_some() { 9.0 / tiles.max(9) as f32 } else { 1.0 };
    let step = (d2.left() - d1.left()) * small;
    let area = Rect::from_min_max(d1.min, egui::pos2(d9.right(), d1.bottom() + 2.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        egui::ScrollArea::horizontal().id_salt("strip").auto_shrink([false, false]).show(ui, |ui| {
            let (content, _) = ui.allocate_exact_size(egui::vec2(step * tiles.max(9) as f32, d1.height()), egui::Sense::hover());
            let slot = |n: usize| {
                let rect = Rect::from_min_size(content.min + egui::vec2(step * n as f32, d1.height() * (1.0 - small) * 0.5), d1.size() * small);
                Slot { rect, number: Rect::from_min_size(rect.min + (sc.min - d1.min), sc.size()), shared: small < 1.0 }
            };
            if let Some(p) = folder {
                let first = p.tools.tiles().first().and_then(|o| icons.get(&crate::object_icons::key(*o)));
                if folder_tile(ui, &slot(entries.len()), lay, entries.len(), icons, first, tr.tr("|Place|Objects"), true).clicked() {
                    out.push(UiAction::Objects(crate::placing::Act::Open(true)));
                }
            }
            if more.is_some() {
                let (n, first) = (entries.len() + usize::from(folder.is_some()), icons.get(OWN_FOLDER));
                if folder_tile(ui, &slot(n), lay, n, icons, first, tr.tr("|Model|Own models"), true).clicked() {
                    out.push(UiAction::Own(crate::pieces::Act::List(true)));
                }
            }
            if let Some(o) = own.filter(|o| o.cubes.open) {
                for (n, (i, c)) in o.cubes.shown().enumerate() {
                    if block_tile(ui, &slot(n), n, icons, icons.get(&c.key), &c.name, o.held == Some(c.id(o.cubes.half))).clicked() {
                        out.push(UiAction::Own(crate::pieces::Act::Cube(i)));
                    }
                }
            } else if let Some(o) = own {
                use crate::pieces::{Act, OwnTile};
                for (n, tile) in o.bar().into_iter().enumerate() {
                    let (r, act) = match tile {
                        OwnTile::Cubes => (folder_tile(ui, &slot(n), lay, n, icons, icons.get(crate::cubes::FOLDER_ICON), tr.tr("|Cube|Minecraft blocks"), true), Act::Cubes(true)),
                        OwnTile::Folder(dir) => {
                            let first = o.first_in(&dir).and_then(|e| own_icon(icons, e));
                            (folder_tile(ui, &slot(n), lay, n, icons, first, &dir, true), Act::Enter(n))
                        }
                        OwnTile::Model(i) => {
                            let e = &o.entries[i];
                            (block_tile(ui, &slot(n), n, icons, own_icon(icons, e), &e.name[o.inside.len()..], o.held == Some(e.id())), Act::Pick(e.id()))
                        }
                    };
                    if r.clicked() {
                        out.push(UiAction::Own(act));
                    }
                }
            }
            if let Some(p) = inside {
                for (n, o) in tools.into_iter().enumerate() {
                    let show = |t: tmf_place::Text| t.show(&|id| tr.tr(id).to_string());
                    let o = match o {
                        crate::placing::BarTile::Tile(o) => o,
                        crate::placing::BarTile::Folder(g) => {
                            let first = p.tools.tiles_of(g).first().and_then(|o| icons.get(&crate::object_icons::key(*o)));
                            if folder_tile(ui, &slot(n), lay, n, icons, first, tr.tr(g.name()), true).clicked() {
                                out.push(UiAction::Objects(crate::placing::Act::Group(g)));
                            }
                            continue;
                        }
                    };
                    let (name, hint) = (show(o.name()), show(o.tool.hint()));
                    if block_tile(ui, &slot(n), n, icons, icons.get(&crate::object_icons::key(o)), &name, p.tile() == o).on_hover_text(hint).clicked() {
                        out.push(UiAction::Objects(p.pick(o)));
                    }
                }
            }
            for (n, e) in entries.into_iter().enumerate() {
                let s = slot(n);
                let r = match e {
                    crate::state::Entry::Category(i) => {
                        let c = &t.categories[i];
                        let first = c.folders.iter().find_map(|f| f.blocks.first());
                        folder_tile(ui, &s, lay, n, icons, first.and_then(|b| icons.get(b)), &c.name, false)
                    }
                    crate::state::Entry::Folder(i) => {
                        let f = &t.categories[t.category].folders[i];
                        folder_tile(ui, &s, lay, n, icons, f.blocks.first().and_then(|b| icons.get(b)), f.path.trim_end_matches('/'), false)
                    }
                    crate::state::Entry::Block(f, b) => {
                        let name = &t.categories[t.category].folders[f].blocks[b];
                        let sel = !st.erase && t.folder == f && t.block == Some(b);
                        block_tile(ui, &s, n, icons, icons.get(name), name, sel)
                    }
                };
                if r.clicked() {
                    out.push(UiAction::Entry(e));
                }
            }
        });
    });
}

/// The puzzle strip: one block of the stock per slot, the slot number at `Bloc<n>ShortCut` and "remaining/total" at
/// `Bloc<n>Amount` (analysis of the original executable writes `available "/" max` in puzzle mode;
/// reference 164836: "20/20" at the slot's bottom right).
fn puzzle_strip(ui: &mut egui::Ui, map: &BgMap, lay: Lay, st: &EditorState, icons: &Icons, out: &mut Vec<UiAction>, orig: Option<&mut crate::orig::OrigUi>) {
    let row = |n: &str| lay.px(n).map(|p| map.rect(p));
    let (Some(d1), Some(d2), Some(sc)) = (row("Bloc1Directory"), row("Bloc2Directory"), row("Bloc1ShortCut")) else { return };
    let amount = row("Bloc1Amount");
    let step = d2.left() - d1.left();
    let selected = st.puzzle_slot();
    let mut orig = orig;
    for (n, (name, left, total)) in st.puzzle_slots().into_iter().enumerate().take(9) {
        let rect = Rect::from_min_size(d1.min + egui::vec2(step * n as f32, 0.0), d1.size());
        let s = Slot { rect, number: Rect::from_min_size(rect.min + (sc.min - d1.min), sc.size()), shared: false };
        if block_tile(ui, &s, n, icons, icons.get(&name), &name, !st.erase && selected == Some(n)).clicked() {
            out.push(UiAction::PuzzleSlot(n));
        }
        if let Some(a) = amount {
            let a = a.translate(egui::vec2(step * n as f32, 0.0));
            let text = format!("{left}/{total}");
            // Measured on reference 52: digits 8 px high in a 607 px window, about 0.8 of the quad's height.
            let size = a.height() * 1.75;
            if orig.as_deref_mut().and_then(|o| o.text(ui.painter(), &text, a.left_center(), size, 0.71, Color32::BLACK, false)).is_none() {
                ui.painter().text(a.left_center(), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(a.height().max(10.0)), INK);
            }
        }
    }
}

/// Objectives window (`Access objectives` of the original): the medal times and the description.
fn objectives_window(ctx: &egui::Context, st: &EditorState, at: Pos2, open: &mut bool, out: &mut Vec<UiAction>, panels: &mut Vec<Rect>) {
    let p = &st.map.challenge.parameters;
    let validated = st.is_validated() && p.author_time > 0;
    let r = egui::Window::new("Objectives").open(open).fade_in(false).fixed_pos(at).resizable(false).collapsible(false).show(ctx, |ui| {
        egui::Grid::new("objectives").num_columns(2).show(ui, |ui| {
            ui.label("Author");
            ui.label(if validated { format_time(p.author_time as u64) } else { "???".into() });
            ui.end_row();
            let mut m = [p.gold, p.silver, p.bronze];
            let before = m;
            for (label, v) in ["Gold", "Silver", "Bronze"].into_iter().zip(m.iter_mut()) {
                ui.label(label);
                if validated {
                    ui.add(egui::DragValue::new(v).speed(10.0).range(p.author_time..=3_600_000).suffix(" ms"));
                } else {
                    ui.label("-");
                }
                ui.end_row();
            }
            if m != before {
                out.push(UiAction::SetMedals(m[0], m[1], m[2]));
            }
        });
        if validated && ui.button("Default (author x 1.06 / 1.2 / 1.5)").clicked() {
            let d = crate::state::medal_times(p.author_time as u32);
            out.push(UiAction::SetMedals(d[0], d[1], d[2]));
        }
        if !validated {
            ui.label("Validate the track to get the author time and the medals.");
        }
        ui.separator();
        ui.label("Description");
        let mut text = st.map.challenge.comments.clone();
        if ui.add(egui::TextEdit::multiline(&mut text).desired_rows(3).desired_width(260.0)).changed() {
            out.push(UiAction::SetComments(text));
        }
    });
    if let Some(r) = r {
        panels.push(r.response.rect);
    }
}

#[allow(clippy::too_many_arguments)]
fn editor_ui(
    ui: &mut egui::Ui,
    st: &EditorState,
    hud: &HudInfo,
    view: &mut ViewFlags,
    icons: &Icons,
    layout: Option<&BarLayout>,
    tr: &Catalog,
    name: &mut String,
    out: &mut Vec<UiAction>,
    panels: &mut Vec<Rect>,
    mut orig: Option<&mut crate::orig::OrigUi>,
    objects: Option<&crate::placing::Placing>,
    models: Option<&crate::pieces::OwnBlocks>,
) {
    if st.simple.is_some() {
        crate::simple::ui(ui, st, hud, view, icons, tr, name, out, panels, orig);
        return;
    }
    let only_shown = objects.and_then(crate::placing::Placing::only_shown);
    let objects = objects.filter(|p| p.offered());
    let models = models.filter(|o| o.can_edit());
    let own = models.filter(|o| o.open);
    let screen = ui.max_rect();
    // msgids are the game's English texts, so a missing catalogue still shows readable hints.
    let t = |msgid: &str| tr.tr(msgid).replace('\n', " ");
    let image = bar_image_rect(screen);
    let (sx, sy) = (image.width() / bg::W, image.height() / bg::H);
    let part = |r: [f32; 4]| Rect::from_min_max(image.min + egui::vec2(r[0] * sx, r[1] * sy), image.min + egui::vec2(r[2] * sx, r[3] * sy));
    let bar = BgMap { from: bg::BAR, to: part(bg::BAR) };
    let pill = BgMap { from: bg::PILL, to: part(bg::PILL) };
    let Some(layout) = layout else {
        let r = egui::Area::new(egui::Id::unique("bar")).constrain(false).fixed_pos(bar.to.min).fade_in(false).show(ui.ctx(), |ui| {
            paint_bg(ui, icons, &bar, 12.0);
            ui.label("UIConstruction2.Solid.Gbx (bar layout) not found in the packs");
        });
        panels.push(r.response.rect);
        return;
    };
    let lay = Lay(layout);
    // Puzzle editor: the buttons the reference shots 52 and 164836 show grey (save, validate, objectives,
    // MediaTracker, paint bucket, undo/redo, the stock's + and -) and the yellow back step.
    let puzzle = st.puzzle.is_some();

    // Back / save / help pill above the bar.
    let r = egui::Area::new(egui::Id::unique("pill")).constrain(false).fixed_pos(pill.to.min).fade_in(false).show(ui.ctx(), |ui| {
        ui.allocate_exact_size(pill.to.size(), egui::Sense::hover());
        paint_bg(ui, icons, &pill, 25.0);
        if quad_tool(ui, &pill, lay, icons, tool("ButtonQuit", "<-", t("Leave the editor [Escape]"), true, false)).clicked() {
            out.push(UiAction::Quit);
        }
        if quad_tool(ui, &pill, lay, icons, tool("ButtonSave", "Save", t("Save the track [S]"), !puzzle, false)).clicked() {
            view.save_as = true;
        }
        if quad_tool(ui, &pill, lay, icons, tool("ButtonHelp", "?", t("Help"), true, view.dialog.is_some())).clicked() {
            view.dialog = Some(crate::dialogs::Kind::Menu);
        }
    });
    panels.push(r.response.rect);

    let r = egui::Area::new(egui::Id::unique("bar")).constrain(false).fixed_pos(bar.to.min).fade_in(false).show(ui.ctx(), |ui| {
        ui.allocate_exact_size(bar.to.size(), egui::Sense::hover());
        // The preview hole of the image is transparent; the original shows its block preview on grey.
        let pv = lay.px("3DView").map_or(Rect::NOTHING, |p| bar.rect(p));
        ui.painter().rect_filled(pv, 10.0, Color32::from_gray(160));
        paint_bg(ui, icons, &bar, 12.0);

        // Left of the info panel: test drive, validate, objectives, MediaTracker (names of the game's layout).
        if quad_tool(ui, &bar, lay, icons, tool("ButtonTest", "Test", t("Enter racing mode! [Enter]"), true, hud.test_mode)).clicked() {
            out.push(UiAction::ToggleTestMode);
        }
        if quad_tool(ui, &bar, lay, icons, tool("ButtonValidate", "Valid.", t("Validate the track"), !puzzle, false)).clicked() {
            out.push(UiAction::Validate);
        }
        if quad_tool(ui, &bar, lay, icons, tool("ButtonObjectives", "Obj.", t("Access objectives"), !puzzle, view.objectives)).clicked() {
            view.objectives = !view.objectives;
        }
        if quad_tool(ui, &bar, lay, icons, tool("ButtonReplay", "MT", t("Enter replay mode"), !puzzle, false)).clicked() {
            view.dialog = Some(crate::dialogs::Kind::Sequences);
        }
        info_box(ui, &bar, lay, st, icons, name, out, orig.as_deref_mut());

        // Tools above the strip.
        if quad_tool(ui, &bar, lay, icons, tool("ButtonCursorUp", "^", t("Raise the cursor [Prev. Page]"), true, false)).clicked() {
            out.push(UiAction::Height(1));
        }
        if quad_tool(ui, &bar, lay, icons, tool("ButtonCursorDown", "v", t("Lower the cursor [Next Page]"), true, false)).clicked() {
            out.push(UiAction::Height(-1));
        }
        // The small square left of the height arrows is part of the same icon.
        if let Some(r) = lay.px("IconCursor").map(|p| bar.rect(p)) {
            paint_quad(ui, icons, lay, "IconCursor", r, "");
        }
        if quad_tool(ui, &bar, lay, icons, tool("ButtonEraser", "Erase", t("Enter eraser mode [X]"), true, st.erase)).clicked() {
            out.push(UiAction::ToggleErase);
        }
        if quad_tool(ui, &bar, lay, icons, tool("ButtonUndo", "Undo", t("Undo last modification [U]"), hud.undo.map_or(st.can_undo(), |u| u[0]), false)).clicked() {
            out.push(UiAction::Undo);
        }
        if quad_tool(ui, &bar, lay, icons, tool("ButtonRedo", "Redo", t("Redo last undone modification [R]"), hud.undo.map_or(st.can_redo(), |u| u[1]), false)).clicked() {
            out.push(UiAction::Redo);
        }
        if quad_tool(ui, &bar, lay, icons, tool("ButtonUnderGround", "Under", t("Enter underground mode [W]"), true, hud.underground)).clicked() {
            out.push(UiAction::Underground);
        }
        // Magnifier = free look toggle, arrows = zoom (the game labels them "Zoom In/Out").
        if quad_tool(ui, &bar, lay, icons, tool("ButtonCameraToggle", "Cam", t("Enter freelook mode [Left Alt]"), true, hud.freelook)).clicked() {
            out.push(UiAction::Freelook);
        }
        if quad_tool(ui, &bar, lay, icons, tool("ButtonZoomIn", "+", t("Zoom In/Out"), true, false)).clicked() {
            out.push(UiAction::Zoom(0.8));
        }
        if quad_tool(ui, &bar, lay, icons, tool("ButtonZoomOut", "-", t("Zoom In/Out"), true, false)).clicked() {
            out.push(UiAction::Zoom(1.25));
        }
        // Block skin (paint bucket): block skins are not implemented.
        if quad_tool(ui, &bar, lay, icons, tool("ButtonBlocSkin", "Skin", t("Change skin of the current block"), !puzzle, st.skin_tool)).clicked() {
            out.push(UiAction::ToggleSkin);
        }

        let inside = objects.filter(|p| p.open).map(crate::placing::Placing::tile);
        // Always shown: grey at the root (reference shot 59), yellow inside a folder (reference shot).
        // What the yellow back step does in the puzzle editor is not known; it does nothing here.
        if quad_tool(ui, &bar, lay, icons, tool("ButtonBackStep", "^", t("Back step in block hierarchy"), puzzle || inside.is_some() || own.is_some() || st.toolbar.depth > 0, false)).clicked() && !puzzle {
            out.push(UiAction::FolderUp);
        }
        if puzzle {
            // `ShowPuzzleEditorButtons` shows the stock's + / - and the amount of the chosen block
            // (analysis of the original executable); the buttons edit the stock and are grey while solving.
            quad_tool(ui, &bar, lay, icons, tool("ButtonAdd", "+", t("Add a block to the stock"), false, false));
            quad_tool(ui, &bar, lay, icons, tool("ButtonSub", "-", t("Sub a block from the stock"), false, false));
            if let (Some(a), Some(n)) = (lay.px("OverlayPuzzleAmount").map(|p| bar.rect(p)), st.puzzle_amount()) {
                let text = n.to_string();
                let size = a.height() * 1.06;
                if orig.as_deref_mut().and_then(|o| o.text(ui.painter(), &text, a.left_center(), size, 0.71, Color32::BLACK, false)).is_none() {
                    ui.painter().text(a.left_center(), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(a.height().max(10.0)), INK);
                }
            }
            puzzle_strip(ui, &bar, lay, st, icons, out, orig.as_deref_mut());
        } else {
            strip(ui, &bar, lay, st, icons, out, tr, objects, models);
        }

        // An area says itself what fits; the one block is not what a click sets then.
        let area = hud.region.as_ref().is_some_and(|r| r.pasting || r.mark != crate::region_run::Mark::Off);
        let reason = if inside.is_some() || own.is_some() || area { None } else { st.cursor_check().reason };
        let held = own.map(|o| o.held.and_then(|h| o.entry(h)));
        let mut line = if let Some(e) = held {
            e.map_or_else(|| "-".to_string(), |e| e.name.clone())
        } else if let Some(o) = inside {
            o.name().show(&|id| tr.tr(id).to_string())
        } else if st.erase { "eraser".to_string() } else { st.toolbar.selected().map_or("-".to_string(), |s| short(s).to_string()) };
        if let Some(r) = reason.as_deref().and_then(original_reason) {
            line += &format!("   {}", t(r));
        } else if let Some(why) = only_shown.filter(|_| !st.can_undo()) {
            // Until the first change of the track.
            line = t(why);
        }
        // Our own status texts ("placed ...", block counts) are not shown: the game's line (`OverlayToolTips`) carries
        // only the contextual help (reference: "-").
        let font = egui::FontId::proportional((14.0 * sy / 0.67).clamp(11.0, 16.0));
        // No reference shows a refusal in red; the line keeps the ink of the bar's other texts.
        let col = INK;
        if let Some(tips) = lay.px("OverlayToolTips").map(|p| bar.rect(p)) {
            ui.painter().text(egui::pos2(tips.left() + 8.0, tips.center().y), egui::Align2::LEFT_CENTER, line, font, col);
        }

        // Preview box: the selected block, large.
        let sel = if let Some(e) = held {
            e.and_then(|e| own_icon(icons, e))
        } else if let Some(o) = inside {
            icons.get(&crate::object_icons::key(o))
        } else if st.erase { icons.get("ed:Bulldozer").or_else(|| icons.get("ui:Erase")) } else { st.toolbar.selected().and_then(|b| icons.get(b)) };
        if let Some(tex) = sel {
            let s = pv.height().min(pv.width()) * 0.85;
            egui::Image::new((tex.id(), egui::vec2(s, s))).paint_at(ui, Rect::from_center_size(pv.center(), egui::vec2(s, s)));
        }
    });
    panels.push(r.response.rect);

    let above = Pos2::new(bar.to.left() + 40.0, (bar.to.top() - 420.0).max(screen.top() + 10.0));
    if view.objectives {
        let mut open = true;
        objectives_window(ui.ctx(), st, above, &mut open, out, panels);
        view.objectives = open;
    }
    if let Some(i) = st.skin_target
        && let Some(b) = st.map.blocks().get(i)
        && let Some(rules) = &st.skin_rules
    {
        let r = egui::Window::new("Skin").fade_in(false).fixed_pos(above + egui::vec2(660.0, 0.0)).resizable(false).collapsible(false).show(ui.ctx(), |ui| {
            ui.label(RichText::new(short(&b.name)).strong());
            let now = b.skin.as_ref().and_then(|s| s.pack_desc.as_ref()).map(|p| p.path.clone()).unwrap_or_default();
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                if ui.selectable_label(now.is_empty(), "(no skin)").clicked() {
                    out.push(UiAction::SkinPick(None));
                }
                for p in rules.choices(&b.name) {
                    let label = p.rsplit('\\').next().unwrap_or(&p).to_string();
                    if ui.selectable_label(p == now, label).clicked() {
                        out.push(UiAction::SkinPick(Some(p)));
                    }
                }
            });
        });
        if let Some(r) = r {
            panels.push(r.response.rect);
        }
    }

    if view.camera_pad {
        camera_pad(ui, Pos2::new(bar.to.right() - 150.0, bar.to.top() - 150.0), icons, out, panels);
    }

    // Developer line (F1): cursor, preview timing, fps.
    if view.dev {
        let r = egui::Area::new(egui::Id::unique("dev")).fixed_pos(screen.min + egui::vec2(8.0, 8.0)).fade_in(false).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(Color32::from_black_alpha(170)).inner_margin(4.0).show(ui, |ui| {
                let c = st.cursor.cell;
                ui.label(
                    RichText::new(format!(
                        "cursor {} {} {} {:?}  |  {}  |  {:.0} fps  |  {}",
                        c[0],
                        c[1],
                        c[2],
                        st.cursor.dir,
                        hud.preview,
                        hud.fps,
                        st.toolbar.selected().unwrap_or("-")
                    ))
                    .small()
                    .color(Color32::from_gray(220)),
                );
            });
        });
        panels.push(r.response.rect);
    }
}

pub fn format_time(ms: u64) -> String {
    format!("{}:{:02}.{:02}", ms / 60_000, ms / 1000 % 60, ms % 1000 / 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_format() {
        assert_eq!(format_time(7390), "0:07.39");
        assert_eq!(format_time(61_005), "1:01.00");
    }

    #[test]
    fn refusals_map_to_game_texts() {
        assert_eq!(original_reason("cell taken"), Some("This block can't be placed here"));
        assert_eq!(original_reason("the track already has a start"), Some("You can only place one start line."));
        assert_eq!(original_reason("nothing to erase"), None);
        assert_eq!(original_reason("no block selected"), None);
    }

    #[test]
    fn short_names() {
        assert_eq!(short("StadiumRoadMain"), "RoadMain");
        assert_eq!(short("Stadium"), "Stadium");
        assert_eq!(short("TRoad"), "TRoad");
    }
}
