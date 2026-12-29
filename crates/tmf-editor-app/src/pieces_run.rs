//! What the editor does for [`OwnBlocks`]: input, picture and the bytes in the track.

use std::collections::HashMap;

use glam::Vec3;
use tmf_render::{DynamicMeshId, DynamicObject};
use tmf_track3d::pieces::{GameBlock, Pose, Shape};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::KeyCode;

use crate::cutting;
use crate::pieces::{Act, Axis, OwnBlocks, OwnTile, icon_key};
use crate::placing::Placing;
use crate::placing_run::digit;
use crate::state::{EditorState, Entry};
use crate::toolbox::Tab;
use crate::ui::UiAction;
use crate::{App, icons, view};

/// What the renderer holds of the own blocks.
#[derive(Default)]
pub(crate) struct Shown {
    /// Scene loads of the renderer the numbers belong to.
    loads: u64,
    generation: u64,
    /// By model and number of its mesh.
    ids: HashMap<(u128, usize), Option<DynamicMeshId>>,
    pub objects: Vec<DynamicObject>,
    /// The model in the hand, or the block an opening is cut into.
    pub ghost: Vec<DynamicObject>,
    /// Meshes that take the shape of that block again and again, by the path of their material.
    pub changing: Vec<(String, DynamicMeshId)>,
    /// The shapes they have.
    pub changed: Vec<u128>,
}

const CHOSEN: [f32; 3] = [0.5, 0.42, 0.0];
const COMING: [f32; 3] = [0.1, 0.45, 0.1];

/// The block chosen in the bar, if it can stand anywhere: starts, checkpoints and finishes would be without their
/// function, the ground has no shape of its own.
fn free_block(st: &EditorState, env: &str) -> Option<GameBlock> {
    let i = st.cat.get(st.toolbar.selected()?)?;
    let free = i.waypoint == tmf_editor::catalog::WaypointType::None && !i.is_terrain();
    free.then(|| GameBlock { environment: env.to_string(), name: i.name.clone(), variant: 0, ground: !i.has_air() })
}

impl App {
    /// For the track as it was opened.
    pub(crate) fn begin_pieces(&mut self) {
        if !crate::MODS {
            return;
        }
        let blocks_only = self.state.simple.is_some() || self.state.puzzle.is_some() || self.painter_only;
        let offered = self.args.objects.any() && !blocks_only && self.replay.is_none();
        #[cfg(feature = "fv")]
        if let Some(p) = &self.packs {
            tmf_track3d::pieces::probe::set_packs(p);
        }
        let data = self.state.map.challenge.pieces().map_err(|e| e.to_string());
        self.pieces = OwnBlocks::begin(offered, data, tmf_paths::models_dir());
        self.pieces_shown = Default::default();
        self.view.set_tunnels(Vec::new());
        self.pieces_icons();
    }

    /// Pictures of the models for the bar.
    fn pieces_icons(&mut self) {
        let (Some(o), Some(g)) = (&self.pieces, self.gfx.as_mut()) else { return };
        let side = tmf_track3d::pieces::folder::ICON_SIDE;
        let new = o.entries.iter().filter(|e| !g.overlay.has_icon(&e.key()));
        let mut new: Vec<_> = new.map(|e| (icon_key(e.id()), icons::Icon { width: side, height: side, rgba: e.ready.icon.to_vec() })).collect();
        new.extend(o.cubes.all.iter().filter(|c| !g.overlay.has_icon(&c.key)).map(|c| (c.key.clone(), icons::Icon { width: side, height: side, rgba: c.icon.to_vec() })));
        g.overlay.set_icons(new);
    }

    pub(crate) fn pieces_open(&self) -> bool {
        self.pieces.as_ref().is_some_and(|o| o.open) && self.drive.is_none()
    }

    pub(crate) fn pieces_ray(&self) -> Option<(Vec3, Vec3)> {
        let free = self.drive.is_none() && self.pointer_inside && !self.alt() && !self.held.drag.active();
        let g = self.gfx.as_ref().filter(|g| free && !g.overlay.over_ui())?;
        let (w, h) = g.size();
        Some(view::pixel_ray(&self.cam.camera(g.aspect()), self.mouse_px?, [w as f32, h as f32]))
    }

    /// Before the interface of the frame.
    pub(crate) fn pieces_frame(&mut self) {
        let ray = if self.pieces_open() { self.pieces_ray() } else { None };
        let Some(o) = self.pieces.as_mut() else { return };
        if o.open {
            o.block = free_block(&self.state, &self.env);
        }
        let news = o.poll() | o.cubes.poll();
        if o.open
            && let Some(p) = &self.placing
        {
            o.point(ray, &p.placer.world);
        }
        if news {
            self.pieces_icons();
        }
        self.cut_frame();
    }

    /// Brings the track in line with the list.
    pub(crate) fn sync_pieces(&mut self) {
        let Some(o) = self.pieces.as_mut() else { return };
        let Some(data) = o.take_bytes() else { return };
        let any = data.is_some();
        if let Err(e) = self.state.set_pieces(data) {
            o.notice = Some(e.into());
        } else if let Some(p) = self.placing.as_mut() {
            p.set_own_blocks(any);
            p.set_doors(tmf_track3d::pieces::doors::gates(&o.pieces));
        }
    }

    /// Hands new models to the renderer and puts everything where it stands.
    pub(crate) fn show_pieces(&mut self) {
        let Some(src) = self.textures.get() else { return };
        let coming = self.paste_motion().filter(|_| self.region.pasting && self.region_active());
        let (Some(o), Some(g)) = (&self.pieces, self.gfx.as_mut()) else { return };
        let (s, view) = (&mut self.pieces_shown, &mut self.view);
        s.ghost.clear();
        if !self.decoration_loaded && self.lit.is_none() {
            return;
        }
        if s.loads != g.loads {
            *s = Shown { loads: g.loads, ..Default::default() };
        }
        if s.generation != o.generation {
            view.set_tunnels(tmf_track3d::pieces::dig::tunnels(&o.pieces));
        }
        let mut put = |shape: &Shape, pose: &Pose, out: &mut Vec<DynamicObject>| {
            for (n, i) in shape.visual.instances.iter().enumerate() {
                let id = *s.ids.entry((shape.file.id, n)).or_insert_with(|| {
                    let material = shape.visual.materials.get(i.material as usize)?;
                    view.add_piece_mesh(&mut g.scene, src.as_ref(), shape.visual.meshes.get(i.mesh as usize)?, material)
                });
                out.extend(id.map(|mesh| DynamicObject { mesh, transform: pose.matrix(), tint: [1.0; 4] }));
            }
        };
        if s.generation != o.generation {
            s.generation = o.generation;
            s.objects.clear();
            let preview = o.previewed();
            for (_, p) in o.pieces.list.iter().enumerate().filter(|(i, _)| !preview.contains(i)) {
                if let Some(shape) = o.shapes().get(p.model) {
                    put(shape, &p.pose, &mut s.objects);
                }
            }
        }
        if o.open
            && let (Some(e), Some(pose)) = (o.held.and_then(|h| o.entry(h)), o.held_pose())
        {
            put(&e.ready.shape, &pose, &mut s.ghost);
        }
        if let (Some(m), Some(clip)) = (coming, &self.state.clipboard) {
            for (_, shape, p) in &clip.carried.pieces {
                put(shape, &m.piece(p).pose, &mut s.ghost);
            }
        }
        self.show_cut();
    }

    /// The boxes around the chosen piece and the one that is coming.
    pub(crate) fn draw_piece_boxes(&self, out: &mut Vec<DynamicObject>) {
        let (Some(o), Some(g)) = (self.pieces.as_ref().filter(|_| self.pieces_open()), &self.gfx) else { return };
        let chosen = o.selected_piece().and_then(|p| Some((o.shapes().get(p.model)?, p.pose, CHOSEN)));
        let held = o.held.and_then(|h| Some((&o.entry(h)?.ready.shape, o.held_pose()?, COMING)));
        let chosen = chosen.filter(|_| o.work().is_none());
        let eye = self.cam.eye();
        let px = 2.0 * (self.cam.fov_y_deg.to_radians() * 0.5).tan() / g.size().1.max(1) as f32;
        let mut line = |a: Vec3, b: Vec3, [r, gr, bl]: [f32; 3]| {
            let width = 1.8 * px * eye.distance((a + b) * 0.5);
            out.push(DynamicObject { mesh: g.helpers.quad, transform: view::line_transform(a, b, eye, width), tint: [r, gr, bl, 1.0] });
        };
        for (a, b) in o.work().map_or(Vec::new(), |w| w.lines()) {
            line(a, b, COMING);
        }
        for (shape, pose, colour) in chosen.into_iter().chain(held) {
            let m = pose.matrix();
            let corner = |k: usize| m.transform_point3(Vec3::from_array(std::array::from_fn(|i| if k >> i & 1 == 0 { shape.lo[i] } else { shape.hi[i] })));
            for k in 0..8usize {
                for axis in [1, 2, 4].into_iter().filter(|a| k & a == 0) {
                    line(corner(k), corner(k | axis), colour);
                }
            }
        }
    }

    /// Whole pieces for the picture; empty while the lit scene shows them itself.
    pub(crate) fn piece_objects(&self) -> &[DynamicObject] {
        if self.lit.is_some() || self.painter.is_some() { &[] } else { &self.pieces_shown.objects }
    }

    /// `true`: the event was for the own blocks.
    pub(crate) fn pieces_event(&mut self, event: &WindowEvent, over_ui: bool) -> bool {
        if let WindowEvent::DroppedFile(file) = event {
            if self.drive.is_some() || !self.pieces.as_ref().is_some_and(OwnBlocks::can_edit) {
                return false;
            }
            if !self.pieces_open() {
                self.handle_action(UiAction::Own(Act::List(true)));
            }
            if let Some(o) = self.pieces.as_mut() {
                o.take_file(file);
            }
            return true;
        }
        if !self.pieces_open() {
            return false;
        }
        let (alt, shift, ctrl, ray) = (self.alt(), self.mods.shift_key(), self.mods.control_key(), self.pieces_ray());
        if let WindowEvent::MouseInput { state, button: MouseButton::Left, .. } = event
            && self.cut_click(*state == ElementState::Pressed && !over_ui && !alt)
        {
            return true;
        }
        let world = self.placing.as_ref().map(|p| &p.placer.world);
        let Some(o) = self.pieces.as_mut() else { return false };
        match event {
            // Also ends over a panel; the camera drag of the editor ends with the same event.
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
                o.release();
                false
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } if !over_ui && !alt => {
                match (button, world) {
                    (MouseButton::Left, Some(w)) => {
                        o.point(ray, w);
                        o.press(ray, w);
                    }
                    (MouseButton::Right, _) => o.turn(Axis::Turn, 1.0, shift),
                    _ => {}
                }
                true
            }
            WindowEvent::MouseWheel { delta, .. } if !over_ui && !alt => {
                // Some systems turn the wheel with Shift into one to the side.
                let up = match delta {
                    MouseScrollDelta::LineDelta(x, y) => x + y,
                    MouseScrollDelta::PixelDelta(d) => (d.x + d.y) as f32,
                };
                if up != 0.0 && shift {
                    o.turn(Axis::Turn, up.signum(), true);
                } else if up != 0.0 && o.has_height() {
                    o.raise(up.signum() * up.abs().round().max(1.0) * if ctrl { 0.1 } else { 1.0 });
                } else if up != 0.0 {
                    self.cam.zoom_step(up > 0.0);
                }
                true
            }
            WindowEvent::Focused(false) => {
                o.cancel();
                false
            }
            _ => false,
        }
    }

    /// A key press while own blocks are placed; `true`: not for the blocks. Their keys rest, so that no block changes unseen.
    pub(crate) fn pieces_key(&mut self, code: KeyCode) -> bool {
        if !self.pieces_open() {
            return false;
        }
        let (ctrl, shift) = (self.mods.control_key(), self.mods.shift_key());
        let Some(o) = self.pieces.as_mut() else { return false };
        match code {
            KeyCode::KeyZ if ctrl => self.undo_step(!shift),
            KeyCode::KeyY if ctrl => self.undo_step(false),
            KeyCode::KeyC if ctrl => o.copy(),
            KeyCode::KeyX if ctrl => {
                o.copy();
                o.delete();
            }
            KeyCode::KeyV if ctrl => {
                o.paste();
                self.pieces_icons();
            }
            KeyCode::KeyU => self.undo_step(true),
            KeyCode::KeyR => self.undo_step(false),
            KeyCode::KeyQ => o.turn(Axis::Turn, 1.0, shift),
            KeyCode::KeyE => o.turn(Axis::Turn, -1.0, shift),
            KeyCode::KeyI => o.turn(Axis::Tilt, 1.0, shift),
            KeyCode::KeyK => o.turn(Axis::Tilt, -1.0, shift),
            KeyCode::KeyJ => o.turn(Axis::Roll, 1.0, shift),
            KeyCode::KeyL => o.turn(Axis::Roll, -1.0, shift),
            KeyCode::PageUp | KeyCode::PageDown => {
                let step = if shift { 0.05 } else { 0.5 };
                o.raise(if code == KeyCode::PageUp { step } else { -step });
            }
            KeyCode::NumpadAdd | KeyCode::Equal => o.resize(if shift { 1.01 } else { 1.1 }),
            KeyCode::NumpadSubtract | KeyCode::Minus => o.resize(if shift { 1.0 / 1.01 } else { 1.0 / 1.1 }),
            KeyCode::KeyN => o.rules.align = !o.rules.align,
            KeyCode::KeyH => o.rules.grid = !o.rules.grid,
            KeyCode::KeyB => self.choose_tab(Tab::Area),
            KeyCode::KeyP => self.choose_tab(Tab::Objects),
            KeyCode::Delete => o.delete(),
            KeyCode::KeyT => self.pieces_act(Act::Opening(cutting::Act::Tool)),
            KeyCode::Enter | KeyCode::NumpadEnter => self.pieces_act(Act::Opening(cutting::Act::Done)),
            KeyCode::Escape => {
                if !o.escape() {
                    let bar = &mut self.state.toolbar;
                    if bar.depth > 0 { bar.up() } else { o.show(false) }
                }
            }
            KeyCode::Backquote => self.handle_action(UiAction::FolderUp),
            KeyCode::KeyO => o.show(false),
            KeyCode::Tab => {
                self.state.toolbar.step_block(if shift { -1 } else { 1 });
                self.take_chosen();
            }
            KeyCode::KeyS | KeyCode::KeyG | KeyCode::Comma | KeyCode::F5 | KeyCode::Numpad2 | KeyCode::Numpad4 | KeyCode::Numpad6 | KeyCode::Numpad8 => return false,
            _ => {
                let Some(n) = digit(code) else { return true };
                if !o.listed {
                    if let Some(e) = self.state.toolbar.entries().get(n).copied() {
                        self.handle_action(UiAction::Entry(e));
                    } else {
                        self.extra_folder(n);
                    }
                } else if !o.cubes.open {
                    match o.bar().into_iter().nth(n) {
                        Some(OwnTile::Model(n)) => o.pick(o.entries[n].id()),
                        Some(OwnTile::Folder(dir)) => o.enter(&dir),
                        Some(OwnTile::Cubes) => o.show_cubes(true),
                        None => {}
                    }
                }
            }
        }
        self.pieces_world();
        true
    }

    /// The folders behind those of the game, by the number of their tile.
    pub(crate) fn extra_folder(&mut self, n: usize) {
        let t = &self.state.toolbar;
        let Some(n) = n.checked_sub(t.categories.len()).filter(|_| t.depth == 0) else { return };
        let objects = self.placing.as_ref().is_some_and(Placing::offered);
        if objects && n == 0 {
            self.handle_action(UiAction::Objects(crate::placing::Act::Open(true)));
        } else if n == usize::from(objects) && self.pieces.as_ref().is_some_and(OwnBlocks::can_edit) {
            self.handle_action(UiAction::Own(Act::List(true)));
        }
    }

    /// The block chosen in the bar goes into the hand, or the player reads why not.
    pub(crate) fn take_chosen(&mut self) {
        let (block, chosen) = (free_block(&self.state, &self.env), self.state.toolbar.selected().is_some());
        let Some(o) = self.pieces.as_mut() else { return };
        match block {
            Some(b) => o.take_block(&b),
            None if chosen => {
                o.held = None;
                o.notice = Some("Start, checkpoints, finish and ground only work in the cells. Choose Blocks above for them.".into());
            }
            None => {}
        }
        self.pieces_icons();
    }

    /// The faces of the track are wanted while own blocks are placed.
    fn pieces_world(&mut self) {
        let open = self.pieces.as_ref().is_some_and(|o| o.open);
        if let Some(p) = self.placing.as_mut() {
            p.watched = open;
        }
    }

    /// Bar buttons that mean the own blocks while they are placed; `true`: done.
    pub(crate) fn pieces_action(&mut self, a: &UiAction) -> bool {
        // What follows may write the track.
        self.sync_pieces();
        let open = self.pieces_open();
        let Some(o) = self.pieces.as_mut() else { return false };
        match a {
            UiAction::FolderUp if open && o.cubes.open => o.show_cubes(false),
            UiAction::FolderUp if open && o.listed => {
                if !o.leave() {
                    o.list(false);
                }
            }
            UiAction::Entry(e @ Entry::Block(..)) if open => {
                self.state.toolbar.activate(*e);
                self.take_chosen();
            }
            UiAction::Block(n) if open => {
                self.state.toolbar.select_block(*n);
                self.take_chosen();
            }
            // These work on blocks or objects: the own blocks make room for them.
            UiAction::Underground | UiAction::ToggleErase | UiAction::ToggleSkin | UiAction::ToggleTestMode | UiAction::Objects(_) | UiAction::Region(_)
                if open =>
            {
                o.show(false);
                self.pieces_world();
                return false;
            }
            UiAction::Own(act) => self.pieces_act(*act),
            _ => return false,
        }
        self.pieces_world();
        true
    }

    pub fn pieces_act(&mut self, act: Act) {
        if matches!(act, Act::Open(true)) || act == Act::List(true) && !self.pieces_open() {
            // The other tools go first.
            self.handle_action(UiAction::Objects(crate::placing::Act::Open(false)));
            self.unmark(crate::region_run::Mark::Off);
            self.close_block_tools();
        }
        if act == Act::Opening(cutting::Act::Done) {
            self.cut_finish();
        }
        if let Act::Opening(cutting::Act::Tunnel(a)) = act {
            self.tunnel_act(a);
        }
        let Some(o) = self.pieces.as_mut() else { return };
        match act {
            Act::Opening(a) => o.cut_act(a),
            Act::Cubes(on) => o.show_cubes(on),
            Act::Enter(n) => {
                if let Some(OwnTile::Folder(dir)) = o.bar().get(n) {
                    o.enter(dir);
                }
            }
            Act::Cube(n) => o.take_cube(n),
            Act::Open(on) => o.show(on),
            Act::List(on) => {
                if on && !o.open {
                    o.show(true);
                }
                o.list(on);
            }
            Act::Pick(id) => o.pick(id),
            Act::Folder => {
                if let Some(f) = o.folder() {
                    let _ = std::fs::create_dir_all(f);
                    open_folder(f);
                }
            }
            Act::Block => {
                if let Some(b) = o.block.clone() {
                    o.take_block(&b);
                }
            }
            Act::Copy => o.copy(),
            Act::Duplicate => {
                o.copy();
                o.paste();
            }
            Act::Cut => {
                o.copy();
                o.delete();
            }
            Act::Paste => o.paste(),
            Act::Delete => o.delete(),
            Act::CloseNotice => o.notice = None,
        }
        self.pieces_icons();
        self.pieces_world();
    }
}

/// In the system's file manager.
fn open_folder(dir: &std::path::Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(e) = std::process::Command::new(program).arg(dir).spawn() {
        eprintln!("folder not opened: {e}");
    }
}

