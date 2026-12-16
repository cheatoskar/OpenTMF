//! Car painter basics: reading and writing skin ZIPs, a layer model with brushes on RGBA images.
//!
//! - [`SkinZip`]: the ZIP format of `GameData\Skins\Vehicles\<car>\<name>.zip` (`Diffuse.dds` DXT5 with all mips,
//!   `Icon.dds` 128x128 DXT1, optional extras such as `horn.wav`); written only below our own data folder.
//! - [`paint`]: [`paint::Document`] (base colour, layers, brushes) producing the skin image, whose alpha channel
//!   is the car's gloss, not opacity.
//! - [`bc`], [`dds`]: DXT1/DXT5 coding and the DDS container.
//!
//! Showing a skin in the renderer (replace the car skin's diffuse texture) is the renderer's job; see
//!.

pub mod bc;
#[cfg(feature = "body")]
pub mod body;
pub mod dds;
pub mod paint;
mod zipfile;

pub use zipfile::{SkinZip, own_skins_root, save_skin, save_skin_in};

use std::fmt;

/// 8-bit RGBA image, row-major, top row first. In a skin, A is the gloss.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba8 {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Rgba8 {
    pub fn new(width: u32, height: u32, fill: [u8; 4]) -> Rgba8 {
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            data.extend_from_slice(&fill);
        }
        Rgba8 { width, height, data }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]]
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, p: [u8; 4]) {
        let i = ((y * self.width + x) * 4) as usize;
        self.data[i..i + 4].copy_from_slice(&p);
    }

    /// Bilinear resize (for icons and mask scaling).
    pub fn resized(&self, width: u32, height: u32) -> Rgba8 {
        let mut out = Rgba8::new(width, height, [0; 4]);
        for y in 0..height {
            for x in 0..width {
                let fx = ((x as f32 + 0.5) * self.width as f32 / width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
                let fy = ((y as f32 + 0.5) * self.height as f32 / height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
                let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
                let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
                let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
                let (a, b, c, d) = (self.pixel(x0, y0), self.pixel(x1, y0), self.pixel(x0, y1), self.pixel(x1, y1));
                let p = std::array::from_fn(|k| {
                    let top = a[k] as f32 * (1.0 - tx) + b[k] as f32 * tx;
                    let bottom = c[k] as f32 * (1.0 - tx) + d[k] as f32 * tx;
                    (top * (1.0 - ty) + bottom * ty + 0.5) as u8
                });
                out.set_pixel(x, y, p);
            }
        }
        out
    }
}

#[derive(Debug)]
pub enum Error {
    Format(String),
    Io(String),
    /// A save target outside our own skin folder, or an unusable car/skin name.
    Path(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Format(m) => write!(f, "skin format: {m}"),
            Error::Io(m) => write!(f, "skin file: {m}"),
            Error::Path(m) => write!(f, "skin path: {m}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
