//! Draw list types shared by the scene builder and the renderer (no GPU dependency).

/// RGBA8 image, rows top to bottom.
#[derive(Debug, Clone)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    Alpha,
    Add,
    /// First pass of `BackgroundLayerBlur` (styles `Bgs1`, `BgsChallengeMedals`): only copies the blurred scene to where
    /// the texture is not fully transparent. The control itself follows as a [`Blend::Alpha`] quad. A renderer without a
    /// blurred scene skips it.
    Blur,
}

#[derive(Debug, Clone, Copy)]
pub struct Quad {
    /// x0, y0, x1, y1 in pixels (y down).
    pub rect: [f32; 4],
    /// u0, v0, u1, v1.
    pub uv: [f32; 4],
    pub color: [f32; 4],
    /// Index into [`DrawList::textures`]; `None` draws the plain colour.
    pub texture: Option<usize>,
    pub blend: Blend,
    /// Clip rectangle in pixels (x0, y0, x1, y1).
    pub clip: Option<[f32; 4]>,
    /// Texture whose alpha multiplies the result (`BackgroundLayerBlur`: shape from the style
    /// atlas, colour from the blurred background).
    pub mask: Option<usize>,
    pub mask_uv: [f32; 4],
    /// Horizontal shift of the top edge in pixels (synthetic italics).
    pub skew: f32,
    /// Quarter turns (counter-clockwise) of the texture inside `rect`.
    pub turn: u8,
}

impl Quad {
    pub fn new(rect: [f32; 4], uv: [f32; 4], color: [f32; 4], texture: Option<usize>) -> Quad {
        Quad { rect, uv, color, texture, blend: Blend::Alpha, clip: None, mask: None, mask_uv: [0.0; 4], skew: 0.0, turn: 0 }
    }

    /// Texture coordinates of the corners top-left, top-right, bottom-right, bottom-left (with `turn`).
    pub fn corner_uvs(&self) -> [[f32; 2]; 4] {
        let [u0, v0, u1, v1] = self.uv;
        let c = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        let k = self.turn as usize;
        [c[k % 4], c[(k + 1) % 4], c[(k + 2) % 4], c[(k + 3) % 4]]
    }
}

#[derive(Debug, Clone, Default)]
pub struct DrawList {
    pub width: u32,
    pub height: u32,
    pub clear: [f32; 4],
    pub textures: Vec<Rgba>,
    pub quads: Vec<Quad>,
}
