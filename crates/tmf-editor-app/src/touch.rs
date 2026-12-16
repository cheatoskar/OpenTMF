//! Touch input of a phone host (tmf-android): camera gestures, the editor buttons as keys, and a hook that draws the
//! host's touch buttons over the editor frame. The gestures themselves live in the host.

use winit::keyboard::KeyCode;

use crate::App;
use crate::view::{CameraDrag, DIST_MAX, DIST_MIN};

/// Draws over the finished editor frame: device, queue, target format, encoder, target, size in pixels.
pub type PostDraw = fn(&wgpu::Device, &wgpu::Queue, wgpu::TextureFormat, &mut wgpu::CommandEncoder, &wgpu::TextureView, [u32; 2]);

static POST_DRAW: std::sync::OnceLock<PostDraw> = std::sync::OnceLock::new();

/// Installs the [`PostDraw`] hook (once per process).
pub fn set_post_draw(f: PostDraw) {
    let _ = POST_DRAW.set(f);
}

pub(crate) fn post_draw() -> Option<PostDraw> {
    POST_DRAW.get().copied()
}

/// What touches mean in the editor's current state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchContext {
    /// Building: editor buttons and camera gestures.
    Build,
    /// Test drive: driving buttons.
    Drive,
    /// Replay, car painter, dialogs: one finger is the mouse, nothing else.
    Other,
}

impl App {
    pub fn touch_context(&self) -> TouchContext {
        if self.drive.is_some() {
            return TouchContext::Drive;
        }
        let dialog = self.gfx.as_ref().is_some_and(|g| g.overlay.view.dialog.is_some() || g.overlay.view.save_as);
        if self.replay.is_some() || self.painter.is_some() || dialog {
            TouchContext::Other
        } else {
            TouchContext::Build
        }
    }

    /// The ground under `from` follows to `to` (window pixels), as when dragging with the left button in free look.
    pub fn touch_pan(&mut self, from: (f64, f64), to: (f64, f64)) {
        let size = self.window_size();
        let mut d = CameraDrag::default();
        d.begin_grab(from);
        if d.moved(&mut self.cam, to, size) {
            self.clamp_target();
        }
    }

    /// Turns the view by `yaw` and `pitch` radians (pitch within the game's limits).
    pub fn touch_turn(&mut self, yaw: f32, pitch: f32) {
        if let Some(t) = self.cam.turn_to.take() {
            self.cam.yaw = t.rem_euclid(std::f32::consts::TAU);
        }
        self.cam.orbit(yaw, pitch);
    }

    /// Camera distance times `factor`, within the game's 50 to 1500 m.
    pub fn touch_zoom(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.cam.distance = (self.cam.distance * factor).clamp(DIST_MIN, DIST_MAX);
        }
    }

    /// A key of the editor's own handling (editor buttons, the back key as Escape, driving buttons in the test drive).
    pub fn touch_key(&mut self, code: KeyCode, pressed: bool) {
        self.on_key(code, pressed, false);
    }
}
