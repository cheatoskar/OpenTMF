// Bink DSP routines: Rust port of FFmpeg's libavcodec/binkdsp.c (FFmpeg n9.0.2,
// commit 946fcce07b6dcd0331c8cc609192aeff5e1924f8).
//
// Copyright (c) 2009 Konstantin Shishkov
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

//! 8x8 inverse DCT and block helpers. Results wrap to `u8` like the C stores (no clamping).

const A1: i32 = 2896;
const A2: i32 = 2217;
const A3: i32 = 3784;
const A4: i32 = -5352;

#[inline(always)]
fn mul(x: i32, y: i32) -> i32 {
    (x as u32).wrapping_mul(y as u32) as i32 >> 11
}

/// One 1-D pass over `src[base + k * step]`, `k = 0..8`.
#[inline(always)]
fn transform(src: &[i32], base: usize, step: usize) -> [i32; 8] {
    let s = |k: usize| src[base + k * step];
    let a0 = s(0).wrapping_add(s(4));
    let a1 = s(0).wrapping_sub(s(4));
    let a2 = s(2).wrapping_add(s(6));
    let a3 = mul(A1, s(2).wrapping_sub(s(6)));
    let a4 = s(5).wrapping_add(s(3));
    let a5 = s(5).wrapping_sub(s(3));
    let a6 = s(1).wrapping_add(s(7));
    let a7 = s(1).wrapping_sub(s(7));
    let b0 = a4.wrapping_add(a6);
    let b1 = mul(A3, a5.wrapping_add(a7));
    let b2 = mul(A4, a5).wrapping_sub(b0).wrapping_add(b1);
    let b3 = mul(A1, a6.wrapping_sub(a4)).wrapping_sub(b2);
    let b4 = mul(A2, a7).wrapping_add(b3).wrapping_sub(b1);
    [
        a0.wrapping_add(a2).wrapping_add(b0),
        a1.wrapping_add(a3).wrapping_sub(a2).wrapping_add(b2),
        a1.wrapping_sub(a3).wrapping_add(a2).wrapping_add(b3),
        a0.wrapping_sub(a2).wrapping_sub(b4),
        a0.wrapping_sub(a2).wrapping_add(b4),
        a1.wrapping_sub(a3).wrapping_add(a2).wrapping_sub(b3),
        a1.wrapping_add(a3).wrapping_sub(a2).wrapping_sub(b2),
        a0.wrapping_add(a2).wrapping_sub(b0),
    ]
}

#[inline(always)]
fn munge_row(x: i32) -> i32 {
    x.wrapping_add(0x7F) >> 8
}

/// Column pass into `temp` (row-major 8x8).
fn columns(block: &[i32; 64]) -> [i32; 64] {
    let mut temp = [0i32; 64];
    for i in 0..8 {
        if (1..8).all(|k| block[i + 8 * k] == 0) {
            for k in 0..8 {
                temp[i + 8 * k] = block[i];
            }
        } else {
            let out = transform(block, i, 8);
            for k in 0..8 {
                temp[i + 8 * k] = out[k];
            }
        }
    }
    temp
}

pub(crate) fn idct_put(dst: &mut [u8], at: usize, stride: usize, block: &[i32; 64]) {
    let temp = columns(block);
    for i in 0..8 {
        let out = transform(&temp, 8 * i, 1);
        let row = &mut dst[at + i * stride..at + i * stride + 8];
        for (d, v) in row.iter_mut().zip(out) {
            *d = munge_row(v) as u8;
        }
    }
}

pub(crate) fn idct_add(dst: &mut [u8], at: usize, stride: usize, block: &[i32; 64]) {
    let temp = columns(block);
    for i in 0..8 {
        let out = transform(&temp, 8 * i, 1);
        let row = &mut dst[at + i * stride..at + i * stride + 8];
        for (d, v) in row.iter_mut().zip(out) {
            *d = (*d as i32).wrapping_add(munge_row(v)) as u8;
        }
    }
}

/// Doubles an 8x8 block to 16x16.
pub(crate) fn scale_block(src: &[u8; 64], dst: &mut [u8], at: usize, stride: usize) {
    for j in 0..8 {
        let r0 = at + 2 * j * stride;
        for i in 0..8 {
            let v = src[j * 8 + i];
            dst[r0 + 2 * i] = v;
            dst[r0 + 2 * i + 1] = v;
            dst[r0 + stride + 2 * i] = v;
            dst[r0 + stride + 2 * i + 1] = v;
        }
    }
}

pub(crate) fn add_pixels8(dst: &mut [u8], at: usize, stride: usize, block: &[i16; 64]) {
    for i in 0..8 {
        let row = &mut dst[at + i * stride..at + i * stride + 8];
        for (j, d) in row.iter_mut().enumerate() {
            *d = (*d as i32).wrapping_add(block[i * 8 + j] as i32) as u8;
        }
    }
}
