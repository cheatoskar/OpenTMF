// Bink video decoder: Rust port of FFmpeg's libavcodec/bink.c (FFmpeg n9.0.2,
// commit 946fcce07b6dcd0331c8cc609192aeff5e1924f8). Bink 1 revisions d..i only; revision b
// (`binkb_*`) and the 'k' extensions are not ported.
//
// Copyright (c) 2009 Konstantin Shishkov
// Copyright (C) 2011 Peter Ross
// Rust port: Copyright (C) 2026 the OpenTMF authors
//
// This file is part of OpenTMF and derived from FFmpeg.
//
// FFmpeg is free software; you can redistribute it and/or
// modify it under the terms of the GNU Lesser General Public
// License as published by the Free Software Foundation; either
// version 2.1 of the License, or (at your option) any later version.
//
// FFmpeg is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
// Lesser General Public License for more details.
//
// You should have received a copy of the GNU Lesser General Public
// License along with FFmpeg; if not, write to the Free Software
// Foundation, Inc., 51 Franklin Street, Fifth Floor, Boston, MA 02110-1301 USA

//! Native Bink 1 video decoder producing YUV 4:2:0 planes.
//!
//! The plane layout copies FFmpeg's frame pool (row stride aligned like `avcodec_align_dimensions2`, zeroed
//! padding, the first frame referencing itself) because motion vectors near the right edge read the padding;
//! with the same layout every decoded byte matches FFmpeg.

mod dsp;
mod tables;

use crate::{Error, Header};
use tables::{INTER_QUANT, INTRA_QUANT, PATTERNS, SCAN, TREE_BITS, TREE_LENS};

const FLAG_ALPHA: u32 = 0x0010_0000;

// Bundle (data source) numbers.
const SRC_BLOCK_TYPES: usize = 0;
const SRC_SUB_BLOCK_TYPES: usize = 1;
const SRC_COLORS: usize = 2;
const SRC_PATTERN: usize = 3;
const SRC_X_OFF: usize = 4;
const SRC_Y_OFF: usize = 5;
const SRC_INTRA_DC: usize = 6;
const SRC_INTER_DC: usize = 7;
const SRC_RUN: usize = 8;
const NB_SRC: usize = 9;
/// FFmpeg allocates room for the 10 sources of revision b; reads past a bundle land in the next one.
const ALLOC_SRC: usize = 10;

// Block types.
const SKIP_BLOCK: u8 = 0;
const SCALED_BLOCK: u8 = 1;
const MOTION_BLOCK: u8 = 2;
const RUN_BLOCK: u8 = 3;
const RESIDUE_BLOCK: u8 = 4;
const INTRA_BLOCK: u8 = 5;
const FILL_BLOCK: u8 = 6;
const INTER_BLOCK: u8 = 7;
const PATTERN_BLOCK: u8 = 8;
const RAW_BLOCK: u8 = 9;

const DC_START_BITS: u32 = 11;
const RLE_LENS: [usize; 4] = [4, 8, 12, 32];
/// FFmpeg's `STRIDE_ALIGN` on x86 builds with AVX-512.
const STRIDE_ALIGN: usize = 64;

fn invalid(what: &str) -> Error {
    Error::Decode(what.to_string())
}

fn av_log2(v: u32) -> u32 {
    if v == 0 { 0 } else { 31 - v.leading_zeros() }
}

/// Little-endian bit reader with FFmpeg's safe-reader clamping (reads past the end give zeros).
struct Bits<'a> {
    /// Packet plus at least 16 zero bytes.
    buf: &'a [u8],
    size: usize,
    idx: usize,
}

impl Bits<'_> {
    #[inline(always)]
    fn peek(&self, n: u32) -> u32 {
        let at = self.idx >> 3;
        let w = u64::from_le_bytes(self.buf[at..at + 8].try_into().unwrap());
        ((w >> (self.idx & 7)) & ((1u64 << n) - 1)) as u32
    }

    #[inline(always)]
    fn skip(&mut self, n: u32) {
        self.idx = (self.idx + n as usize).min(self.size + 8);
    }

    #[inline(always)]
    fn bits(&mut self, n: u32) -> u32 {
        let v = self.peek(n);
        self.skip(n);
        v
    }

    #[inline(always)]
    fn bit(&mut self) -> u32 {
        self.bits(1)
    }

    fn left(&self) -> isize {
        self.size as isize - self.idx as isize
    }

    fn align32(&mut self) {
        if self.idx & 0x1F != 0 {
            self.skip(32 - (self.idx & 0x1F) as u32);
        }
    }
}

/// One of the 16 static Huffman trees, as a lookup on the next `max_len` bits.
struct Vlc {
    max_len: u32,
    /// `(symbol index, code length)` for every `max_len`-bit window.
    table: Vec<(u8, u8)>,
}

fn build_vlcs() -> Vec<Vlc> {
    (0..16)
        .map(|t| {
            let max_len = u32::from(TREE_LENS[t][15]);
            let mut table = vec![(0u8, 0u8); 1 << max_len];
            for (sym, (&code, &len)) in TREE_BITS[t].iter().zip(&TREE_LENS[t]).enumerate() {
                let step = 1usize << len;
                let mut j = usize::from(code);
                while j < table.len() {
                    table[j] = (sym as u8, len);
                    j += step;
                }
            }
            Vlc { max_len, table }
        })
        .collect()
}

#[derive(Clone, Copy, Default)]
struct Tree {
    vlc: usize,
    syms: [u8; 16],
}

#[derive(Clone, Copy, Default)]
struct Bundle {
    /// Bits of the "entries to decode" field.
    len: u32,
    tree: Tree,
    start: usize,
    end: usize,
    /// Write position; `None` once the bundle is exhausted for this plane.
    cur_dec: Option<usize>,
    cur_ptr: usize,
}

/// One decoded picture: Y, U, V and (with the alpha flag) A, each `stride * rows` bytes.
#[derive(Clone, Default)]
pub struct Planes {
    pub data: [Vec<u8>; 4],
    pub stride: [usize; 4],
}

/// Decoder state for one video stream (FFmpeg `BinkContext`).
pub struct Decoder {
    version: u8,
    width: usize,
    height: usize,
    has_alpha: bool,
    swap_planes: bool,
    vlcs: Vec<Vlc>,
    mem: Vec<u8>,
    bundle: [Bundle; NB_SRC],
    col_high: [Tree; 16],
    col_lastval: usize,
    frames: [Planes; 2],
    /// Index into `frames` of the last good picture; `None` before the first.
    last: Option<usize>,
    packet: Vec<u8>,
}

fn aligned_strides(width: usize) -> (usize, usize) {
    let mut w = width.div_ceil(16) * 16;
    loop {
        let (l, c) = (w, w.div_ceil(2));
        if l % STRIDE_ALIGN == 0 && c % STRIDE_ALIGN == 0 {
            return (l, c);
        }
        w += w.isolate_lowest_one();
    }
}

impl Decoder {
    pub fn new(header: &Header) -> Result<Decoder, Error> {
        let version = header.revision;
        if !matches!(version, b'd' | b'f' | b'g' | b'h' | b'i') {
            return Err(Error::Unsupported(format!(
                "native Bink decoder: revision {:?}",
                version as char
            )));
        }
        let (width, height) = (header.width as usize, header.height as usize);
        // FFmpeg's demuxer limits (`BINK_MAX_WIDTH`/`HEIGHT`).
        if width > 7680 || height > 4800 {
            return Err(Error::Unsupported(format!("Bink video of {width}x{height}")));
        }
        let has_alpha = header.flags & FLAG_ALPHA != 0;
        let (ls, cs) = aligned_strides(width);
        // Rows: whole 16x16 macroblocks plus room for a scaled block below the last row.
        let luma_rows = height.div_ceil(16) * 16 + 16;
        let chroma_rows = luma_rows / 2 + 16;
        let planes = Planes {
            data: [
                vec![0; ls * luma_rows],
                vec![0; cs * chroma_rows],
                vec![0; cs * chroma_rows],
                if has_alpha { vec![0; ls * luma_rows] } else { Vec::new() },
            ],
            stride: [ls, cs, cs, ls],
        };
        let blocks = width.div_ceil(8) * height.div_ceil(8);
        let mut bundle = [Bundle::default(); NB_SRC];
        for (i, b) in bundle.iter_mut().enumerate() {
            b.start = i * blocks * 64;
            b.end = (i + 1) * blocks * 64;
        }
        Ok(Decoder {
            version,
            width,
            height,
            has_alpha,
            swap_planes: version >= b'h',
            vlcs: build_vlcs(),
            mem: vec![0; blocks * 64 * ALLOC_SRC],
            bundle,
            col_high: [Tree::default(); 16],
            col_lastval: 0,
            frames: [planes.clone(), planes],
            last: None,
            packet: Vec::new(),
        })
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn has_alpha(&self) -> bool {
        self.has_alpha
    }

    /// Back to the state after opening (a fresh FFmpeg decoder): no reference picture, zeroed buffers.
    pub fn reset(&mut self) {
        self.last = None;
        for f in &mut self.frames {
            for p in &mut f.data {
                p.fill(0);
            }
        }
    }

    /// The picture of the last successful [`Decoder::decode`].
    pub fn picture(&self) -> Option<&Planes> {
        self.last.map(|i| &self.frames[i])
    }

    /// Decodes one video packet. On error the previous picture stays the reference (FFmpeg drops the frame).
    pub fn decode(&mut self, packet: &[u8]) -> Result<(), Error> {
        self.packet.clear();
        self.packet.extend_from_slice(packet);
        self.packet.resize(packet.len() + 16, 0);
        let target = self.last.map_or(0, |l| 1 - l);
        let packet = std::mem::take(&mut self.packet);
        let result = self.decode_into(&packet, packet.len() - 16, target);
        self.packet = packet;
        result?;
        self.last = Some(target);
        Ok(())
    }

    fn decode_into(&mut self, buf: &[u8], len: usize, target: usize) -> Result<(), Error> {
        let mut frames = std::mem::take(&mut self.frames);
        let r = self.decode_planes(&mut frames, buf, len, target);
        self.frames = frames;
        r
    }

    fn decode_planes(&mut self, frames: &mut [Planes; 2], buf: &[u8], len: usize, target: usize) -> Result<(), Error> {
        let bits_count = len * 8;
        let mut gb = Bits {
            buf,
            size: bits_count,
            idx: 0,
        };
        if self.has_alpha {
            if self.version >= b'i' {
                gb.skip(32);
            }
            self.decode_plane(&mut gb, frames, target, 3, false)?;
        }
        if self.version >= b'i' {
            gb.skip(32);
        }
        for plane in 0..3 {
            let idx = if plane == 0 || !self.swap_planes {
                plane
            } else {
                plane ^ 3
            };
            self.decode_plane(&mut gb, frames, target, idx, plane != 0)?;
            if gb.idx >= bits_count {
                break;
            }
        }
        Ok(())
    }

    fn init_lengths(&mut self, width: usize, bw: usize) {
        let width = width.div_ceil(8) * 8;
        let l = |v: usize| av_log2(v as u32) + 1;
        let b = &mut self.bundle;
        b[SRC_BLOCK_TYPES].len = l((width >> 3) + 511);
        b[SRC_SUB_BLOCK_TYPES].len = l((width >> 4) + 511);
        b[SRC_COLORS].len = l(bw * 64 + 511);
        let mv = l((width >> 3) + 511);
        for s in [SRC_INTRA_DC, SRC_INTER_DC, SRC_X_OFF, SRC_Y_OFF] {
            b[s].len = mv;
        }
        b[SRC_PATTERN].len = l((bw << 3) + 511);
        b[SRC_RUN].len = l(bw * 48 + 511);
    }

    #[inline(always)]
    fn huff(&self, gb: &mut Bits, tree: &Tree) -> u8 {
        let v = &self.vlcs[tree.vlc];
        let (sym, len) = v.table[gb.peek(v.max_len) as usize];
        gb.skip(u32::from(len));
        tree.syms[sym as usize]
    }

    fn decode_plane(
        &mut self,
        gb: &mut Bits,
        frames: &mut [Planes; 2],
        target: usize,
        plane: usize,
        is_chroma: bool,
    ) -> Result<(), Error> {
        let c = usize::from(is_chroma);
        let (bw, bh) = if is_chroma {
            ((self.width + 15) >> 4, (self.height + 15) >> 4)
        } else {
            ((self.width + 7) >> 3, (self.height + 7) >> 3)
        };
        let width = self.width >> c;

        self.init_lengths(width.max(8), bw);
        for i in 0..NB_SRC {
            self.read_bundle(gb, i)?;
        }

        let (first, second) = frames.split_at_mut(1);
        let (dst_frame, ref_frame) = match (target, self.last) {
            (0, Some(_)) => (&mut first[0], Some(&second[0])),
            (1, Some(_)) => (&mut second[0], Some(&first[0])),
            (0, None) => (&mut first[0], None),
            _ => (&mut second[0], None),
        };
        let stride = dst_frame.stride[plane];
        let dst = &mut dst_frame.data[plane];
        let prev: Option<&[u8]> = ref_frame.map(|f| f.data[plane].as_slice());
        // Without a previous picture FFmpeg's reference is the frame being decoded and `last->linesize` is 0.
        let ref_end = (bw - 1 + if prev.is_some() { stride * (bh - 1) } else { 0 }) * 8;

        let mut coordmap = [0usize; 64];
        for (i, m) in coordmap.iter_mut().enumerate() {
            *m = (i & 7) + (i >> 3) * stride;
        }
        let mut block: [i16; 64];
        let mut ublock = [0u8; 64];
        let mut dctblock: [i32; 64];
        let mut coef_idx = [0usize; 64];

        for by in 0..bh {
            self.read_block_types(gb, SRC_BLOCK_TYPES)?;
            self.read_block_types(gb, SRC_SUB_BLOCK_TYPES)?;
            self.read_colors(gb)?;
            self.read_patterns(gb)?;
            self.read_motion_values(gb, SRC_X_OFF)?;
            self.read_motion_values(gb, SRC_Y_OFF)?;
            self.read_dcs(gb, SRC_INTRA_DC, DC_START_BITS, false)?;
            self.read_dcs(gb, SRC_INTER_DC, DC_START_BITS, true)?;
            self.read_runs(gb)?;

            let mut bx = 0;
            while bx < bw {
                let at = 8 * by * stride + 8 * bx;
                let mut blk = self.get_value(SRC_BLOCK_TYPES)? as u8;
                // A 16x16 block type on an odd row or column belongs to the block already decoded.
                if ((by & 1) != 0 || (bx & 1) != 0) && blk == SCALED_BLOCK {
                    bx += 2;
                    continue;
                }
                match blk {
                    SKIP_BLOCK => copy8(dst, at, prev, at, stride),
                    SCALED_BLOCK => {
                        blk = self.get_value(SRC_SUB_BLOCK_TYPES)? as u8;
                        match blk {
                            RUN_BLOCK => {
                                if gb.left() < 4 {
                                    return Err(invalid("truncated run block"));
                                }
                                let scan = &PATTERNS[gb.bits(4) as usize];
                                let mut si = 0;
                                let mut i = 0;
                                loop {
                                    let run = self.get_value(SRC_RUN)? as usize + 1;
                                    i += run;
                                    if i > 64 {
                                        return Err(invalid("run went out of bounds"));
                                    }
                                    if gb.bit() != 0 {
                                        let v = self.get_value(SRC_COLORS)? as u8;
                                        for _ in 0..run {
                                            ublock[scan[si] as usize] = v;
                                            si += 1;
                                        }
                                    } else {
                                        for _ in 0..run {
                                            ublock[scan[si] as usize] = self.get_value(SRC_COLORS)? as u8;
                                            si += 1;
                                        }
                                    }
                                    if i >= 63 {
                                        break;
                                    }
                                }
                                if i == 63 {
                                    ublock[scan[si] as usize] = self.get_value(SRC_COLORS)? as u8;
                                }
                            }
                            INTRA_BLOCK => {
                                dctblock = [0; 64];
                                dctblock[0] = self.get_value(SRC_INTRA_DC)?;
                                let (q, n) = self.read_dct_coeffs(gb, &mut dctblock, &mut coef_idx)?;
                                unquantize(&mut dctblock, &INTRA_QUANT[q], &coef_idx[..n]);
                                dsp::idct_put(&mut ublock, 0, 8, &dctblock);
                            }
                            FILL_BLOCK => {
                                let v = self.get_value(SRC_COLORS)? as u8;
                                fill(dst, at, stride, v, 16);
                            }
                            PATTERN_BLOCK => {
                                let col = [self.get_value(SRC_COLORS)? as u8, self.get_value(SRC_COLORS)? as u8];
                                for j in 0..8 {
                                    let mut v = self.get_value(SRC_PATTERN)?;
                                    for i in 0..8 {
                                        ublock[i + j * 8] = col[(v & 1) as usize];
                                        v >>= 1;
                                    }
                                }
                            }
                            RAW_BLOCK => {
                                for u in ublock.iter_mut() {
                                    *u = self.get_value(SRC_COLORS)? as u8;
                                }
                            }
                            _ => return Err(invalid(&format!("16x16 block type {blk}"))),
                        }
                        if blk != FILL_BLOCK {
                            dsp::scale_block(&ublock, dst, at, stride);
                        }
                        bx += 2;
                        continue;
                    }
                    MOTION_BLOCK => self.put_pixels(dst, prev, at, stride, ref_end)?,
                    RUN_BLOCK => {
                        let scan = &PATTERNS[gb.bits(4) as usize];
                        let mut si = 0;
                        let mut i = 0;
                        loop {
                            let run = self.get_value(SRC_RUN)? as usize + 1;
                            i += run;
                            if i > 64 {
                                return Err(invalid("run went out of bounds"));
                            }
                            if gb.bit() != 0 {
                                let v = self.get_value(SRC_COLORS)? as u8;
                                for _ in 0..run {
                                    dst[at + coordmap[scan[si] as usize]] = v;
                                    si += 1;
                                }
                            } else {
                                for _ in 0..run {
                                    dst[at + coordmap[scan[si] as usize]] = self.get_value(SRC_COLORS)? as u8;
                                    si += 1;
                                }
                            }
                            if i >= 63 {
                                break;
                            }
                        }
                        if i == 63 {
                            dst[at + coordmap[scan[si] as usize]] = self.get_value(SRC_COLORS)? as u8;
                        }
                    }
                    RESIDUE_BLOCK => {
                        self.put_pixels(dst, prev, at, stride, ref_end)?;
                        block = [0; 64];
                        let v = gb.bits(7) as i32;
                        read_residue(gb, &mut block, v)?;
                        dsp::add_pixels8(dst, at, stride, &block);
                    }
                    INTRA_BLOCK => {
                        dctblock = [0; 64];
                        dctblock[0] = self.get_value(SRC_INTRA_DC)?;
                        let (q, n) = self.read_dct_coeffs(gb, &mut dctblock, &mut coef_idx)?;
                        unquantize(&mut dctblock, &INTRA_QUANT[q], &coef_idx[..n]);
                        dsp::idct_put(dst, at, stride, &dctblock);
                    }
                    FILL_BLOCK => {
                        let v = self.get_value(SRC_COLORS)? as u8;
                        fill(dst, at, stride, v, 8);
                    }
                    INTER_BLOCK => {
                        self.put_pixels(dst, prev, at, stride, ref_end)?;
                        dctblock = [0; 64];
                        dctblock[0] = self.get_value(SRC_INTER_DC)?;
                        let (q, n) = self.read_dct_coeffs(gb, &mut dctblock, &mut coef_idx)?;
                        unquantize(&mut dctblock, &INTER_QUANT[q], &coef_idx[..n]);
                        dsp::idct_add(dst, at, stride, &dctblock);
                    }
                    PATTERN_BLOCK => {
                        let col = [self.get_value(SRC_COLORS)? as u8, self.get_value(SRC_COLORS)? as u8];
                        for i in 0..8 {
                            let mut v = self.get_value(SRC_PATTERN)?;
                            for j in 0..8 {
                                dst[at + i * stride + j] = col[(v & 1) as usize];
                                v >>= 1;
                            }
                        }
                    }
                    RAW_BLOCK => {
                        let b = &self.bundle[SRC_COLORS];
                        let src = self
                            .mem
                            .get(b.cur_ptr..b.cur_ptr + 64)
                            .ok_or_else(|| invalid("raw block past the bundles"))?;
                        for i in 0..8 {
                            dst[at + i * stride..at + i * stride + 8].copy_from_slice(&src[i * 8..i * 8 + 8]);
                        }
                        self.bundle[SRC_COLORS].cur_ptr += 64;
                    }
                    _ => return Err(invalid(&format!("block type {blk}"))),
                }
                bx += 1;
            }
        }
        gb.align32();
        Ok(())
    }

    fn put_pixels(
        &mut self,
        dst: &mut [u8],
        prev: Option<&[u8]>,
        at: usize,
        stride: usize,
        ref_end: usize,
    ) -> Result<(), Error> {
        let xoff = self.get_value(SRC_X_OFF)? as isize;
        let yoff = self.get_value(SRC_Y_OFF)? as isize;
        let r = at as isize + xoff + yoff * stride as isize;
        if r < 0 || r as usize > ref_end {
            return Err(invalid(&format!("copy out of bounds @{xoff}, {yoff}")));
        }
        copy8(dst, at, prev, r as usize, stride);
        Ok(())
    }

    fn read_tree(&self, gb: &mut Bits) -> Result<Tree, Error> {
        if gb.left() < 4 {
            return Err(invalid("truncated tree"));
        }
        let mut tree = Tree {
            vlc: gb.bits(4) as usize,
            syms: [0; 16],
        };
        if tree.vlc == 0 {
            for (i, s) in tree.syms.iter_mut().enumerate() {
                *s = i as u8;
            }
            return Ok(tree);
        }
        if gb.bit() != 0 {
            let mut len = gb.bits(3) as usize;
            let mut seen = [false; 16];
            for i in 0..=len {
                tree.syms[i] = gb.bits(4) as u8;
                seen[tree.syms[i] as usize] = true;
            }
            for (i, s) in seen.iter().enumerate() {
                if len >= 15 {
                    break;
                }
                if !s {
                    len += 1;
                    tree.syms[len] = i as u8;
                }
            }
        } else {
            let len = gb.bits(2) as usize;
            let mut input: [u8; 16] = std::array::from_fn(|i| i as u8);
            let mut out = [0u8; 16];
            for i in 0..=len {
                let size = 1 << i;
                let mut t = 0;
                while t < 16 {
                    merge(gb, &mut out[t..t + 2 * size], &input[t..t + 2 * size], size);
                    t += size << 1;
                }
                std::mem::swap(&mut input, &mut out);
            }
            tree.syms = input;
        }
        Ok(tree)
    }

    fn read_bundle(&mut self, gb: &mut Bits, n: usize) -> Result<(), Error> {
        if n == SRC_COLORS {
            for i in 0..16 {
                self.col_high[i] = self.read_tree(gb)?;
            }
            self.col_lastval = 0;
        }
        if n != SRC_INTRA_DC && n != SRC_INTER_DC {
            self.bundle[n].tree = self.read_tree(gb)?;
        }
        let b = &mut self.bundle[n];
        b.cur_dec = Some(b.start);
        b.cur_ptr = b.start;
        Ok(())
    }

    /// FFmpeg `CHECK_READ_VAL`: `Some((write position, count))` when new entries are due.
    fn check_read(&mut self, gb: &mut Bits, n: usize) -> Option<(usize, usize)> {
        let b = &mut self.bundle[n];
        let dec = b.cur_dec?;
        if dec > b.cur_ptr {
            return None;
        }
        let t = gb.bits(b.len) as usize;
        if t == 0 {
            b.cur_dec = None;
            return None;
        }
        Some((dec, t))
    }

    fn read_runs(&mut self, gb: &mut Bits) -> Result<(), Error> {
        let Some((dec, t)) = self.check_read(gb, SRC_RUN) else {
            return Ok(());
        };
        let end = dec + t;
        if end > self.bundle[SRC_RUN].end {
            return Err(invalid("run value went out of bounds"));
        }
        if gb.left() < 1 {
            return Err(invalid("truncated runs"));
        }
        if gb.bit() != 0 {
            let v = gb.bits(4) as u8;
            self.mem[dec..end].fill(v);
        } else {
            let tree = self.bundle[SRC_RUN].tree;
            for i in dec..end {
                let v = self.huff(gb, &tree);
                self.mem[i] = v;
            }
        }
        self.bundle[SRC_RUN].cur_dec = Some(end);
        Ok(())
    }

    fn read_motion_values(&mut self, gb: &mut Bits, n: usize) -> Result<(), Error> {
        let Some((dec, t)) = self.check_read(gb, n) else {
            return Ok(());
        };
        let end = dec + t;
        if end > self.bundle[n].end {
            return Err(invalid("too many motion values"));
        }
        if gb.left() < 1 {
            return Err(invalid("truncated motion values"));
        }
        let signed = |gb: &mut Bits, v: i32| -> i32 {
            if v != 0 {
                let sign = -(gb.bit() as i32);
                (v ^ sign) - sign
            } else {
                v
            }
        };
        if gb.bit() != 0 {
            let v = gb.bits(4) as i32;
            let v = signed(gb, v);
            self.mem[dec..end].fill(v as u8);
        } else {
            let tree = self.bundle[n].tree;
            for i in dec..end {
                let v = i32::from(self.huff(gb, &tree));
                self.mem[i] = signed(gb, v) as u8;
            }
        }
        self.bundle[n].cur_dec = Some(end);
        Ok(())
    }

    fn read_block_types(&mut self, gb: &mut Bits, n: usize) -> Result<(), Error> {
        let Some((dec, t)) = self.check_read(gb, n) else {
            return Ok(());
        };
        let end = dec + t;
        if end > self.bundle[n].end {
            return Err(invalid("too many block type values"));
        }
        if gb.left() < 1 {
            return Err(invalid("truncated block types"));
        }
        if gb.bit() != 0 {
            let v = gb.bits(4) as u8;
            self.mem[dec..end].fill(v);
        } else {
            let tree = self.bundle[n].tree;
            let mut last = 0u8;
            let mut i = dec;
            while i < end {
                let v = self.huff(gb, &tree);
                if v < 12 {
                    last = v;
                    self.mem[i] = v;
                    i += 1;
                } else {
                    let run = RLE_LENS[(v - 12) as usize];
                    if end - i < run {
                        return Err(invalid("block type run too long"));
                    }
                    self.mem[i..i + run].fill(last);
                    i += run;
                }
            }
        }
        self.bundle[n].cur_dec = Some(end);
        Ok(())
    }

    fn read_patterns(&mut self, gb: &mut Bits) -> Result<(), Error> {
        let Some((dec, t)) = self.check_read(gb, SRC_PATTERN) else {
            return Ok(());
        };
        let end = dec + t;
        if end > self.bundle[SRC_PATTERN].end {
            return Err(invalid("too many pattern values"));
        }
        let tree = self.bundle[SRC_PATTERN].tree;
        for i in dec..end {
            if gb.left() < 2 {
                return Err(invalid("truncated patterns"));
            }
            let lo = self.huff(gb, &tree);
            let hi = self.huff(gb, &tree);
            self.mem[i] = lo | (hi << 4);
        }
        self.bundle[SRC_PATTERN].cur_dec = Some(end);
        Ok(())
    }

    fn color(&mut self, gb: &mut Bits, tree: &Tree) -> u8 {
        let high = self.col_high[self.col_lastval];
        self.col_lastval = usize::from(self.huff(gb, &high));
        let v = ((self.col_lastval as u8) << 4) | self.huff(gb, tree);
        if self.version < b'i' {
            let sign = i32::from(v as i8 >> 7);
            ((((i32::from(v) & 0x7F) ^ sign) - sign) + 0x80) as u8
        } else {
            v
        }
    }

    fn read_colors(&mut self, gb: &mut Bits) -> Result<(), Error> {
        let Some((dec, t)) = self.check_read(gb, SRC_COLORS) else {
            return Ok(());
        };
        let end = dec + t;
        if end > self.bundle[SRC_COLORS].end {
            return Err(invalid("too many color values"));
        }
        if gb.left() < 1 {
            return Err(invalid("truncated colors"));
        }
        let tree = self.bundle[SRC_COLORS].tree;
        if gb.bit() != 0 {
            let v = self.color(gb, &tree);
            self.mem[dec..end].fill(v);
        } else {
            for i in dec..end {
                if gb.left() < 2 {
                    return Err(invalid("truncated colors"));
                }
                let v = self.color(gb, &tree);
                self.mem[i] = v;
            }
        }
        self.bundle[SRC_COLORS].cur_dec = Some(end);
        Ok(())
    }

    fn read_dcs(&mut self, gb: &mut Bits, n: usize, start_bits: u32, has_sign: bool) -> Result<(), Error> {
        let Some((dec, len)) = self.check_read(gb, n) else {
            return Ok(());
        };
        let end = self.bundle[n].end;
        let lead = start_bits - u32::from(has_sign);
        if gb.left() < lead as isize {
            return Err(invalid("truncated DC values"));
        }
        let mut v = gb.bits(lead) as i32;
        if v != 0 && has_sign {
            let sign = -(gb.bit() as i32);
            v = (v ^ sign) - sign;
        }
        let mut dst = dec;
        let put = |mem: &mut [u8], at: usize, v: i32| mem[at..at + 2].copy_from_slice(&(v as i16).to_le_bytes());
        if (end - dst) / 2 < 1 {
            return Err(invalid("too many DC values"));
        }
        put(&mut self.mem, dst, v);
        dst += 2;
        let len = len - 1;
        let mut i = 0;
        while i < len {
            let len2 = (len - i).min(8);
            if (end - dst) / 2 < len2 {
                return Err(invalid("too many DC values"));
            }
            let bsize = gb.bits(4);
            if bsize != 0 {
                for _ in 0..len2 {
                    let mut v2 = gb.bits(bsize) as i32;
                    if v2 != 0 {
                        let sign = -(gb.bit() as i32);
                        v2 = (v2 ^ sign) - sign;
                    }
                    v += v2;
                    put(&mut self.mem, dst, v);
                    dst += 2;
                    if !(-32768..=32767).contains(&v) {
                        return Err(invalid(&format!("DC value went out of bounds: {v}")));
                    }
                }
            } else {
                for _ in 0..len2 {
                    put(&mut self.mem, dst, v);
                    dst += 2;
                }
            }
            i += 8;
        }
        self.bundle[n].cur_dec = Some(dst);
        Ok(())
    }

    /// Next value of a bundle: unsigned bytes, signed motion bytes, or 16-bit DC values.
    #[inline(always)]
    fn get_value(&mut self, n: usize) -> Result<i32, Error> {
        let b = &mut self.bundle[n];
        let p = b.cur_ptr;
        if n < SRC_X_OFF || n == SRC_RUN {
            b.cur_ptr += 1;
            self.mem.get(p).map(|&v| i32::from(v))
        } else if n == SRC_X_OFF || n == SRC_Y_OFF {
            b.cur_ptr += 1;
            self.mem.get(p).map(|&v| i32::from(v as i8))
        } else {
            b.cur_ptr += 2;
            self.mem
                .get(p..p + 2)
                .map(|s| i32::from(i16::from_le_bytes([s[0], s[1]])))
        }
        .ok_or_else(|| invalid("bundle read past the end"))
    }

    /// Returns `(quantiser index, coefficient count)`.
    fn read_dct_coeffs(
        &self,
        gb: &mut Bits,
        block: &mut [i32; 64],
        coef_idx: &mut [usize; 64],
    ) -> Result<(usize, usize), Error> {
        let mut coef_list = [0usize; 128];
        let mut mode_list = [0u8; 128];
        let (mut list_start, mut list_end) = (64usize, 64usize);
        let mut coef_count = 0usize;

        if gb.left() < 4 {
            return Err(invalid("truncated DCT block"));
        }
        for (c, m) in [(4, 0), (24, 0), (44, 0), (1, 3), (2, 3), (3, 3)] {
            coef_list[list_end] = c;
            mode_list[list_end] = m;
            list_end += 1;
        }
        let mut put = |block: &mut [i32; 64], ccoef: usize, t: i32| -> Result<(), Error> {
            let at = *SCAN.get(ccoef).ok_or_else(|| invalid("DCT coefficient index"))? as usize;
            block[at] = t;
            *coef_idx
                .get_mut(coef_count)
                .ok_or_else(|| invalid("too many DCT coefficients"))? = ccoef;
            coef_count += 1;
            Ok(())
        };
        let value = |gb: &mut Bits, bits: i32| -> i32 {
            if bits == 0 {
                1 - ((gb.bit() as i32) << 1)
            } else {
                let t = (gb.bits(bits as u32) | (1 << bits)) as i32;
                let sign = -(gb.bit() as i32);
                (t ^ sign) - sign
            }
        };
        let mut bits = gb.bits(4) as i32 - 1;
        while bits >= 0 {
            let mut list_pos = list_start;
            while list_pos < list_end {
                if (mode_list[list_pos] == 0 && coef_list[list_pos] == 0) || gb.bit() == 0 {
                    list_pos += 1;
                    continue;
                }
                let mut ccoef = coef_list[list_pos];
                let mode = mode_list[list_pos];
                match mode {
                    0 | 2 => {
                        if mode == 0 {
                            coef_list[list_pos] = ccoef + 4;
                            mode_list[list_pos] = 1;
                        } else {
                            coef_list[list_pos] = 0;
                            mode_list[list_pos] = 0;
                            list_pos += 1;
                        }
                        for _ in 0..4 {
                            if gb.bit() != 0 {
                                if list_start == 0 {
                                    return Err(invalid("DCT list overflow"));
                                }
                                list_start -= 1;
                                coef_list[list_start] = ccoef;
                                mode_list[list_start] = 3;
                            } else {
                                let t = value(gb, bits);
                                put(block, ccoef, t)?;
                            }
                            ccoef += 1;
                        }
                    }
                    1 => {
                        mode_list[list_pos] = 2;
                        for _ in 0..3 {
                            ccoef += 4;
                            if list_end >= 128 {
                                return Err(invalid("DCT list overflow"));
                            }
                            coef_list[list_end] = ccoef;
                            mode_list[list_end] = 2;
                            list_end += 1;
                        }
                    }
                    _ => {
                        let t = value(gb, bits);
                        put(block, ccoef, t)?;
                        coef_list[list_pos] = 0;
                        mode_list[list_pos] = 0;
                        list_pos += 1;
                    }
                }
            }
            bits -= 1;
        }
        let q = gb.bits(4) as usize;
        Ok((q, coef_count))
    }
}

fn merge(gb: &mut Bits, dst: &mut [u8], src: &[u8], size: usize) {
    let (mut a, mut b) = (0usize, size);
    let (mut na, mut nb) = (size, size);
    let mut d = 0;
    loop {
        if gb.bit() == 0 {
            dst[d] = src[a];
            a += 1;
            na -= 1;
        } else {
            dst[d] = src[b];
            b += 1;
            nb -= 1;
        }
        d += 1;
        if na == 0 || nb == 0 {
            break;
        }
    }
    for _ in 0..na {
        dst[d] = src[a];
        a += 1;
        d += 1;
    }
    for _ in 0..nb {
        dst[d] = src[b];
        b += 1;
        d += 1;
    }
}

fn unquantize(block: &mut [i32; 64], quant: &[i32; 64], coef_idx: &[usize]) {
    let q = |v: i32, q: i32| (v as u32).wrapping_mul(q as u32) as i32 >> 11;
    block[0] = q(block[0], quant[0]);
    for &idx in coef_idx {
        let at = SCAN[idx] as usize;
        block[at] = q(block[at], quant[idx]);
    }
}

fn read_residue(gb: &mut Bits, block: &mut [i16; 64], mut masks_count: i32) -> Result<(), Error> {
    let mut coef_list = [0usize; 128];
    let mut mode_list = [0u8; 128];
    let (mut list_start, mut list_end) = (64usize, 64usize);
    let mut nz_coeff = [0usize; 64];
    let mut nz_count = 0usize;

    for (c, m) in [(4, 0), (24, 0), (44, 0), (0, 2)] {
        coef_list[list_end] = c;
        mode_list[list_end] = m;
        list_end += 1;
    }
    let mut mask: i32 = 1 << gb.bits(3);
    while mask != 0 {
        for &nz in &nz_coeff[..nz_count] {
            if gb.bit() == 0 {
                continue;
            }
            let b = &mut block[nz];
            *b = if *b < 0 {
                (*b as i32 - mask) as i16
            } else {
                (*b as i32 + mask) as i16
            };
            masks_count -= 1;
            if masks_count < 0 {
                return Ok(());
            }
        }
        let mut list_pos = list_start;
        while list_pos < list_end {
            if (coef_list[list_pos] == 0 && mode_list[list_pos] == 0) || gb.bit() == 0 {
                list_pos += 1;
                continue;
            }
            let mut ccoef = coef_list[list_pos];
            let mode = mode_list[list_pos];
            match mode {
                0 | 2 => {
                    if mode == 0 {
                        coef_list[list_pos] = ccoef + 4;
                        mode_list[list_pos] = 1;
                    } else {
                        coef_list[list_pos] = 0;
                        mode_list[list_pos] = 0;
                        list_pos += 1;
                    }
                    for _ in 0..4 {
                        if gb.bit() != 0 {
                            if list_start == 0 {
                                return Err(invalid("residue list overflow"));
                            }
                            list_start -= 1;
                            coef_list[list_start] = ccoef;
                            mode_list[list_start] = 3;
                        } else {
                            let at = *SCAN.get(ccoef).ok_or_else(|| invalid("residue index"))? as usize;
                            *nz_coeff.get_mut(nz_count).ok_or_else(|| invalid("too many residues"))? = at;
                            nz_count += 1;
                            let sign = -(gb.bit() as i32);
                            block[at] = ((mask ^ sign) - sign) as i16;
                            masks_count -= 1;
                            if masks_count < 0 {
                                return Ok(());
                            }
                        }
                        ccoef += 1;
                    }
                }
                1 => {
                    mode_list[list_pos] = 2;
                    for _ in 0..3 {
                        ccoef += 4;
                        if list_end >= 128 {
                            return Err(invalid("residue list overflow"));
                        }
                        coef_list[list_end] = ccoef;
                        mode_list[list_end] = 2;
                        list_end += 1;
                    }
                }
                _ => {
                    let at = *SCAN.get(ccoef).ok_or_else(|| invalid("residue index"))? as usize;
                    *nz_coeff.get_mut(nz_count).ok_or_else(|| invalid("too many residues"))? = at;
                    nz_count += 1;
                    let sign = -(gb.bit() as i32);
                    block[at] = ((mask ^ sign) - sign) as i16;
                    coef_list[list_pos] = 0;
                    mode_list[list_pos] = 0;
                    list_pos += 1;
                    masks_count -= 1;
                    if masks_count < 0 {
                        return Ok(());
                    }
                }
            }
        }
        mask >>= 1;
    }
    Ok(())
}

/// 8x8 copy from `src` (or, without a reference picture, from `dst` itself) row by row.
fn copy8(dst: &mut [u8], at: usize, src: Option<&[u8]>, from: usize, stride: usize) {
    for i in 0..8 {
        let (d, s) = (at + i * stride, from + i * stride);
        match src {
            Some(src) => dst[d..d + 8].copy_from_slice(&src[s..s + 8]),
            None => dst.copy_within(s..s + 8, d),
        }
    }
}

fn fill(dst: &mut [u8], at: usize, stride: usize, v: u8, size: usize) {
    for i in 0..size {
        dst[at + i * stride..at + i * stride + size].fill(v);
    }
}

/// The video packet of frame `index`: the frame's bytes after the audio packets of every track.
pub fn video_packet<'a>(data: &'a [u8], header: &Header, index: u32) -> Result<&'a [u8], Error> {
    let i = index as usize;
    let (start, end) = (header.offsets[i] as usize, header.offsets[i + 1] as usize);
    let mut frame = data.get(start..end).ok_or_else(|| invalid("frame outside the file"))?;
    for _ in 0..header.audio_tracks {
        let size = frame
            .get(..4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
            .ok_or_else(|| invalid("audio packet size"))?;
        if size > frame.len() - 4 {
            return Err(invalid("audio packet larger than the frame"));
        }
        frame = &frame[4 + size..];
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vlc_tables_are_complete_prefix_codes() {
        for (t, v) in build_vlcs().iter().enumerate() {
            assert!(v.table.iter().all(|&(_, len)| len > 0), "tree {t} has holes");
            for (sym, (&code, &len)) in TREE_BITS[t].iter().zip(&TREE_LENS[t]).enumerate() {
                assert_eq!(v.table[code as usize], (sym as u8, len));
            }
        }
    }

    #[test]
    fn bit_reader_is_lsb_first_and_clamps() {
        let buf = [0b1010_0110u8, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut gb = Bits {
            buf: &buf,
            size: 16,
            idx: 0,
        };
        assert_eq!(gb.bits(1), 0);
        assert_eq!(gb.bits(3), 0b011);
        assert_eq!(gb.bits(6), 0b11_1010);
        gb.skip(100);
        assert_eq!(gb.idx, 24);
        assert_eq!(gb.bits(8), 0);
        assert!(gb.left() < 0);
    }

    #[test]
    fn strides_follow_ffmpeg_pool() {
        assert_eq!(aligned_strides(256), (256, 128));
        assert_eq!(aligned_strides(720), (768, 384));
        assert_eq!(aligned_strides(2048), (2048, 1024));
        assert_eq!(aligned_strides(100), (128, 64));
    }

    #[test]
    fn idct_of_dc_only_block_is_flat() {
        let mut block = [0i32; 64];
        block[0] = 100 << 8;
        let mut out = [0u8; 64];
        dsp::idct_put(&mut out, 0, 8, &block);
        assert!(out.iter().all(|&v| v == 100));
    }
}
