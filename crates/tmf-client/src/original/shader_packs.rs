//! The picture is the game's: no shader packs.

use crate::App;

pub fn force(_: Option<&str>) {}

impl App {
    pub(crate) fn shader_pack_frame(&mut self) {
        if let Some(gfx) = self.gfx.as_mut() {
            gfx.scene.look_frame();
        }
    }
}
