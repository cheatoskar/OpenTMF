//! Both sides' names burnt into compare photos (TMVS image.cpp:97-180 `textMask`, `drawSplitLabels`; MIT).

/// `rgba`: rows top-down; `at`: the split's line, 0..1 from the left.
pub fn burn(rgba: &mut [u8], (width, height): (u32, u32), at: f32, left: &str, right: &str) {
    burn_with(rgba, (width as i32, height as i32), at, left, right, text_mask);
}

type Mask = (Vec<u8>, i32, i32);

fn burn_with(rgba: &mut [u8], (width, height): (i32, i32), at: f32, left: &str, right: &str, mask: impl Fn(&str, i32) -> Option<Mask>) {
    let text_height = (height * 22 / 1000).max(12);
    let (pad_x, pad_y) = (text_height / 2, text_height / 6);
    let margin = text_height * 4 / 5;
    // Clear of the split's line.
    let line = if height >= 1080 { height / 540 } else { 1 };
    let gap = 2 * line + text_height / 2;
    let x = (at.clamp(0.0, 1.0) * width as f32 + 0.5) as i32;
    for (on_right, name) in [(false, left), (true, right)] {
        let Some((cover, tw, th)) = mask(name, text_height) else { continue };
        let (box_w, box_h) = (tw + 2 * pad_x, th + 2 * pad_y);
        // A side too narrow for its name gets none.
        let box_x = if on_right { x + gap } else { x - gap - box_w };
        let box_y = height - margin - box_h;
        if box_x < margin / 2 || box_x + box_w > width - margin / 2 || box_y < 0 {
            continue;
        }
        for y in 0..box_h {
            for i in 0..box_w {
                let (tx, ty) = (i - pad_x, y - pad_y);
                let c = if (0..tw).contains(&tx) && (0..th).contains(&ty) { i32::from(cover[(ty * tw + tx) as usize]) } else { 0 };
                let at = ((box_y + y) as usize * width as usize + (box_x + i) as usize) * 4;
                for v in &mut rgba[at..at + 3] {
                    let dark = i32::from(*v) * 2 / 5;
                    *v = (dark + (235 - dark) * c / 255) as u8;
                }
            }
        }
    }
}

/// A line of text as coverage, drawn by GDI with grey anti-aliasing.
#[cfg(windows)]
fn text_mask(text: &str, pixel_height: i32) -> Option<Mask> {
    use windows_sys::Win32::Foundation::SIZE;
    use windows_sys::Win32::Graphics::Gdi::*;
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return None;
    }
    let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
    // SAFETY: plain GDI calls on objects made here; the bitmap's bits are read while it lives.
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let font = CreateFontW(
            -pixel_height,
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_TT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            face.as_ptr(),
        );
        let old_font = SelectObject(dc, font);
        let mut size = SIZE { cx: 0, cy: 0 };
        let mut out = None;
        if !font.is_null() && GetTextExtentPoint32W(dc, wide.as_ptr(), wide.len() as i32, &mut size) != 0 && size.cx > 0 && size.cy > 0 {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = size.cx;
            info.bmiHeader.biHeight = -size.cy;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if !bitmap.is_null() && !bits.is_null() {
                let old = SelectObject(dc, bitmap);
                let n = size.cx as usize * size.cy as usize;
                std::ptr::write_bytes(bits.cast::<u8>(), 0, n * 4);
                SetTextColor(dc, 0x00FF_FFFF);
                SetBkMode(dc, TRANSPARENT as i32);
                let ok = TextOutW(dc, 0, 0, wide.as_ptr(), wide.len() as i32) != 0;
                GdiFlush();
                if ok {
                    let px = std::slice::from_raw_parts(bits.cast::<u8>(), n * 4);
                    out = Some((px.chunks_exact(4).map(|p| p[1]).collect(), size.cx, size.cy));
                }
                SelectObject(dc, old);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
        }
        SelectObject(dc, old_font);
        if !font.is_null() {
            DeleteObject(font);
        }
        DeleteDC(dc);
        out
    }
}

/// Deviation: no names where there is no GDI.
#[cfg(not(windows))]
fn text_mask(_: &str, _: i32) -> Option<Mask> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stand_beside_the_line_and_never_over_it() {
        let (w, h) = (400, 200);
        // 12 px text: a box 40 + 12 by 12 + 4, 9 from the bottom, 8 from the line.
        let mask = |_: &str, th: i32| Some((vec![255; 40 * th as usize], 40, th));
        let mut p = vec![100u8; w * h * 4];
        burn_with(&mut p, (w as i32, h as i32), 0.5, "a", "b", mask);
        let at = |x: usize, y: usize| p[(y * w + x) * 4];
        let y = h - 9 - 8;
        assert_eq!([at(200 - 8 - 52, y), at(200 - 9, y), at(200 - 8, y), at(200 + 7, y), at(200 + 8, y)], [40, 40, 100, 100, 40]);
        assert_eq!(at(200 + 8 + 6, y), 235, "the text");
        assert_eq!((at(170, h - 9), at(170, h - 9 - 17)), (100, 100));
        let mut p = vec![100u8; w * h * 4];
        burn_with(&mut p, (w as i32, h as i32), 0.05, "a", "b", mask);
        assert_eq!(p[(y * w + 5) * 4], 100, "no room left of the line");
        assert_eq!(p[(y * w + 30) * 4], 40);
    }

    #[cfg(windows)]
    #[test]
    fn gdi_draws_the_text() {
        let (cover, w, h) = text_mask("Game", 24).unwrap();
        assert!(w > 30 && h >= 24 && cover.len() == (w * h) as usize);
        assert!(cover.iter().any(|&c| c > 200) && cover[0] == 0);
    }
}
