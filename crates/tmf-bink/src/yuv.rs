//! YUV 4:2:0 (BT.601, studio range) to RGBA for decoded Bink pictures.
//!
//! Fixed-point conversion with libswscale's rounding (x86 `yuv420_rgb32`: 16-bit `pmulhw` products of
//! `value << 3` with the coefficients of `ff_yuv2rgb_c_init_tables`, chroma nearest without interpolation), so the
//! RGBA is byte for byte what `ffmpeg -pix_fmt rgba` gives for the same file. Gray files follow ffmpeg's
//! `format=gray` path (luma table of the generic scaler).

use crate::native::Planes;

const Y_COEFF: i32 = 9539;
const Y_OFFSET: i32 = 128;
const VR_COEFF: i32 = 13075;
const UB_COEFF: i32 = 16525;
const UG_COEFF: i32 = -3209;
const VG_COEFF: i32 = -6660;
/// `255 / 219` in 16.16.
const GRAY_COEFF: i32 = 76309;

const fn mulhi(a: i32, b: i32) -> i32 {
    (a * b) >> 16
}

const fn chroma(coeff: i32) -> [i16; 256] {
    let mut t = [0i16; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = mulhi(((i as i32) << 3) - 1024, coeff) as i16;
        i += 1;
    }
    t
}

const fn luma_tables() -> ([i16; 256], [u8; 256]) {
    let (mut y, mut gray) = ([0i16; 256], [0u8; 256]);
    let mut i = 0;
    while i < 256 {
        y[i] = mulhi(((i as i32) << 3) - Y_OFFSET, Y_COEFF) as i16;
        let g = (GRAY_COEFF * (i as i32 - 16) + 0x8000) >> 16;
        gray[i] = if g < 0 {
            0
        } else if g > 255 {
            255
        } else {
            g as u8
        };
        i += 1;
    }
    (y, gray)
}

static LUMA: ([i16; 256], [u8; 256]) = luma_tables();
static RV_TAB: [i16; 256] = chroma(VR_COEFF);
static GU_TAB: [i16; 256] = chroma(UG_COEFF);
static GV_TAB: [i16; 256] = chroma(VG_COEFF);
static BU_TAB: [i16; 256] = chroma(UB_COEFF);

#[inline(always)]
fn clip(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// RGBA8 of one picture, rows top to bottom. `gray`: header flag bit 17, the file carries no chroma.
pub fn to_rgba(p: &Planes, width: usize, height: usize, gray: bool, out: &mut [u8]) {
    let [ys, us, vs, as_] = p.stride;
    let cw = width.div_ceil(2);
    let (y_tab, gray_tab) = &LUMA;
    for y in 0..height {
        let yrow = &p.data[0][y * ys..y * ys + width];
        let px = out[y * width * 4..(y + 1) * width * 4].as_chunks_mut::<4>().0;
        if gray {
            for (o, &l) in px.iter_mut().zip(yrow) {
                let g = gray_tab[usize::from(l)];
                *o = [g, g, g, 255];
            }
        } else {
            let urow = &p.data[1][(y / 2) * us..(y / 2) * us + cw];
            let vrow = &p.data[2][(y / 2) * vs..(y / 2) * vs + cw];
            for (((o, l), &u), &v) in px.chunks_mut(2).zip(yrow.chunks(2)).zip(urow).zip(vrow) {
                let (u, v) = (usize::from(u), usize::from(v));
                let r = i32::from(RV_TAB[v]);
                let g = i32::from(GU_TAB[u]) + i32::from(GV_TAB[v]);
                let b = i32::from(BU_TAB[u]);
                for (o, &l) in o.iter_mut().zip(l) {
                    let yy = i32::from(y_tab[usize::from(l)]);
                    *o = [clip(yy + r), clip(yy + g), clip(yy + b), 255];
                }
            }
        }
        if !p.data[3].is_empty() {
            let arow = &p.data[3][y * as_..y * as_ + width];
            for (o, &a) in px.iter_mut().zip(arow) {
                o[3] = a;
            }
        }
    }
}
