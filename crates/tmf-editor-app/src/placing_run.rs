//! What the editor does for [`Placing`]: input, picture, saving and the way to a test drive with the rules of the track.

use std::path::PathBuf;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use tmf_modes::objects::Spot;
use tmf_place::{Text, Tool, heading_of};
use tmf_render::DynamicObject;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::KeyCode;

use crate::placing::{Act, Placing};
use crate::ui::UiAction;
use crate::{App, preview, view};

/// A test drive the editor cannot do itself, because its own drive knows no added rules.
#[derive(Clone, Debug, PartialEq)]
pub struct DriveAsk {
    /// The track as it is now, a file of its own.
    pub track: PathBuf,
    pub players: usize,
}

impl App {
    /// For the track as it was opened.
    pub(crate) fn begin_placing(&mut self) {
        let blocks_only = self.state.simple.is_some() || self.state.puzzle.is_some() || self.replay.is_some() || self.painter_only;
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
        self.placing_open()
    }

    /// Before the interface of the frame.
    pub(crate) fn placing_frame(&mut self) {
        let shapes = self.view.take_shapes();
        let free = self.drive.is_none() && self.pointer_inside && !self.alt() && !self.held.drag.active();
        let ray = self.gfx.as_ref().filter(|g| free && !g.overlay.over_ui()).and_then(|g| {
            let (w, h) = g.size();
            Some(view::pixel_ray(&self.cam.camera(g.aspect()), self.mouse_px?, [w as f32, h as f32]))
        });
        let ahead = self.cam.target - self.cam.eye();
        let Some(p) = self.placing.as_mut() else { return };
        if let Some(s) = shapes {
            p.blocks_changed(s);
        }
        p.poll();
        if p.open {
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
        let (Some(p), Some(g)) = (self.placing.as_ref().filter(|p| p.open), self.gfx.as_ref()) else { return Vec::new() };
        let (w, h) = g.size();
        let cam = self.cam.camera(g.aspect());
        let eye = self.cam.eye();
        let all = p.labels().into_iter().filter(|(at, _)| at.distance(eye) < 1500.0);
        all.filter_map(|(at, text)| {
            let v = cam.proj * cam.view * at.extend(1.0);
            let ndc = (v.w > 0.1).then(|| v.truncate() / v.w)?;
            Some(([(ndc.x + 1.0) * 0.5 * w as f32, (1.0 - ndc.y) * 0.5 * h as f32], text))
        })
        .collect()
    }

    pub(crate) fn draw_placed(&self, out: &mut Vec<DynamicObject>) {
        let (Some(p), Some(g)) = (&self.placing, &self.gfx) else { return };
        let (solid, glass) = p.picture();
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
            KeyCode::KeyZ if ctrl => p.undo(!shift),
            KeyCode::KeyY if ctrl => p.undo(false),
            KeyCode::KeyU => p.undo(true),
            KeyCode::KeyR => p.undo(false),
            KeyCode::KeyQ => p.turn(turn),
            KeyCode::KeyE => p.turn(-turn),
            KeyCode::NumpadAdd | KeyCode::Equal => p.widen(1.0),
            KeyCode::NumpadSubtract | KeyCode::Minus => p.widen(-1.0),
            KeyCode::PageUp | KeyCode::PageDown => p.reorder(code == KeyCode::PageDown),
            KeyCode::Delete => p.delete(),
            KeyCode::Escape => p.escape(),
            KeyCode::Backquote => {
                p.placer.cancel();
                p.open = false;
            }
            KeyCode::Digit1 | KeyCode::Digit2 | KeyCode::Digit3 | KeyCode::Digit4 | KeyCode::Digit5 | KeyCode::Digit6 | KeyCode::Digit7 if !ctrl => {
                let keys = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7];
                let tool = keys.iter().position(|k| *k == code).and_then(|n| p.tools.objects().get(n).copied());
                if let Some(t) = tool {
                    p.placer.set_tool(t);
                }
            }
            KeyCode::KeyS | KeyCode::KeyG | KeyCode::Comma | KeyCode::F5 | KeyCode::Numpad2 | KeyCode::Numpad4 | KeyCode::Numpad6 | KeyCode::Numpad8 => return false,
            _ => {}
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
            UiAction::Undo if open => p.undo(true),
            UiAction::Redo if open => p.undo(false),
            // Never without a word: what is not finished would be missing in the file.
            UiAction::Save | UiAction::QuitKeep => match p.unfinished() {
                Some(why) => p.say(Text::new("Not saved. %1").and(why)),
                None => return false,
            },
            UiAction::TestDrive if self.args.host_drives && p.has_modes() => self.ask_drive(),
            UiAction::Validate => {
                if p.has_modes() {
                    p.say("The author time is driven without the objects of the track.");
                }
                return false;
            }
            // The arrow leads from the objects back to the block pages.
            UiAction::FolderUp if open => {
                p.placer.cancel();
                p.open = false;
            }
            // These work on blocks: the objects make room for them.
            UiAction::Underground | UiAction::Entry(_) | UiAction::Block(_) | UiAction::ToggleErase | UiAction::ToggleSkin | UiAction::ToggleTestMode if open => {
                p.placer.cancel();
                p.open = false;
                return false;
            }
            UiAction::Objects(act) => self.placing_act(*act),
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
                if p.open {
                    self.state.erase = false;
                    self.state.skin_tool = false;
                    self.state.area = None;
                    self.state.copy_anchor = None;
                    self.test_mode = false;
                    self.select_mode = false;
                    if self.underground {
                        self.underground = false;
                        self.view.set_hide_terrain(false);
                    }
                }
            }
            Act::Undo(back) => p.undo(back),
            Act::Check => p.check(),
            Act::Tool(t) => p.placer.set_tool(t),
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
            Act::Collide(on) => p.set_collide(on),
            Act::Players(n) => p.players = n,
            // Several players only drive in the host, also without added rules on the track.
            Act::Drive if self.args.host_drives && p.players > 1 => self.ask_drive(),
            Act::Drive => self.handle_action(UiAction::TestDrive),
            Act::Show(i) => self.show_object(i),
            Act::ShowLost => {
                if let Some(i) = p.first_lost() {
                    self.show_object(i);
                }
            }
            Act::DeleteLost => p.delete_lost(),
            Act::CloseNotice => p.notice = None,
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

    fn ask_drive(&mut self) {
        let ready = if self.state.map.is_complete(&self.state.cat) {
            let dir = preview::work_dir();
            let track = dir.join("Objects.Challenge.Gbx");
            let written = self.state.file_bytes().and_then(|b| std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&track, b)).map_err(|e| e.to_string()));
            written.map(|()| track).map_err(Text::from)
        } else {
            Err(Text::new("The track needs a start and a finish first."))
        };
        let Some(p) = self.placing.as_mut() else { return };
        match ready {
            Ok(track) => self.drive_ask = Some(DriveAsk { track, players: p.players }),
            Err(why) => p.say(why),
        }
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
        if let Some(p) = self.placing.as_mut() {
            p.say(why);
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
