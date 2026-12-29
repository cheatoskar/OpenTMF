//! What the editor does for [`Placing`]: input, picture, saving and the way to a test drive with the rules of the track.

use std::path::PathBuf;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use tmf_modes::objects::Spot;
use tmf_place::{Text, Tool, heading_of};
use tmf_render::DynamicObject;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::KeyCode;

use crate::pieces::OwnBlocks;
use crate::placing::{Act, BarTile, Placing};
use crate::toolbox::Tab;
use crate::ui::UiAction;
use crate::{App, preview, view};

/// A drive the host does as a race of its own: the drive of the editor knows no added rules and no countdown.
#[derive(Clone, Debug, PartialEq)]
pub struct DriveAsk {
    /// The track as it is now, a file of its own.
    pub track: PathBuf,
    pub players: usize,
    /// The run that validates the track, from its start and with the countdown. A test drive starts at once.
    pub validate: bool,
    /// The car starts on the ground under this place.
    pub from: Option<Spot>,
}

/// The tile of the bar a digit stands for; 0 is the tenth.
pub(crate) fn digit(code: KeyCode) -> Option<usize> {
    use KeyCode::{Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9};
    [Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0].iter().position(|k| *k == code)
}

impl App {
    /// For the track as it was opened.
    pub(crate) fn begin_placing(&mut self) {
        let blocks_only = !crate::MODS || self.state.simple.is_some() || self.state.puzzle.is_some() || self.replay.is_some() || self.painter_only;
        self.placing = if blocks_only {
            None
        } else {
            Placing::begin(self.args.objects, self.state.map.challenge.mode_text().map_err(|e| e.to_string()))
        };
        self.view.set_keep_shapes(self.placing.is_some());
    }

    fn placing_open(&self) -> bool {
        self.placing.as_ref().is_some_and(|p| p.open) && self.drive.is_none()
    }

    /// The blocks' own cursor is away while objects are placed.
    pub(crate) fn hides_cursor(&self) -> bool {
        self.placing_open() || self.pieces_open()
    }

    /// Before the interface of the frame.
    pub(crate) fn placing_frame(&mut self) {
        let shapes = self.view.take_shapes();
        if let Some(p) = self.placing.as_mut() {
            if let Some(s) = shapes {
                p.blocks_changed(s);
            }
            p.poll();
        }
        self.aim_placing();
    }

    fn aim_placing(&mut self) {
        let free = self.drive.is_none() && self.pointer_inside && !self.alt() && !self.held.drag.active();
        let ray = self.gfx.as_ref().filter(|g| free && !g.overlay.over_ui()).and_then(|g| {
            let (w, h) = g.size();
            Some(view::pixel_ray(&self.cam.camera(g.aspect()), self.mouse_px?, [w as f32, h as f32]))
        });
        let ahead = self.cam.target - self.cam.eye();
        if let Some(p) = self.placing.as_mut().filter(|p| p.open) {
            p.point(ray, heading_of(ahead));
        }
    }

    /// Brings the text of the track in line with the objects.
    pub(crate) fn sync_objects(&mut self) {
        let Some(p) = self.placing.as_mut() else { return };
        if let Some(text) = p.take_text()
            && let Err(e) = self.state.set_mode_text(text.as_deref())
        {
            p.say(e);
        }
    }

    /// Names over the things in window pixels.
    pub(crate) fn object_labels(&self) -> Vec<([f32; 2], Text)> {
        let Some(p) = self.placing.as_ref().filter(|p| p.open) else { return Vec::new() };
        let eye = self.cam.eye();
        let all = p.labels().into_iter().filter(|(at, _)| at.distance(eye) < 1500.0);
        all.filter_map(|(at, text)| Some((self.on_screen(at)?, text))).collect()
    }

    /// In window pixels.
    pub(crate) fn on_screen(&self, at: Vec3) -> Option<[f32; 2]> {
        let g = self.gfx.as_ref()?;
        let (w, h) = g.size();
        let cam = self.cam.camera(g.aspect());
        let v = cam.proj * cam.view * at.extend(1.0);
        let ndc = (v.w > 0.1).then(|| v.truncate() / v.w)?;
        Some([(ndc.x + 1.0) * 0.5 * w as f32, (1.0 - ndc.y) * 0.5 * h as f32])
    }

    pub(crate) fn draw_placed(&self, out: &mut Vec<DynamicObject>) {
        let (Some(p), Some(g)) = (&self.placing, &self.gfx) else { return };
        let (mut solid, mut glass) = p.picture_without(!self.models.surfaces().is_empty(), |o, look| self.models.draw(o, look, out));
        out.extend_from_slice(self.models.surfaces());
        // The piece that is being cut has those of the preview.
        let own = self.pieces.as_ref().filter(|o| !o.previewed().is_empty()).map(OwnBlocks::doors);
        for d in own.as_deref().unwrap_or(p.doors()) {
            if !self.models.draw(d, tmf_place::Look::Placed, out) {
                tmf_place::shape(&tmf_place::Item::Object(*d), tmf_place::Look::Placed, &mut solid, &mut glass);
            }
        }
        for d in self.pieces.as_ref().map_or(Vec::new(), OwnBlocks::coming_doors) {
            tmf_place::shape(&tmf_place::Item::Object(d), tmf_place::Look::Coming, &mut solid, &mut glass);
        }
        if let (true, Some(clip), Some(m)) = (self.region.pasting && self.region_active(), &self.state.clipboard, self.paste_motion()) {
            for i in clip.carried.items.iter().map(|i| m.item(i)) {
                if !matches!(&i, tmf_place::Item::Object(o) if self.models.draw(o, tmf_place::Look::Coming, out)) {
                    tmf_place::shape(&i, tmf_place::Look::Coming, &mut solid, &mut glass);
                }
            }
        }
        // The shapes stand on the middle of their foot, the helper cube on its corner.
        let corner = Mat4::from_translation(Vec3::new(-0.5, 0.0, -0.5));
        for (mesh, boxes) in [(g.helpers.cube, solid), (g.helpers.glass, glass)] {
            out.extend(boxes.into_iter().map(|(at, tint)| DynamicObject { mesh, transform: at * corner, tint }));
        }
    }

    /// `true`: the event was for the objects.
    pub(crate) fn placing_event(&mut self, event: &WindowEvent, over_ui: bool) -> bool {
        if !self.placing_open() {
            return false;
        }
        let alt = self.alt();
        // The pointer may have moved since the last picture.
        if !over_ui && matches!(event, WindowEvent::MouseInput { .. }) {
            self.aim_placing();
        }
        let Some(p) = self.placing.as_mut() else { return false };
        match event {
            // Also ends over a panel; the camera drag of the editor ends with the same event.
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
                p.release();
                false
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } if !over_ui && !alt => {
                match button {
                    MouseButton::Left => p.placer.press(),
                    MouseButton::Right => p.turn(45.0),
                    _ => {}
                }
                true
            }
            WindowEvent::MouseWheel { delta, .. } if !over_ui && !alt => {
                let up = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    MouseScrollDelta::PixelDelta(d) => d.y as f32,
                };
                if up != 0.0 {
                    self.cam.zoom_step(up > 0.0);
                }
                true
            }
            WindowEvent::Focused(false) => {
                p.placer.cancel();
                false
            }
            _ => false,
        }
    }

    /// A key press while objects are placed; `true`: not for the blocks. Their keys rest, so that no block changes unseen.
    pub(crate) fn placing_key(&mut self, code: KeyCode) -> bool {
        if !self.placing_open() {
            return false;
        }
        let (ctrl, shift) = (self.mods.control_key(), self.mods.shift_key());
        let turn = if shift { 45.0 } else { 5.0 };
        let Some(p) = self.placing.as_mut() else { return false };
        match code {
            KeyCode::KeyZ if ctrl => self.undo_step(!shift),
            KeyCode::KeyY if ctrl => self.undo_step(false),
            KeyCode::KeyU => self.undo_step(true),
            KeyCode::KeyR => self.undo_step(false),
            KeyCode::KeyB if !ctrl => self.choose_tab(Tab::Area),
            KeyCode::KeyO if !ctrl => self.choose_tab(Tab::Free),
            KeyCode::KeyQ => p.turn(turn),
            KeyCode::KeyE => p.turn(-turn),
            KeyCode::NumpadAdd | KeyCode::Equal => p.widen(1.0),
            KeyCode::NumpadSubtract | KeyCode::Minus => p.widen(-1.0),
            KeyCode::PageUp | KeyCode::PageDown => p.reorder(code == KeyCode::PageDown),
            KeyCode::Delete => p.delete(),
            KeyCode::Escape => p.escape(),
            KeyCode::KeyP => {
                p.placer.cancel();
                p.open = false;
            }
            KeyCode::Backquote => p.leave(),
            KeyCode::KeyS | KeyCode::KeyG | KeyCode::Comma | KeyCode::F5 | KeyCode::Numpad2 | KeyCode::Numpad4 | KeyCode::Numpad6 | KeyCode::Numpad8 => return false,
            _ => match digit(code).filter(|_| !ctrl).and_then(|n| p.bar().get(n).copied()) {
                Some(BarTile::Tile(t)) => p.take(t),
                Some(BarTile::Folder(g)) => p.inside = Some(g),
                None => {}
            },
        }
        true
    }

    /// Bar buttons that mean the objects while they are placed, and those the objects have a say in; `true`: done.
    pub(crate) fn placing_action(&mut self, a: &UiAction) -> bool {
        let open = self.placing_open();
        // What follows may write the track.
        self.sync_objects();
        let Some(p) = self.placing.as_mut() else { return false };
        match a {
            // Never without a word: what is not finished would be missing in the file.
            UiAction::Save | UiAction::QuitKeep => match p.unfinished() {
                Some(why) => p.say(Text::new("Not saved. %1").and(why)),
                None => return false,
            },
            // The arrow leads from the objects back to the block pages.
            UiAction::FolderUp if open => p.leave(),
            // These work on blocks: the objects make room for them.
            UiAction::Underground | UiAction::Entry(_) | UiAction::Block(_) | UiAction::ToggleErase | UiAction::ToggleSkin | UiAction::ToggleTestMode if open => {
                p.placer.cancel();
                p.open = false;
                return false;
            }
            UiAction::Objects(act) => self.placing_act(*act),
            UiAction::Region(act) => self.region_act(*act),
            _ => return false,
        }
        true
    }

    fn placing_act(&mut self, act: Act) {
        let Some(p) = self.placing.as_mut() else { return };
        match act {
            Act::Open(on) => {
                p.placer.set_tool(Tool::Select);
                p.open = on && p.offered();
                p.inside = None;
                if p.open {
                    self.unmark(crate::region_run::Mark::Off);
                    self.close_block_tools();
                }
            }
            Act::Turn(degrees) => p.turn(degrees),
            Act::Widen(metres) => p.widen(metres),
            Act::Order(later) => p.reorder(later),
            Act::Delete => p.delete(),
            Act::Check => p.check(),
            Act::Tool(t) => p.placer.set_tool(t),
            Act::Tile(t) => p.take(t),
            Act::Group(g) => p.inside = Some(g),
            Act::Grid => {
                let start = self.start_spot();
                if let Some(p) = self.placing.as_mut() {
                    p.grid(start);
                }
            }
            Act::Allow(set) => {
                p.allowed = set;
                p.commit();
            }
            Act::Collide(on) => p.set_need("collision", on),
            Act::PortalsForAll(on) => p.set_need("portal", on),
            Act::Players(n) => p.players = n,
            // Several players only drive in the host, also without added rules on the track.
            Act::Drive if self.args.host_drives && p.players > 1 => {
                let players = p.players;
                if let Err(why) = self.ask_drive(players, false, None) {
                    self.say(why);
                }
            }
            Act::Drive => self.handle_action(UiAction::TestDrive),
            Act::Show(i) => self.show_object(i),
            Act::ShowLost => {
                if let Some(i) = p.first_lost() {
                    self.show_object(i);
                }
            }
            Act::DeleteLost => p.delete_lost(),
            Act::CloseNotice => p.notice = None,
            Act::Ground(g) => p.set_ground(g),
        }
    }

    /// The tools for blocks make room for those of the added things.
    pub(crate) fn close_block_tools(&mut self) {
        self.state.erase = false;
        self.state.skin_tool = false;
        self.state.area = None;
        self.state.copy_anchor = None;
        self.test_mode = false;
        self.select_mode = false;
        self.taking = false;
        if self.underground {
            self.underground = false;
            self.view.set_hide_terrain(false);
        }
    }

    fn show_object(&mut self, index: usize) {
        let Some(p) = self.placing.as_mut() else { return };
        let Some(at) = p.placer.plan.items().get(index).map(tmf_place::Item::ground) else { return };
        if p.offered() {
            p.open = true;
            p.placer.set_tool(Tool::Select);
            p.placer.selected = Some(index);
        }
        self.cam.target = at;
        self.cam.distance = self.cam.distance.min(80.0);
        self.clamp_target();
    }

    /// Where the car stands before the start, from the loaded simulation of this very track.
    fn start_spot(&mut self) -> Option<Spot> {
        let revision = self.state.revision;
        let car = self.sim.as_mut().filter(|s| s.0 == revision)?.1.restart().ok()?.car;
        Some(Spot { ground: car.position, heading: heading_of(Quat::from_array(car.rotation) * Vec3::Z) })
    }

    /// The track has nothing the original does not know; the rest only works in a race of the host.
    fn is_plain(&self) -> bool {
        let c = &self.state.map.challenge;
        matches!(c.mode_text(), Ok(None)) && matches!(c.pieces(), Ok(None))
    }

    /// `from`: another place than the start. The original starts at once and without a countdown.
    pub(crate) fn test_drive(&mut self, from: Option<Spot>) -> Result<(), String> {
        if self.args.host_drives && !self.is_plain() {
            let players = self.placing.as_ref().map_or(1, |p| p.players);
            return self.ask_drive(players, false, from);
        }
        self.drive_record = false;
        self.drive_from = from;
        self.try_start_drive().map(|_| ())
    }

    /// A normal race, whose time becomes that of the author.
    pub(crate) fn validation_run(&mut self) -> Result<(), String> {
        if self.args.host_drives && self.state.puzzle.is_none() {
            return self.ask_drive(1, true, None);
        }
        if !self.is_plain() {
            self.say("This track can only be validated in the editor of the game window.".into());
            return Ok(());
        }
        self.drive_record = true;
        self.drive_from = None;
        self.try_start_drive().map(|_| ())
    }

    fn ask_drive(&mut self, players: usize, validate: bool, from: Option<Spot>) -> Result<(), String> {
        if !self.state.map.is_complete(&self.state.cat) {
            self.say("The track needs a start and a finish first.".into());
            return Ok(());
        }
        let dir = preview::work_dir();
        let track = dir.join(format!("Objects-{}.Challenge.Gbx", std::process::id()));
        let bytes = self.state.file_bytes()?;
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&track, bytes)).map_err(|e| e.to_string())?;
        self.host_drive = Some((self.state.revision, validate));
        self.drive_ask = Some(DriveAsk { track, players, validate, from });
        Ok(())
    }

    /// The best time of the runs the host did for the last [`DriveAsk`]; `None`: nobody reached the finish.
    pub fn driven(&mut self, best_ms: Option<u32>) {
        if let (Some((revision, true)), Some(ms)) = (self.host_drive.take(), best_ms)
            && revision == self.state.revision
        {
            self.state.set_author_time(ms);
            // As after a run of our own: only the info field shows it.
            self.state.status.clear();
        }
    }

    /// The top of the cell under the cursor, looking where the cursor does.
    pub(crate) fn cursor_spot(&self) -> Spot {
        let c = self.state.cursor;
        let top = crate::cell_center(&self.state, [c.cell[0], c.cell[1] + 1, c.cell[2]]);
        Spot { ground: top.to_array(), heading: (360.0 - 90.0 * f32::from(c.dir as u8)) % 360.0 }
    }

    /// The host drives this and calls [`App::resume`] afterwards.
    pub fn take_drive_ask(&mut self) -> Option<DriveAsk> {
        self.drive_ask.take()
    }

    /// Back from a drive in the host; the window may have another size now.
    pub fn resume(&mut self, size: (u32, u32)) {
        self.held = crate::Held::default();
        self.mods = winit::keyboard::ModifiersState::empty();
        self.pointer_inside = false;
        self.last_frame = std::time::Instant::now();
        if let Some(g) = self.gfx.as_mut() {
            g.resize(size.0, size.1);
        }
    }

    /// Why a drive did not start.
    pub fn say(&mut self, why: String) {
        match self.placing.as_mut() {
            Some(p) => p.say(why),
            None => self.state.status = why,
        }
    }
}

/// Collected by the composer for [`crate::placing`].
#[derive(Default)]
pub(crate) struct Kept {
    pub on: bool,
    pub shapes: Vec<crate::placing::Shape>,
    /// By number of the material: its group.
    pub groups: Vec<u32>,
    pub whole: bool,
}

impl Kept {
    pub fn add(&mut self, mesh: &Arc<tmf_scene::Mesh>, at: Mat4, material: u32) {
        if self.on {
            self.shapes.push((mesh.clone(), at, material));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Args, placing};
    use tmf_editor::Dir;

    fn put(app: &mut App, name: &str, cell: [i32; 3]) {
        assert!(app.state.toolbar.select_name(name), "{name}");
        app.state.set_cursor(cell);
        app.state.place().unwrap();
    }

    fn straight(host_drives: bool) -> App {
        let mut app = App::new(Args { objects: placing::Tools::ALL, host_drives, ..Args::default() }).unwrap();
        app.state.cursor.dir = Dir::North;
        put(&mut app, "StadiumRoadMainStartLine", [16, 1, 8]);
        put(&mut app, "StadiumRoadMain", [16, 1, 9]);
        put(&mut app, "StadiumRoadMainFinishLine", [16, 1, 10]);
        app
    }

    #[test]
    #[ignore = "needs the game packs"]
    fn the_host_drives_the_validation_and_what_only_it_can_drive() {
        let mut app = straight(true);
        app.handle_action(UiAction::TestDrive);
        assert!(app.take_drive_ask().is_none(), "a plain track is driven here, at once");
        app.handle_action(UiAction::Validate);
        let ask = app.take_drive_ask().unwrap();
        assert!(ask.validate && ask.players == 1 && ask.from.is_none() && ask.track.is_file());
        app.driven(None);
        assert!(!app.state.is_validated(), "nobody reached the finish");
        app.handle_action(UiAction::Validate);
        app.driven(Some(5470));
        assert!(app.state.is_validated() && app.state.map.challenge.parameters.author_time == 5470);
        assert!(app.placing.as_ref().unwrap().notice.is_none());

        // The drivers' portals change the track: the old time is void, and every drive is the host's.
        app.handle_action(UiAction::Objects(Act::PortalsForAll(true)));
        app.handle_action(UiAction::TestDrive);
        assert!(!app.state.is_validated());
        let ask = app.take_drive_ask().unwrap();
        assert!(!ask.validate);
        let text = tmf_editor::mode_chunk::read(&std::fs::read(&ask.track).unwrap()).unwrap().unwrap();
        assert!(tmf_modes::objects::Course::parse(&text).unwrap().modes().eq(["portal"]), "{text}");
        app.driven(Some(4000));
        assert!(!app.state.is_validated(), "a test drive validates nothing");
        app.handle_action(UiAction::Validate);
        put(&mut app, "StadiumRoadMain", [4, 1, 4]);
        app.driven(Some(4000));
        assert!(!app.state.is_validated(), "of a track that is not this one any more");

        let mut app = straight(false);
        app.handle_action(UiAction::Objects(Act::PortalsForAll(true)));
        app.handle_action(UiAction::Validate);
        assert!(app.take_drive_ask().is_none() && !app.drive_requested && app.placing.as_ref().unwrap().notice.is_some(), "nobody here can drive it as it is");
    }

    #[test]
    #[ignore = "needs the game packs"]
    fn a_car_from_the_cursor_looks_where_a_start_there_would() {
        for dir in [Dir::North, Dir::East, Dir::South, Dir::West] {
            let mut app = App::new(Args::default()).unwrap();
            app.state.cursor.dir = dir;
            put(&mut app, "StadiumRoadMainStartLine", [16, 1, 16]);
            app.request_sim();
            let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !app.sim.as_ref().is_some_and(|s| s.0 == app.state.revision) && std::time::Instant::now() < end {
                app.pump_sim(Some(std::time::Duration::from_millis(100)));
            }
            let (here, start) = (app.cursor_spot(), app.start_spot().unwrap());
            let off = (here.heading - start.heading).rem_euclid(360.0);
            assert!(off.min(360.0 - off) < 1.0, "{dir:?}: {} and {}", here.heading, start.heading);
            let sim = app.sim.take().unwrap().1;
            let car = crate::drive::Drive::from_spot(sim, &here).unwrap().snapshot().car;
            assert!((car.position[1] - start.ground[1]).abs() < 0.2, "{dir:?}: {:?}, the start is at {:?}", car.position, start.ground);
        }
    }
}
