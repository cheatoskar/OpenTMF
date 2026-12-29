//! The workshop for tracks made of 3D models belongs to the program with mods.

pub enum Workshop {}

impl Workshop {
    pub fn resume(&mut self, _: (u32, u32)) {
        match *self {}
    }

    pub fn holds_close(&mut self) -> bool {
        match *self {}
    }
}
