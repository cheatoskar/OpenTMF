//! A 3D model in memory, positions in the model's world space.

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub materials: Vec<ModelMaterial>,
    pub images: Vec<ImageData>,
    pub parts: Vec<Part>,
    pub warnings: Vec<String>,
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

impl ImageData {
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
