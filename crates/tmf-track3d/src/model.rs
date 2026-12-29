//! A 3D model in memory, positions in the model's world space.

#[derive(Clone, Debug)]
pub struct Model {
    pub materials: Vec<ModelMaterial>,
    pub images: Vec<ImageData>,
    /// Larger images are halved until they fit, see [`fitting_side`].
    pub image_side: u32,
    pub parts: Vec<Part>,
    pub warnings: Vec<String>,
}

impl Default for Model {
    fn default() -> Self {
        Model { materials: Vec::new(), images: Vec::new(), image_side: MAX_IMAGE_SIDE, parts: Vec::new(), warnings: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Alpha {
    #[default]
    Opaque,
    Mask,
    Blend,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelMaterial {
    pub name: String,
    /// Linear, as stored in glTF.
    pub color: [f32; 4],
    pub image: Option<usize>,
    pub alpha: Alpha,
    pub double_sided: bool,
}

impl ModelMaterial {
    pub fn named(name: &str) -> ModelMaterial {
        ModelMaterial { name: name.into(), color: [1.0; 4], image: None, alpha: Alpha::Opaque, double_sided: false }
    }
}

#[derive(Clone, Debug)]
pub enum ImageData {
    /// PNG or JPEG file; shared, because the workshop builds its picture again and again.
    Encoded(std::sync::Arc<[u8]>),
    Rgba { width: u32, height: u32, pixels: Vec<u8> },
    Missing(String),
}

/// Pixels allowed per side of an image.
pub const MAX_IMAGE_SIDE: u32 = 8192;
/// All images of a model unpacked, in memory and on the graphics card.
const MAX_PIXEL_BYTES: u64 = 1 << 30;

fn halved((mut w, mut h): (u32, u32), side: u32) -> (u32, u32) {
    while w.max(h) > side.max(1) {
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
    }
    (w, h)
}

/// The longest side with which images of these sizes stay below [`MAX_PIXEL_BYTES`] together.
pub fn fitting_side(sizes: &[(u32, u32)]) -> u32 {
    side_within(sizes, MAX_PIXEL_BYTES)
}

pub(crate) fn side_within(sizes: &[(u32, u32)], most: u64) -> u32 {
    let mut side = MAX_IMAGE_SIDE;
    let bytes = |side| sizes.iter().map(|s| halved(*s, side)).map(|(w, h)| u64::from(w) * u64::from(h) * 4).sum::<u64>();
    while side > 1 && bytes(side) > most {
        side /= 2;
    }
    side
}

impl ImageData {
    /// Width and height as the file says, without unpacking it.
    pub fn size(&self) -> Option<(u32, u32)> {
        match self {
            ImageData::Rgba { width, height, .. } => Some((*width, *height)),
            ImageData::Missing(_) => None,
            ImageData::Encoded(bytes) => image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok(),
        }
    }

    /// Memory [`ImageData::decode_within`] takes for good.
    pub fn shown_bytes(&self, side: u32) -> u64 {
        self.size().map(|s| halved(s, side)).map_or(0, |(w, h)| u64::from(w) * u64::from(h) * 4)
    }

    /// [`ImageData::decode`], halved until no side is longer than `side`.
    pub fn decode_within(&self, side: u32) -> Result<(u32, u32, Vec<u8>), String> {
        let (w, h, pixels) = self.decode()?;
        let small = halved((w, h), side);
        if small == (w, h) {
            return Ok((w, h, pixels));
        }
        let img = image::RgbaImage::from_raw(w, h, pixels).ok_or("image of the wrong size")?;
        Ok((small.0, small.1, image::imageops::thumbnail(&img, small.0, small.1).into_raw()))
    }

    pub fn decode(&self) -> Result<(u32, u32, Vec<u8>), String> {
        match self {
            ImageData::Rgba { width, height, pixels } => Ok((*width, *height, pixels.clone())),
            ImageData::Missing(why) => Err(why.clone()),
            ImageData::Encoded(bytes) => {
                let mut reader =
                    image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(MAX_IMAGE_SIDE);
                limits.max_image_height = Some(MAX_IMAGE_SIDE);
                limits.max_alloc = Some(512 << 20);
                reader.limits(limits);
                let img = reader.decode().map_err(|e| e.to_string())?.into_rgba8();
                let (w, h) = img.dimensions();
                if w == 0 || h == 0 {
                    return Err("empty image".into());
                }
                Ok((w, h, img.into_raw()))
            }
        }
    }
}

/// Triangles of one material below one node. `normals`, `uvs` and `colors` are empty or as long as `positions`.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub node: String,
    pub mesh: String,
    pub material: usize,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// v runs downwards, as in glTF.
    pub uvs: Vec<[f32; 2]>,
    /// Linear.
    pub colors: Vec<[f32; 4]>,
    pub triangles: Vec<[u32; 3]>,
}
