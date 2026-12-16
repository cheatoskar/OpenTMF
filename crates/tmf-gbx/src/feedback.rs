//! Parser for encrypted pak GBX files that supplies the decryption feedback while reading.
//!
//! Port of the relevant part of the static-solid archive stream from ForeverValidator
//! (`src/format/static_solid/static_solid_archive_payload_stream.cpp`,
//! `static_solid_archive_root_reader.cpp`, `static_solid_archive_bitmap_reader.cpp`,
//! `static_solid_archive_class_info.cpp`, MIT). Covered are the bitmap classes
//! (`CPlugBitmap`, `CPlugBitmapRenderWater`, `CPlugFileGen`); other classes are aborted with an
//! error.
//!
//! Feedback arises here only from class IDs: when a node begins (root or inline node),
//! its "feedback base class" is reported.

use std::collections::HashMap;

use tmf_pak::PayloadStream;
use tmf_pak::classes::ids;

use crate::gbx::FACADE;
use crate::{Error, Result};

const MAX_ARRAY: u32 = 0x10_0000;
const MAX_STRING: u32 = 0x1_0000;
const SEGMENT_CAPACITY: usize = 64;

const CPLUG_BITMAP_ADDRESS: u32 = 0x0904_7000;
const CPLUG_BITMAP_APPLY: u32 = 0x0901_2000;
const CPLUG_SHADER_APPLY: u32 = 0x0902_6000;
const CPLUG_SHADER_GENERIC: u32 = 0x0900_4000;

/// Feedback base class of a node (excerpt
/// for the plug classes; IDs from `archive_class_ids.h`).
pub fn feedback_class_id(class_id: u32) -> u32 {
    match class_id {
        0x0900_5000 /* CPlugSolid */
        | 0x0900_c000 /* CPlugSurface */
        | 0x0900_f000 /* CPlugSurfaceGeom */
        | 0x0905_7000 /* CPlugIndexBuffer */
        | 0x0905_6000 /* CPlugVertexStream */
        | 0x0907_9000 /* CPlugMaterial */
        | 0x0903_a000 /* CPlugMaterialCustom */
        | ids::CPLUG_BITMAP
        | 0x0906_7000 /* CPlugShaderPass */
        | 0x0904_f000 /* CPlugTree */ => ids::CPLUG,
        ids::CPLUG_FILE_GEN => ids::CPLUG_FILE_IMG,
        CPLUG_SHADER_APPLY => CPLUG_SHADER_GENERIC,
        CPLUG_BITMAP_APPLY => CPLUG_BITMAP_ADDRESS,
        _ => 0,
    }
}

fn is_known_node_class(class_id: u32) -> bool {
    matches!(
        class_id,
        ids::CPLUG_BITMAP | ids::CPLUG_FILE_GEN | ids::CPLUG_BITMAP_RENDER_WATER
    ) || feedback_class_id(class_id) != 0
}

/// `TMNF_CPlugTreeCanonicalChunkIdFromArchiveWord`.
fn canonical_class(word: u32) -> u32 {
    let low = word & 0xffff;
    if word & 0xff00_0000 != 0x0900_0000 && (0xf000..=0xf01a).contains(&low) {
        0x0904_0000 | low
    } else {
        word
    }
}

/// Known chunks (all "streamed", without SKIP wrapper).
fn chunk_known(class_id: u32, chunk: u32) -> bool {
    match class_id {
        ids::CPLUG_BITMAP => matches!(
            chunk,
            0x0901_1014
                | 0x0901_1015
                | 0x0901_1018
                | 0x0901_1019
                | 0x0901_101b
                | 0x0901_101c
                | 0x0901_101d
                | 0x0901_101e
                | 0x0901_101f
                | 0x0901_1020
                | 0x0901_1021
                | 0x0901_1022
                | 0x0901_1023
                | 0x0901_1024
                | 0x0901_1025
                | 0x0901_1028
                | 0x0901_102e
                | 0x0901_1030
        ),
        ids::CPLUG_BITMAP_RENDER_WATER => matches!(
            chunk,
            0x0908_6003
                | 0x0908_6008
                | 0x0908_600a
                | 0x0908_600b
                | 0x0908_600c
                | 0x0908_600d
                | 0x0908_600e
                | 0x0908_7005
                | 0x0908_7006
        ),
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Node {
    External,
    Inline(u32),
}

/// Result of parsing a bitmap GBX.
#[derive(Debug, Clone, Default)]
pub struct BitmapInfo {
    /// Root class (should be `CPlugBitmap`).
    pub class_id: u32,
    /// Node index of the image from the first image chunk (`0x09011014/15/18/22`).
    pub image_node: Option<u32>,
    /// Class of an inline image (e.g. `CPlugFileGen` for generated images).
    pub inline_image_class: Option<u32>,
    /// Class of the render node (e.g. `CPlugBitmapRenderWater`), if present.
    pub render_class: Option<u32>,
    /// Number of reported feedback values.
    pub feedback_count: u32,
    /// The fully decoded file.
    pub bytes: Vec<u8>,
}

struct Parser<'s, 'a> {
    s: &'s mut PayloadStream<'a>,
    num_nodes: u32,
    nodes: HashMap<u32, Node>,
    info: BitmapInfo,
}

impl Parser<'_, '_> {
    fn err(&self, msg: impl Into<String>) -> Error {
        Error::Format(format!("{} (Offset {})", msg.into(), self.s.offset()))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(self.s.read_u32()?)
    }

    fn skip(&mut self, n: usize) -> Result<()> {
        Ok(self.s.skip(n)?)
    }

    fn skip_counted(&mut self, stride: usize) -> Result<()> {
        let n = self.u32()?;
        if n > MAX_ARRAY {
            return Err(self.err("array too large"));
        }
        self.skip(n as usize * stride)
    }

    fn skip_sized_block(&mut self, expected: u32) -> Result<()> {
        let marker = self.u32()?;
        let n = self.u32()?;
        if marker != crate::gbx::SKIP || n != expected {
            return Err(self.err("SKIP block expected"));
        }
        self.skip(n as usize)
    }

    /// `ReadGbxRootArchive` + `ParseRefSection`.
    fn read_root_header(&mut self) -> Result<u32> {
        let mut magic = [0u8; 3];
        self.s.read(&mut magic)?;
        if &magic != b"GBX" {
            return Err(self.err("not a GBX file"));
        }
        let mut ver = [0u8; 2];
        self.s.read(&mut ver)?;
        let version = u16::from_le_bytes(ver);
        self.skip(4)?;
        let class_id = self.u32()?;
        let header_size = self.u32()?;
        if header_size as usize > self.s.len() {
            return Err(self.err("header size"));
        }
        self.skip(header_size as usize)?;
        let num_nodes = self.u32()?;
        let ext = self.u32()?;
        if num_nodes > 0x10_0000 || ext > 0x10_0000 {
            return Err(self.err("reference table"));
        }
        self.num_nodes = num_nodes;
        if ext > 0 {
            self.u32()?; // ancestor level
            self.read_subfolders(0)?;
            for _ in 0..ext {
                let flags = self.u32()?;
                if flags & 4 != 0 {
                    self.skip(4)?;
                } else {
                    let n = self.u32()? as usize;
                    if n >= SEGMENT_CAPACITY * 4 {
                        return Err(self.err("ref name too long"));
                    }
                    self.s.ensure(self.s.offset() + n)?;
                    self.skip(n)?;
                }
                let node = self.u32()?;
                if node > num_nodes {
                    return Err(self.err("ref node index"));
                }
                if version >= 5 {
                    self.u32()?;
                }
                if flags & 4 == 0 {
                    self.u32()?;
                }
                self.nodes.insert(node, Node::External);
            }
        }
        Ok(class_id)
    }

    fn read_subfolders(&mut self, depth: u32) -> Result<()> {
        if depth > 16 {
            return Err(self.err("folder too deep"));
        }
        let n = self.u32()?;
        if n > 0x10000 {
            return Err(self.err("too many folders"));
        }
        for _ in 0..n {
            let len = self.u32()? as usize;
            if len >= SEGMENT_CAPACITY || len > 0x0fff_ffff {
                return Err(self.err("folder name too long"));
            }
            self.s.ensure(self.s.offset() + len)?;
            self.skip(len)?;
            self.read_subfolders(depth + 1)?;
        }
        Ok(())
    }

    fn apply_feedback(&mut self, class_id: u32) {
        let fb = feedback_class_id(class_id);
        if fb != 0 {
            self.s.feedback_u32(fb);
        }
    }

    /// Returns (index, internal?) and parses inline nodes.
    fn read_node_ref(&mut self, owner: u32) -> Result<(u32, bool)> {
        let index = self.u32()?;
        if index == u32::MAX || index == 0xffff_fffe {
            return Ok((index, false));
        }
        if index > self.num_nodes {
            return Err(self.err(format!("node index {index} > {}", self.num_nodes)));
        }
        if let Some(n) = self.nodes.get(&index) {
            return Ok((index, *n != Node::External));
        }
        self.s.ensure(self.s.offset() + 4)?;
        let next = self.s.peek_u32()?;
        let class = canonical_class(next);
        if !is_known_node_class(class) {
            return Ok((index, true));
        }
        self.u32()?;
        self.nodes.insert(index, Node::Inline(class));
        self.parse_node(class, owner)?;
        Ok((index, true))
    }

    /// `ParseNodeArchiveInternal`.
    fn parse_node(&mut self, class_id: u32, owner: u32) -> Result<()> {
        self.apply_feedback(class_id);
        if class_id == ids::CPLUG_FILE_GEN {
            return self.parse_file_gen(class_id);
        }
        loop {
            let next = self.s.peek_u32()?;
            if owner != 0 && !chunk_known(class_id, next) && chunk_known(owner, next) {
                return Ok(());
            }
            let chunk = self.u32()?;
            if chunk == FACADE {
                return Ok(());
            }
            if !chunk_known(class_id, chunk) {
                return Err(self.err(format!(
                    "unknown chunk {chunk:08x} in class {class_id:08x}"
                )));
            }
            match class_id {
                ids::CPLUG_BITMAP => self.bitmap_chunk(chunk)?,
                ids::CPLUG_BITMAP_RENDER_WATER => self.render_water_chunk(chunk)?,
                _ => return Err(self.err(format!("class {class_id:08x} not supported"))),
            }
        }
    }

    fn parse_file_gen(&mut self, owner: u32) -> Result<()> {
        let archived = self.u32()?;
        let mut kind = archived;
        if archived & 0x8000_0000 != 0 {
            let version = archived & 0x7fff_ffff;
            if version > 5 {
                return Err(self.err("CPlugFileGen-Version"));
            }
            kind = self.u32()?;
            self.skip_counted(4)?;
            self.skip_counted(16)?;
            self.skip_counted(4)?;
            if version > 2 {
                let n = self.u32()?;
                if n > MAX_STRING {
                    return Err(self.err("string too long"));
                }
                self.skip(n as usize)?;
            }
            if version > 3 {
                let n = self.u32()?;
                if n > MAX_ARRAY {
                    return Err(self.err("array too large"));
                }
                for _ in 0..n {
                    self.read_node_ref(owner)?;
                }
            }
        } else {
            if archived > 0x32 {
                return Err(self.err("CPlugFileGen-Version"));
            }
            self.skip_counted(4)?;
            self.skip_counted(16)?;
        }
        if kind == 9 {
            return Err(Error::NoImage(
                "CPlugFileGen kind 9 not supported".into(),
            ));
        }
        Ok(())
    }

    /// `ParseCPlugBitmapChunk`.
    fn bitmap_chunk(&mut self, chunk: u32) -> Result<()> {
        match chunk {
            0x0901_1019 | 0x0901_101b | 0x0901_101f | 0x0901_1021 | 0x0901_1023 | 0x0901_1024
            | 0x0901_102e | 0x0901_101d => self.skip(4),
            0x0901_101c => self.skip(20),
            0x0901_101e => self.skip_counted(8),
            0x0901_1020 => self.skip_counted(4),
            0x0901_1014 | 0x0901_1015 | 0x0901_1018 | 0x0901_1022 => {
                let (image, internal) = self.read_node_ref(ids::CPLUG_BITMAP)?;
                if self.info.image_node.is_none() && image != u32::MAX {
                    self.info.image_node = Some(image);
                    if let Some(Node::Inline(c)) = self.nodes.get(&image) {
                        self.info.inline_image_class = Some(*c);
                    }
                }
                let flags = self.u32()?;
                self.skip(20)?;
                // Deviation from FV: a render node follows only if bit 0x400 is set in the first word
                // after the image reference. FV reads it for every inline image and
                // then fails on bitmaps like `DefaultRGB.Texture.Gbx` (checked against all 1255
                // CPlugBitmaps of the install: bit set <=> render node present).
                if (chunk == 0x0901_1018 || chunk == 0x0901_1022)
                    && image != u32::MAX
                    && image != 0xffff_fffe
                    && internal
                    && flags & 0x400 != 0
                {
                    let (render, _) = self.read_node_ref(ids::CPLUG_BITMAP)?;
                    match self.nodes.get(&render) {
                        Some(Node::Inline(c)) => self.info.render_class = Some(*c),
                        _ if render != u32::MAX => {
                            // Inline node of a render class that we do not parse
                            // (Hemisphere, CubeMap, Camera, LightFromMap, ...): render target without
                            // image file, the rest of the file is not needed.
                            let class = self.s.peek_u32()?;
                            self.info.render_class = Some(class);
                            return Err(Error::NoImage(format!(
                                "render target (class {})",
                                class_label(class)
                            )));
                        }
                        _ => {}
                    }
                }
                Ok(())
            }
            0x0901_1025 => self.skip(24),
            0x0901_1028 => self.skip(8),
            0x0901_1030 => Ok(()),
            _ => Err(self.err(format!("Bitmap-Chunk {chunk:08x}"))),
        }
    }

    /// `ParseCPlugBitmapRenderWaterChunk`.
    fn render_water_chunk(&mut self, chunk: u32) -> Result<()> {
        let owner = ids::CPLUG_BITMAP_RENDER_WATER;
        match chunk {
            0x0908_6003 => self.skip(8),
            0x0908_6008 => self.skip_sized_block(8),
            0x0908_600a | 0x0908_600d | 0x0908_600e => self.skip(4),
            0x0908_600b => {
                self.skip(8)?;
                self.read_node_ref(owner)?;
                self.skip(8)
            }
            0x0908_600c => self.read_node_ref(owner).map(|_| ()),
            0x0908_7005 => self.skip_sized_block(92),
            0x0908_7006 => self.skip_sized_block(4),
            _ => Err(self.err(format!("RenderWater-Chunk {chunk:08x}"))),
        }
    }
}

/// Decodes a bitmap GBX from a pak stream (with feedback if encrypted) and reads
/// the image reference and render class on the way.
pub fn decode_bitmap(mut stream: PayloadStream<'_>) -> Result<BitmapInfo> {
    let mut p = Parser {
        s: &mut stream,
        num_nodes: 0,
        nodes: HashMap::new(),
        info: BitmapInfo::default(),
    };
    let class_id = p.read_root_header()?;
    p.info.class_id = class_id;
    p.nodes.insert(0, Node::Inline(class_id));
    if class_id != ids::CPLUG_BITMAP {
        return Err(p.err(format!("root class {class_id:08x} is not a CPlugBitmap")));
    }
    p.parse_node(class_id, 0)?;
    if p.s.offset() != p.s.len() {
        return Err(p.err(format!(
            "bitmap ends at {} instead of {}",
            p.s.offset(),
            p.s.len()
        )));
    }
    let mut info = std::mem::take(&mut p.info);
    info.feedback_count = stream.feedback_count();
    info.bytes = stream.finish()?;
    Ok(info)
}

/// Reads only the header and reference table from a pak stream. No feedback is ever reported before it,
/// so this works for every encrypted GBX file, even if the rest would need feedback.
/// (prefix decoding with stream feedback).
pub fn decode_prefix(mut stream: PayloadStream<'_>) -> Result<Vec<u8>> {
    let mut p = Parser {
        s: &mut stream,
        num_nodes: 0,
        nodes: HashMap::new(),
        info: BitmapInfo::default(),
    };
    p.read_root_header()?;
    let n = p.s.offset();
    Ok(stream.produced()[..n].to_vec())
}

fn class_label(class_id: u32) -> String {
    tmf_pak::classes::class_name(class_id)
        .map(str::to_string)
        .unwrap_or_else(|| format!("{class_id:08x}"))
}
