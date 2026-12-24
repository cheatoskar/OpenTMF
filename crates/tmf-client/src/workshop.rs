//! The workshop: a 3D model becomes a race track (add-on `track3d`). Import, size and turn, surfaces, start, finish,
//! checkpoints and mode objects, checks, saving, one file for sharing, test drive. This file holds the state, the input
//! and the picture; [`crate::workshop_ui`] the panels. Placing itself is `tmf-place`, files are `tmf_track3d::library`.
//!
//! An own addition, not in the original game. Runs inside the client's window like the embedded track editor
//! (`Phase::Workshop`); a drive leaves it parked and comes back to it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use glam::{Quat, Vec3};
use tmf_modes::items::ItemSet;
use tmf_modes::objects::Spot;
use tmf_place::{Bar, History, Item, Look, PASS, Placer, Plan, Problem, Text, Tool, View, Wants, World, named_modes, shape};
use tmf_render::{Camera, DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneExtras, SceneRenderer, TextureSource};
use tmf_track3d::author::{self, Reach};
use tmf_track3d::library::{self, Entry, Import};
use tmf_track3d::settings::{Draft, Gate, Place, Settings};
use tmf_track3d::{Model, Track, Visual, mesh};
use tmf_ui::input::{egui_key, egui_modifiers, pointer_button, pointer_event, printable, wheel_event};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

use crate::track3d::{self, Choice};
use crate::workshop_ui::{self, Face};

/// What the workshop wants from the client.
pub enum Ask {
    Leave,
    /// Close the program.
    Quit,
    Drive { choice: Choice, players: usize },
}

/// Cars the grid should have room for.
const CARS: usize = 12;
/// How far the pointer reaches into the scene.
const REACH: f32 = 20_000.0;

pub(crate) enum Page {
    Library(Vec<Entry>),
    /// Choosing a file.
    Files(Folder),
    /// A model that was read, before it becomes a track.
    Import(Box<Import>),
    Edit(Box<Edit>),
}

/// Asked in place of the page's panel.
pub(crate) enum Question {
    /// The track has unsaved changes; `quit`: the window is closing, not only the track.
    Unsaved { quit: bool },
    Delete { dir: PathBuf, name: String },
}

/// A mouse button that moves the camera.
#[derive(Clone, Copy)]
struct Grip {
    button: MouseButton,
    last: [f32; 2],
    /// The place on the track that stays under the pointer; without one the view turns.
    held: Option<Vec3>,
}

/// The file list of the import: folders, models and shared tracks.
pub(crate) struct Folder {
    pub dir: PathBuf,
    pub typed: String,
    pub dirs: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
}

impl Folder {
    pub fn open(dir: PathBuf) -> Folder {
        let (mut dirs, mut files) = (Vec::new(), Vec::new());
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = e.path();
            let hidden = e.file_name().to_string_lossy().starts_with(['.', '$']);
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if !hidden {
                    dirs.push(path);
                }
            } else if usable(&path) {
                files.push(path);
            }
        }
        dirs.sort_by_key(|p| p.to_string_lossy().to_lowercase());
        files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
        Folder { typed: dir.display().to_string(), dir, dirs, files }
    }
}

fn has_extension(file: &Path, ext: &str) -> bool {
    file.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn usable(file: &Path) -> bool {
    has_extension(file, "glb") || has_extension(file, library::EXTENSION)
}

struct Opened {
    dir: PathBuf,
    model: Model,
    draft: Draft,
    world: World,
}

/// Results of the work beside the frames.
enum Done {
    Read(Box<Import>),
    Opened(Box<Opened>),
    /// A new folder in the library.
    Added(PathBuf),
    Shared(PathBuf),
    Trial(Arc<Track>),
}

pub(crate) struct Edit {
    pub dir: PathBuf,
    pub model: Arc<Model>,
    pub settings: Settings,
    /// Modes the track asks for by name; the rest follows from its objects.
    pub needs: Vec<&'static str>,
    history: History<(Settings, Plan)>,
    pub placer: Placer,
    pub view: View,
    /// The surface tool is in the hand instead of one of the placer's.
    pub surfaces: bool,
    pub reach: Reach,
    /// Entry of [`author::KINDS`] the next click gives.
    pub kind: usize,
    /// Part under the pointer, with the surface tool.
    pub part: Option<usize>,
    pub problems: Option<Vec<Problem>>,
    /// As in the file.
    saved: String,
    stale: bool,
}

fn spot(p: Place) -> Spot {
    Spot { ground: p.ground, heading: tmf_modes::objects::turn(p.heading_deg) }
}

fn place(s: Spot) -> Place {
    Place { ground: s.ground, heading_deg: s.heading }
}

fn bar(g: Gate) -> Bar {
    Bar { spot: spot(g.place), width: g.width, height: g.height, depth: g.depth }
}

fn gate(b: Bar) -> Gate {
    Gate { place: place(b.spot), width: b.width, height: b.height, depth: b.depth }
}

/// Per part of the model: the same number for the same surface.
fn groups(model: &Model, s: &Settings) -> Vec<u32> {
    let group = |p| author::treatment(s, model, p).surface.map_or(PASS, |f| u32::from(f.0));
    model.parts.iter().map(group).collect()
}

fn world_of(model: &Model, s: &Settings) -> World {
    let mut w = World::new(author::faces(model, s, false));
    w.set_groups(groups(model, s));
    w
}

fn plan_of(d: &Draft) -> Result<Plan, Text> {
    let mut p = Plan::default();
    let start = d.start.map(|s| Item::Start(spot(s)));
    let lines = d.settings.checkpoints.iter().map(|c| Item::Checkpoint(bar(*c))).chain(d.finish.map(|f| Item::Finish(bar(f))));
    start.into_iter().chain(lines).try_for_each(|i| p.add(i).map(|_| ()))?;
    p.add_course(&d.settings.modes)?;
    Ok(p)
}

impl Edit {
    fn new(o: Opened) -> Result<Edit, Text> {
        let plan = plan_of(&o.draft)?;
        let (lo, hi) = o.world.bounds().ok_or("The model shows nothing.")?;
        let needs = named_modes(&o.draft.settings.modes);
        let settings = o.draft.settings;
        let mut e = Edit {
            dir: o.dir,
            model: Arc::new(o.model),
            history: History::new((settings.clone(), plan.clone())),
            settings,
            needs,
            placer: Placer::new(Arc::new(o.world), plan),
            view: View::over(lo, hi),
            surfaces: false,
            reach: Reach::Material,
            kind: 0,
            part: None,
            problems: None,
            saved: String::new(),
            stale: true,
        };
        // Through the same code as every later comparison, which orders and rounds the lines.
        e.saved = e.draft()?.to_string();
        Ok(e)
    }

    pub fn draft(&self) -> Result<Draft, Text> {
        let plan = &self.placer.plan;
        let mut settings = self.settings.clone();
        settings.checkpoints = plan.checkpoints().map(gate).collect();
        settings.modes = plan.course(&self.needs)?;
        settings.modes.allow_items(self.settings.modes.items_allowed());
        Ok(Draft { settings, start: plan.start().map(place), finish: plan.finish().map(gate) })
    }

    pub fn allow_items(&mut self, set: ItemSet) {
        self.settings.modes.allow_items(set);
        self.changed();
    }

    pub fn unsaved(&self) -> bool {
        self.draft().map_or(true, |d| d.to_string() != self.saved)
    }

    pub fn check(&mut self) -> bool {
        let wants = Wants { lines: true, laps: self.settings.laps, cars: CARS };
        let problems = tmf_place::check(&self.placer.world, &self.placer.plan, wants);
        let fine = problems.iter().all(|p| !p.stops);
        self.problems = Some(problems);
        fine
    }

    pub fn save(&mut self) -> Result<(), Text> {
        let d = self.draft()?;
        library::save(&self.dir, &d)?;
        self.saved = d.to_string();
        Ok(())
    }

    /// Every finished change goes through here, for undo.
    pub fn changed(&mut self) {
        if self.history.record((self.settings.clone(), self.placer.plan.clone())) {
            self.problems = None;
        }
    }

    pub fn undo(&mut self, back: bool) {
        self.placer.cancel();
        let state = if back { self.history.undo() } else { self.history.redo() };
        let Some((settings, plan)) = state.cloned() else { return };
        let old = std::mem::replace(&mut self.settings, settings);
        self.placer.set_plan(plan);
        self.problems = None;
        self.follow_settings(&old);
    }

    /// Brings world and picture in line after the settings changed from `old`.
    fn follow_settings(&mut self, old: &Settings) {
        let s = &self.settings;
        if (s.scale, s.rotate_deg, s.offset) != (old.scale, old.rotate_deg, old.offset) {
            self.placer.set_world(world_of(&self.model, s));
            self.stale = true;
        } else if s.rules != old.rules || s.default != old.default {
            self.placer.set_groups(groups(&self.model, s));
            self.stale = true;
        }
    }

    /// Larger and turned about the up axis, with everything on it.
    pub fn resize(&mut self, turn_deg: f32, scale: f32) {
        let old = self.settings.clone();
        let new = old.scale * scale;
        if !(1e-6..=1e6).contains(&new) || !scale.is_finite() {
            return;
        }
        // The turn about the up axis is the last one only without a turn about z, which only hand-written files have.
        if turn_deg != 0.0 && old.rotate_deg[2] != 0.0 {
            return;
        }
        let q = Quat::from_rotation_y(turn_deg.to_radians());
        self.settings.scale = new;
        self.settings.rotate_deg[1] = (old.rotate_deg[1] + turn_deg).rem_euclid(360.0);
        self.settings.offset = (q * Vec3::from_array(old.offset) * scale).to_array();
        let mut plan = self.placer.plan.clone();
        plan.follow(turn_deg, scale);
        self.placer.set_plan(plan);
        self.view.target = q * self.view.target * scale;
        self.view.distance *= scale;
        self.follow_settings(&old);
        self.changed();
    }

    /// Puts another side of the model up. Only on an empty track: nothing would stand on the ground afterwards.
    pub fn tilt(&mut self, degrees: f32) {
        if !self.placer.plan.items().is_empty() {
            return;
        }
        let old = self.settings.clone();
        self.settings.rotate_deg = [(old.rotate_deg[0] + degrees).rem_euclid(360.0), 0.0, 0.0];
        author::centre(&self.model, &mut self.settings);
        self.follow_settings(&old);
        if let Some((lo, hi)) = self.placer.world.bounds() {
            self.view = View::over(lo, hi);
        }
        self.changed();
    }

    /// Where a car starts that is put down at the middle of the view.
    fn here(&self) -> Option<Place> {
        let hit = self.placer.world.ground(self.view.target, 30.0, 300.0)?;
        Some(Place { ground: hit.point.to_array(), heading_deg: self.view.heading() })
    }

    pub fn use_tool(&mut self, tool: Option<Tool>) {
        self.placer.set_tool(tool.unwrap_or(Tool::Select));
        if self.surfaces != tool.is_none() {
            self.surfaces = tool.is_none();
            self.part = None;
            // The surface tool shows colours instead of textures.
            self.stale = true;
        }
    }

    pub fn kind_of(&self, part: usize) -> Option<usize> {
        author::kind(author::treatment(&self.settings, &self.model, self.model.parts.get(part)?))
    }

    fn picture(&self) -> Visual {
        let colour: &dyn Fn(tmf_track3d::surface::Treatment) -> [f32; 3] = &author::colour;
        mesh::picture(&self.model, &self.settings, self.surfaces.then_some(colour))
    }

    fn press(&mut self) -> Result<(), Text> {
        if !self.surfaces {
            self.placer.press();
            return Ok(());
        }
        let Some(part) = self.part else { return Ok(()) };
        let old = self.settings.clone();
        author::set_treatment(&mut self.settings, &self.model, part, self.reach, author::KINDS[self.kind].1)?;
        self.follow_settings(&old);
        self.changed();
        Ok(())
    }
}

struct Gpu {
    scene: SceneRenderer,
    painter: tmf_ui::Painter,
    cube: DynamicMeshId,
    glass: DynamicMeshId,
    textures: Arc<dyn TextureSource>,
}

pub struct Workshop {
    pub(crate) page: Page,
    pub(crate) face: Face,
    /// Last message, and whether it is bad news.
    pub(crate) note: Option<(Text, bool)>,
    pub(crate) question: Option<Question>,
    pub(crate) players: usize,
    pub(crate) root: PathBuf,
    asks: Vec<Ask>,
    job: Option<(mpsc::Receiver<Result<Done, String>>, &'static str)>,
    gpu: Option<Gpu>,
    dynamic: Vec<DynamicObject>,
    size: [u32; 2],
    pointer: Option<[f32; 2]>,
    grip: Option<Grip>,
    held: Vec<KeyCode>,
    mods: ModifiersState,
    last: Instant,
}

impl Workshop {
    /// `None`: this system has no place for own files.
    pub fn new(packs: Option<PathBuf>, lang: String) -> Option<Workshop> {
        Some(Workshop::in_folder(tmf_paths::tracks3d_dir()?, packs, lang))
    }

    fn in_folder(root: PathBuf, packs: Option<PathBuf>, lang: String) -> Workshop {
        Workshop {
            page: Page::Library(library::list(&root)),
            face: Face::new(packs, lang),
            note: None,
            question: None,
            players: 2,
            root,
            asks: Vec::new(),
            job: None,
            gpu: None,
            dynamic: Vec::new(),
            size: [1, 1],
            pointer: None,
            grip: None,
            held: Vec::new(),
            mods: ModifiersState::empty(),
            last: Instant::now(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn attach_gpu(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        adapter: &wgpu::Adapter,
        settings: tmf_render::Settings,
        textures: Arc<dyn TextureSource>,
    ) {
        let mut scene = SceneRenderer::new(device, queue, format, settings, Some(adapter));
        scene.resize(size.0, size.1);
        let mut shape = |class| scene.add_dynamic_mesh(&crate::mesh_gen::cube(), DynamicMaterial { class, color: [1.0; 4], texture: None });
        let (cube, glass) = (shape(MaterialClass::Opaque), shape(MaterialClass::AlphaBlend));
        let painter = tmf_ui::Painter::new(device, queue, format);
        self.gpu = Some(Gpu { scene, painter, cube, glass, textures });
        self.resize(size.0, size.1);
    }

    fn resize(&mut self, w: u32, h: u32) {
        self.size = [w.max(1), h.max(1)];
        self.face.resize(self.size);
        if let Some(g) = &mut self.gpu {
            g.scene.resize(w, h);
        }
    }

    /// Coming back from a drive.
    pub fn resume(&mut self, size: (u32, u32)) {
        self.held.clear();
        self.grip = None;
        self.last = Instant::now();
        self.resize(size.0, size.1);
    }

    // ------------------------------------------------------------------ work beside the frames

    pub(crate) fn busy(&self) -> Option<&'static str> {
        self.job.as_ref().map(|(_, what)| *what)
    }

    fn start_job(&mut self, what: &'static str, work: impl FnOnce() -> Result<Done, String> + Send + 'static) {
        if self.job.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || tx.send(work()));
        self.note = None;
        self.job = Some((rx, what));
    }

    /// A model or a shared track, from the file list or dropped on the window.
    pub(crate) fn take_file(&mut self, file: PathBuf) {
        if has_extension(&file, library::EXTENSION) {
            let root = self.root.clone();
            self.start_job("Reading the shared track", move || library::receive(&root, &file).map(Done::Added));
        } else {
            self.start_job("Reading the model", move || Import::read(&file).map(|i| Done::Read(Box::new(i))));
        }
    }

    pub(crate) fn store_import(&mut self) {
        let Page::Import(_) = &self.page else { return };
        if self.job.is_some() {
            return;
        }
        let Page::Import(import) = std::mem::replace(&mut self.page, Page::Library(Vec::new())) else { return };
        let root = self.root.clone();
        self.start_job("Making the track", move || import.store(&root).map(Done::Added));
    }

    pub(crate) fn open(&mut self, dir: PathBuf) {
        self.start_job("Opening the track", move || {
            let (draft, model) = (library::load_draft(&dir)?, library::load_model(&dir)?);
            let world = world_of(&model, &draft.settings);
            Ok(Done::Opened(Box::new(Opened { dir, model, draft, world })))
        });
    }

    pub(crate) fn share(&mut self, dir: PathBuf, name: &str) {
        let to = self.root.join(library::shared_name(name));
        self.start_job("Writing the file", move || library::share(&dir, &to).map(|()| Done::Shared(to)));
    }

    pub(crate) fn trial(&mut self) {
        let Page::Edit(e) = &self.page else { return };
        let Some(here) = e.here() else {
            return self.say("No ground in the middle of the view to put the car on.");
        };
        match e.draft() {
            Err(why) => self.say(why),
            Ok(d) => {
                let (model, settings) = (e.model.clone(), author::trial(d, here));
                self.start_job("Preparing the drive", move || Track::build(&model, settings).map(Done::Trial));
            }
        }
    }

    pub(crate) fn drive(&mut self, file: PathBuf) {
        self.asks.push(Ask::Drive { choice: Choice::File(file), players: self.players });
    }

    pub(crate) fn to_library(&mut self) {
        self.question = None;
        self.page = Page::Library(library::list(&self.root));
    }

    pub(crate) fn leave(&mut self) {
        self.asks.push(Ask::Leave);
    }

    pub(crate) fn quit(&mut self) {
        self.asks.push(Ask::Quit);
    }

    pub(crate) fn delete(&mut self, dir: &Path) {
        let done = library::delete(&self.root, dir);
        self.to_library();
        if let Err(why) = done {
            self.say(why);
        }
    }

    /// The window is about to close; `true`: not yet, there are unsaved changes and the player is asked.
    pub fn holds_close(&mut self) -> bool {
        if !matches!(&self.page, Page::Edit(e) if e.unsaved()) {
            return false;
        }
        // Behind work that does not end nobody can answer.
        if self.job.is_some() && matches!(self.question, Some(Question::Unsaved { quit: true })) {
            return false;
        }
        self.question = Some(Question::Unsaved { quit: true });
        true
    }

    pub fn say(&mut self, text: impl Into<Text>) {
        self.note = Some((text.into(), true));
    }

    fn poll_job(&mut self) {
        let Some((rx, _)) = &self.job else { return };
        let done = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            // The thread panicked on the file.
            Err(mpsc::TryRecvError::Disconnected) => Err("This file could not be read.".into()),
            Ok(d) => d,
        };
        self.job = None;
        match done {
            Err(e) => {
                self.say(e);
                if matches!(&self.page, Page::Library(l) if l.is_empty()) {
                    self.to_library();
                }
            }
            Ok(Done::Read(i)) => self.page = Page::Import(i),
            Ok(Done::Added(dir)) => {
                self.to_library();
                self.open(dir);
            }
            Ok(Done::Opened(o)) => match Edit::new(*o) {
                Ok(e) => self.page = Page::Edit(Box::new(e)),
                Err(e) => self.say(e),
            },
            Ok(Done::Shared(file)) => self.note = Some((Text::new("Saved for sharing: %1").with(file.display()), false)),
            Ok(Done::Trial(track)) => self.asks.push(Ask::Drive { choice: Choice::Draft(track), players: 1 }),
        }
    }

    // ------------------------------------------------------------------ input

    pub fn on_window_event(&mut self, ev: &WindowEvent) {
        match ev {
            WindowEvent::Resized(s) => self.resize(s.width, s.height),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::DroppedFile(f) if !matches!(self.page, Page::Edit(_)) && self.question.is_none() => {
                if usable(f) {
                    self.take_file(f.clone());
                } else {
                    self.say("Only .glb and .otm3d files can be imported.");
                }
            }
            WindowEvent::Focused(false) => {
                self.held.clear();
                self.grip = None;
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                self.face.events.push(egui::Event::PointerGone);
            }
            WindowEvent::CursorMoved { position, .. } => self.pointer_moved([position.x as f32, position.y as f32]),
            WindowEvent::MouseInput { state, button, .. } => self.button(*button, *state),
            WindowEvent::MouseWheel { delta, .. } => {
                if self.face.over(self.pointer) {
                    self.face.events.push(wheel_event(*delta, self.face.ppp, egui_modifiers(self.mods)));
                } else if let Page::Edit(e) = &mut self.page {
                    let steps = match delta {
                        MouseScrollDelta::LineDelta(_, y) => *y,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 100.0,
                    };
                    let size = self.size.map(|v| v as f32);
                    let at = self.pointer.and_then(|px| {
                        let (eye, d) = e.view.ray(px, size);
                        e.placer.world.pick(eye, d, REACH).map(|h| h.point)
                    });
                    e.view.zoom(steps, at);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                let code = tmf_editor_app::keys::shortcut(code, &event.logical_key, self.mods.control_key() && event.state == ElementState::Pressed);
                self.key(code, event.state == ElementState::Pressed, event.repeat, event.text.as_deref());
            }
            _ => {}
        }
    }

    fn pointer_moved(&mut self, p: [f32; 2]) {
        self.pointer = Some(p);
        self.face.events.push(egui::Event::PointerMoved(self.face.point(p)));
        let size = self.size.map(|v| v as f32);
        if let (Some(g), Page::Edit(e)) = (&mut self.grip, &mut self.page) {
            match g.held {
                Some(point) => e.view.drag(point, p, size),
                None => e.view.look(p[0] - g.last[0], p[1] - g.last[1], size),
            }
            g.last = p;
        }
    }

    fn button(&mut self, button: MouseButton, state: ElementState) {
        let down = state == ElementState::Pressed;
        if !down && self.grip.is_some_and(|g| g.button == button) {
            self.grip = None;
        }
        let Some(px) = self.pointer else { return };
        let over = self.face.over(Some(px));
        if let Some(b) = pointer_button(button) {
            self.face.events.push(pointer_event(self.face.point(px), b, state, egui_modifiers(self.mods)));
        }
        let idle = self.job.is_none() && self.question.is_none();
        let Page::Edit(e) = &mut self.page else { return };
        let done = match (button, down) {
            // A drag that began in the scene also ends over a panel.
            (MouseButton::Left, false) => e.placer.release().map(|new| if new { e.changed() }),
            (MouseButton::Right, true) if !over => {
                self.grip = Some(Grip { button, last: px, held: None });
                Ok(())
            }
            (MouseButton::Left | MouseButton::Middle, true) if !over && (button == MouseButton::Middle || self.mods.alt_key()) => {
                let size = self.size.map(|v| v as f32);
                let (eye, d) = e.view.ray(px, size);
                let held = e.placer.world.pick(eye, d, REACH).map(|h| h.point).or_else(|| e.view.level(px, size, e.view.target.y));
                self.grip = held.map(|p| Grip { button, last: px, held: Some(p) });
                Ok(())
            }
            (MouseButton::Left, true) if !over && idle => e.press(),
            _ => Ok(()),
        };
        if let Err(why) = done {
            self.say(why);
        }
    }

    fn key(&mut self, code: KeyCode, down: bool, repeat: bool, text: Option<&str>) {
        self.held.retain(|k| *k != code);
        if self.face.typing {
            if let Some(key) = egui_key(code) {
                let modifiers = egui_modifiers(self.mods);
                self.face.events.push(egui::Event::Key { key, physical_key: Some(key), pressed: down, repeat, modifiers });
            }
            if let Some(t) = text.filter(|_| down).and_then(|t| printable(t, self.mods.control_key())) {
                self.face.events.push(egui::Event::Text(t.into()));
            }
            return;
        }
        if !down {
            return;
        }
        let ctrl = self.mods.control_key();
        if !ctrl {
            self.held.push(code);
        }
        if code == KeyCode::Escape {
            // Held down it would run through all pages.
            if !repeat {
                self.back();
            }
            return;
        }
        let turn = if self.mods.shift_key() { 45.0 } else { 5.0 };
        if self.question.is_some() {
            return;
        }
        let Page::Edit(e) = &mut self.page else { return };
        let p = &mut e.placer;
        let changed = match code {
            KeyCode::KeyZ if ctrl && !self.mods.shift_key() => return e.undo(true),
            KeyCode::KeyZ | KeyCode::KeyY if ctrl => return e.undo(false),
            KeyCode::KeyS if ctrl => return self.save(),
            KeyCode::KeyQ => p.turn(turn),
            KeyCode::KeyE => p.turn(-turn),
            KeyCode::NumpadAdd | KeyCode::Equal => p.widen(1.0),
            KeyCode::NumpadSubtract | KeyCode::Minus => p.widen(-1.0),
            KeyCode::Delete | KeyCode::Backspace => p.delete(),
            KeyCode::PageUp | KeyCode::PageDown => {
                let mut plan = p.plan.clone();
                let to = p.selected.and_then(|i| plan.reorder(i, code == KeyCode::PageDown));
                if to.is_some() {
                    p.set_plan(plan);
                    p.selected = to;
                }
                to.is_some()
            }
            _ => false,
        };
        if changed {
            e.changed();
        }
    }

    /// Escape: closes the question, else ends the drag, else puts the tool or the selection away, else leaves the page.
    fn back(&mut self) {
        if self.job.is_some() || self.question.take().is_some() {
            return;
        }
        self.note = None;
        match &mut self.page {
            Page::Library(_) => self.leave(),
            Page::Files(_) | Page::Import(_) => self.to_library(),
            Page::Edit(e) if e.placer.dragging() => e.placer.cancel(),
            Page::Edit(e) if e.surfaces || e.placer.tool() != Tool::Select || e.placer.selected.is_some() => e.use_tool(Some(Tool::Select)),
            Page::Edit(e) if e.unsaved() => self.question = Some(Question::Unsaved { quit: false }),
            Page::Edit(_) => self.to_library(),
        }
    }

    pub(crate) fn save(&mut self) {
        let Page::Edit(e) = &mut self.page else { return };
        self.note = Some(match e.save() {
            Err(why) => (Text::new("Not saved. %1").and(why), true),
            Ok(()) if e.check() => (Text::new("Saved."), false),
            Ok(()) => (Text::new("Saved. The track cannot be raced yet, see below."), true),
        });
    }

    fn fly(&mut self, dt: f32) {
        let Page::Edit(e) = &mut self.page else { return };
        let axis = |plus: [KeyCode; 2], minus: [KeyCode; 2]| {
            let on = |k: [KeyCode; 2]| f32::from(u8::from(k.iter().any(|k| self.held.contains(k))));
            on(plus) - on(minus)
        };
        let right = axis([KeyCode::KeyD, KeyCode::ArrowRight], [KeyCode::KeyA, KeyCode::ArrowLeft]);
        let ahead = axis([KeyCode::KeyW, KeyCode::ArrowUp], [KeyCode::KeyS, KeyCode::ArrowDown]);
        if (right, ahead) == (0.0, 0.0) {
            return;
        }
        // The whole view width in about a second.
        let step = e.view.distance.max(10.0) * dt;
        let world = e.placer.world.clone();
        e.view.shift(right * step, ahead * step, |p| world.ground(p, 50.0, 200.0).map(|h| h.point.y));
    }

    // ------------------------------------------------------------------ frame

    pub fn frame(&mut self) -> Vec<Ask> {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.1);
        self.last = now;
        self.poll_job();
        self.fly(dt);
        let size = self.size.map(|v| v as f32);
        let free = self.grip.is_none() && !self.face.over(self.pointer);
        if let Page::Edit(e) = &mut self.page {
            let ray = self.pointer.filter(|_| free).map(|px| e.view.ray(px, size));
            e.placer.facing = e.view.heading();
            e.part = ray.filter(|_| e.surfaces).and_then(|(eye, d)| e.placer.world.pick(eye, d, REACH)).map(|h| h.tag as usize);
            let hit = ray.filter(|_| !e.surfaces).and_then(|(eye, d)| e.placer.world.ray(eye, d, REACH));
            e.placer.point_at(hit);
        }
        workshop_ui::frame(self);
        self.show();
        std::mem::take(&mut self.asks)
    }

    fn show(&mut self) {
        self.dynamic.clear();
        let (Page::Edit(e), Some(g)) = (&mut self.page, &mut self.gpu) else { return };
        if std::mem::take(&mut e.stale) {
            let visual = Arc::new(e.picture());
            let scene = tmf_scene::RenderScene {
                map_name: e.settings.name.clone(),
                meshes: visual.meshes.clone(),
                materials: visual.materials.clone(),
                instances: visual.instances.clone(),
            };
            g.scene.load_scene_with(&scene, track3d::textures(g.textures.clone(), visual), &SceneExtras::default());
        }
        let (mut solid, mut clear) = (Vec::new(), Vec::new());
        for (i, item) in e.placer.plan.items().iter().enumerate() {
            shape(item, if e.placer.selected == Some(i) { Look::Selected } else { Look::Placed }, &mut solid, &mut clear);
        }
        for item in e.placer.preview() {
            shape(&item, Look::Coming, &mut solid, &mut clear);
        }
        let of = |mesh| move |(transform, tint)| DynamicObject { mesh, transform, tint };
        self.dynamic.extend(solid.into_iter().map(of(g.cube)));
        self.dynamic.extend(clear.into_iter().map(of(g.glass)));
    }

    pub fn draw(&mut self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let Some(g) = &mut self.gpu else { return };
        let load = if let Page::Edit(e) = &self.page {
            let v = &e.view;
            let aspect = self.size[0] as f32 / self.size[1] as f32;
            let camera = Camera::look_at(v.eye(), v.target, v.fov_y_deg.to_radians(), aspect, (v.distance * 0.01).clamp(0.2, 5.0), 30_000.0);
            g.scene.render(enc, target, &camera, &self.dynamic);
            wgpu::LoadOp::Load
        } else {
            wgpu::LoadOp::Clear(wgpu::Color { r: 0.02, g: 0.03, b: 0.05, a: 1.0 })
        };
        for delta in self.face.textures.drain(..) {
            g.painter.apply_textures(&delta);
        }
        g.painter.prepare(&self.face.jobs, self.size, self.face.ppp);
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("workshop-ui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        g.painter.render(&mut pass);
    }

    /// Where the numbers of checkpoints, start places and portals are drawn, in window pixels.
    pub(crate) fn labels(&self) -> Vec<([f32; 2], Text)> {
        let Page::Edit(e) = &self.page else { return Vec::new() };
        let plan = &e.placer.plan;
        let size = self.size.map(|v| v as f32);
        let above = |i: &Item| i.ground() + Vec3::Y * tmf_place::label_height(i);
        let near = |p: &Vec3| p.distance(e.view.eye()) < 1500.0;
        let all = plan.items().iter().enumerate();
        all.filter_map(|(i, item)| Some((e.view.project(Some(above(item)).filter(near)?, size)?, tmf_place::label(plan, i)?))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit() -> Edit {
        let (model, settings) = tmf_track3d::circuit::build();
        let world = world_of(&model, &settings);
        Edit::new(Opened { dir: PathBuf::new(), model, draft: settings.into(), world }).unwrap()
    }

    #[test]
    fn opening_changes_nothing() {
        let (_, settings) = tmf_track3d::circuit::build();
        let mut e = edit();
        assert!(!e.unsaved());
        let back = e.draft().unwrap().complete().unwrap();
        assert_eq!((back.start, back.finish, &back.checkpoints), (settings.start, settings.finish, &settings.checkpoints));
        assert_eq!(back.modes.objects.len(), settings.modes.objects.len());
        assert_eq!(back.modes.modes().collect::<Vec<_>>(), settings.modes.modes().collect::<Vec<_>>());
        assert!(e.check(), "{:?}", e.problems);
    }

    #[test]
    fn undo_brings_size_and_surfaces_back() {
        let mut e = edit();
        let before = e.draft().unwrap().to_string();
        let ground = |e: &Edit| e.placer.plan.start().map(|s| e.placer.world.ground(Vec3::from_array(s.ground), 1.0, 1.0).is_some());
        e.resize(90.0, 1.5);
        assert!(e.unsaved() && ground(&e) == Some(true), "the start moves with the ground");
        e.surfaces = true;
        e.part = Some(0);
        e.kind = 6;
        e.press().unwrap();
        assert_eq!(e.kind_of(0), Some(6));
        e.undo(true);
        assert_ne!(e.kind_of(0), Some(6));
        e.undo(true);
        assert_eq!(e.draft().unwrap().to_string(), before);
        assert_eq!(ground(&e), Some(true));
        e.undo(false);
        assert!(e.unsaved());
    }

    #[test]
    fn the_choice_of_items_is_saved_and_undone() {
        let mut e = edit();
        e.allow_items(ItemSet::NONE);
        assert!(e.unsaved() && e.draft().unwrap().settings.modes.items_allowed().is_empty());
        e.undo(true);
        assert!(!e.unsaved());
    }

    const SIZE: [u32; 2] = [1276, 844];

    /// Without a graphics card nobody takes the textures, and egui panics when they are dropped like that.
    struct Unpainted(Workshop);

    impl std::ops::Deref for Unpainted {
        type Target = Workshop;
        fn deref(&self) -> &Workshop {
            &self.0
        }
    }

    impl std::ops::DerefMut for Unpainted {
        fn deref_mut(&mut self) -> &mut Workshop {
            &mut self.0
        }
    }

    impl Drop for Unpainted {
        fn drop(&mut self) {
            self.0.face.textures.iter_mut().for_each(egui::TexturesDelta::clear);
        }
    }

    /// On the page of an open track. The folder is read, never written.
    fn workshop(size: [u32; 2]) -> Unpainted {
        let mut w = Unpainted(Workshop::in_folder(std::env::temp_dir().join("otmf-no-tracks"), None, "de".into()));
        w.resize(size[0], size[1]);
        // As in the program: the short text of the opening comes first.
        w.page = Page::Library(Vec::new());
        w.frame();
        w.page = Page::Edit(Box::new(edit()));
        w
    }

    fn on_page(w: &mut Workshop) -> &mut Edit {
        let Page::Edit(e) = &mut w.page else { panic!("the track is closed") };
        e
    }

    #[test]
    fn every_tool_is_seen_without_scrolling() {
        use tmf_modes::objects::Object;
        for size in [SIZE, [2560, 1440], [1920, 1080]] {
            let mut w = workshop(size);
            assert!(on_page(&mut w).placer.plan.items().iter().any(|i| matches!(i, Item::Object(Object::ItemBox { .. }))), "with the list of the items");
            for tool in [None, Some(Tool::Select), Some(Tool::Finish), Some(Tool::Grid), Some(Tool::BoxRow), Some(Tool::Plate), Some(Tool::Portal)] {
                on_page(&mut w).use_tool(tool);
                for _ in 0..3 {
                    w.frame();
                }
                let (shown, room) = (w.face.panels[0].height(), size[1] as f32 / w.face.ppp - 36.0);
                // A sheet that scrolls is as high as it may be, and its margins.
                assert!(shown > 500.0 && shown < room + 19.0, "{size:?} {tool:?}: {shown} of {room}");
                assert!(w.face.ppp >= 1.0);
            }
        }
    }

    #[test]
    fn alt_and_the_left_button_drag_the_track_and_nothing_else() {
        let mut w = workshop(SIZE);
        w.frame();
        let size = SIZE.map(|v| v as f32);
        for tool in [Tool::Select, Tool::ItemBox] {
            on_page(&mut w).use_tool(Some(tool));
            let before = on_page(&mut w).draft().unwrap().to_string();
            let from = [800.0, 500.0];
            w.mods = ModifiersState::ALT;
            w.pointer_moved(from);
            w.frame();
            let e = on_page(&mut w);
            let (eye, d) = e.view.ray(from, size);
            let point = e.placer.world.pick(eye, d, REACH).expect("the track lies there").point;
            w.button(MouseButton::Left, ElementState::Pressed);
            for to in [[850.0, 520.0], [700.0, 600.0]] {
                w.pointer_moved(to);
                w.frame();
                let at = on_page(&mut w).view.project(point, size).unwrap();
                assert!((at[0] - to[0]).abs() < 0.5 && (at[1] - to[1]).abs() < 0.5, "{at:?} {to:?}");
            }
            // Alt may be let go first.
            w.mods = ModifiersState::empty();
            w.button(MouseButton::Left, ElementState::Released);
            assert!(w.grip.is_none());
            let e = on_page(&mut w);
            assert!(!e.placer.dragging() && e.placer.selected.is_none());
            assert_eq!(e.draft().unwrap().to_string(), before);
            let view = e.view;
            w.pointer_moved([500.0, 500.0]);
            assert_eq!(on_page(&mut w).view, view);
        }
    }

    #[test]
    fn escape_leads_out_step_by_step() {
        let mut w = workshop(SIZE);
        let esc = |w: &mut Workshop| {
            w.key(KeyCode::Escape, true, false, None);
            w.key(KeyCode::Escape, true, true, None);
            w.key(KeyCode::Escape, false, false, None);
        };
        on_page(&mut w).use_tool(None);
        esc(&mut w);
        assert!(!on_page(&mut w).surfaces, "first the tool");
        on_page(&mut w).allow_items(ItemSet::NONE);
        esc(&mut w);
        assert!(matches!(w.question, Some(Question::Unsaved { quit: false })), "nothing is lost without asking");
        esc(&mut w);
        assert!(w.question.is_none() && on_page(&mut w).unsaved(), "back to the track");
        on_page(&mut w).undo(true);
        esc(&mut w);
        assert!(matches!(w.page, Page::Library(_)) && w.asks.is_empty());
        w.page = Page::Files(Folder { dir: PathBuf::new(), typed: String::new(), dirs: Vec::new(), files: Vec::new() });
        esc(&mut w);
        assert!(matches!(w.page, Page::Library(_)));
        esc(&mut w);
        assert!(matches!(w.asks[..], [Ask::Leave]), "and out to the menu");
    }

    #[test]
    fn only_models_and_shared_tracks_are_offered() {
        assert!(usable(Path::new("a/B.GLB")) && usable(Path::new("x.otm3d")));
        assert!(!usable(Path::new("x.gltf")) && !usable(Path::new("glb")));
    }
}
