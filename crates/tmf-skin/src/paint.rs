//! Layer model of the painter: a base skin image, layers with brushes and fills, flattened into the skin texture.
//!
//! Composition follows the game's painter shaders (`PainterBlendLayer`, `PaintWithAlpha`, see
//!): where a layer covers with coverage `a`, `rgb = lerp(skin.rgb, layer.rgb, a)`
//! and `alpha = lerp(skin.alpha, gloss, a)`. The skin's alpha is the car's gloss: 0 matt, 0.5 glossy, 1 metallic.
//! Everything here works in the texture's own (UV) space; projecting a brush from the screen onto the car is up to
//! the host.

use crate::Rgba8;

/// 8-bit coverage image: the shape of a brush or a part-of-the-car mask.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mask {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Mask {
    /// Round brush of `size` texels; `hardness` 1 is a hard edge, 0 fades linearly from the centre.
    pub fn round(size: u32, hardness: f32) -> Mask {
        let size = size.max(1);
        let mut data = Vec::with_capacity((size * size) as usize);
        let r = size as f32 / 2.0;
        for y in 0..size {
            for x in 0..size {
                let d = ((x as f32 + 0.5 - r).hypot(y as f32 + 0.5 - r)) / r;
                let edge = hardness.clamp(0.0, 0.999);
                let c = if d >= 1.0 { 0.0 } else if d <= edge { 1.0 } else { (1.0 - d) / (1.0 - edge) };
                data.push((c * 255.0 + 0.5) as u8);
            }
        }
        Mask { width: size, height: size, data }
    }

    pub fn square(size: u32) -> Mask {
        let size = size.max(1);
        Mask { width: size, height: size, data: vec![255; (size * size) as usize] }
    }

    /// Coverage from one channel of an image (`channel` 0..4); a sticker's shape is its alpha (3).
    pub fn from_channel(img: &Rgba8, channel: usize) -> Mask {
        Mask { width: img.width, height: img.height, data: img.data.as_chunks::<4>().0.iter().map(|p| p[channel.min(3)]).collect() }
    }

    fn sample(&self, x: f32, y: f32) -> f32 {
        if x < 0.0 || y < 0.0 || x >= self.width as f32 || y >= self.height as f32 {
            return 0.0;
        }
        let (fx, fy) = ((x - 0.5).max(0.0), (y - 0.5).max(0.0));
        let (x0, y0) = (fx as u32, fy as u32);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let at = |x: u32, y: u32| self.data[(y * self.width + x) as usize] as f32 / 255.0;
        let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
        let bottom = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
        top * (1.0 - ty) + bottom * ty
    }
}

#[derive(Clone, Debug)]
pub struct Brush {
    pub mask: Mask,
    /// Length of the mask's longer side in texels.
    pub size: f32,
    /// Radians, counter-clockwise on the image as it appears on screen.
    pub angle: f32,
    pub color: [u8; 3],
    /// 0..1, the painter's "transparency" slider inverted.
    pub opacity: f32,
}

impl Brush {
    pub fn round(size: f32, hardness: f32, color: [u8; 3]) -> Brush {
        Brush { mask: Mask::round(64, hardness), size, angle: 0.0, color, opacity: 1.0 }
    }
}

/// A paint layer: straight-alpha pixels (alpha = coverage) plus the gloss it writes where it covers.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub name: String,
    pub pixels: Rgba8,
    /// 0..1 (skin alpha / 255) written under the layer's coverage.
    pub gloss: f32,
    /// 0..1, scales the coverage when flattening.
    pub opacity: f32,
    pub visible: bool,
}

/// Composites one texel in place following `PaintWithAlpha_PC2` / `PainterBlendLayer`:
/// RGB and gloss alpha interpolate independently with coverage `a`.
#[inline]
pub fn blend_texel(dst: &mut [u8; 4], rgb: [u8; 3], a: f32, gloss: f32) {
    let a = a.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let ga = (gloss.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    if a >= 1.0 - 1e-4 {
        *dst = [rgb[0], rgb[1], rgb[2], ga];
        return;
    }
    let mix = |from: u8, to: u8| (from as f32 + (to as f32 - from as f32) * a + 0.5) as u8;
    dst[0] = mix(dst[0], rgb[0]);
    dst[1] = mix(dst[1], rgb[1]);
    dst[2] = mix(dst[2], rgb[2]);
    dst[3] = mix(dst[3], ga);
}

/// Bleeds UV island boundary texels (`valid == true`) up to `radius` pixels into gutter space so mipmaps
/// do not pull background texels across seams (gutter bitmap creation).
pub fn dilate_uv_gutter(img: &mut Rgba8, valid: &[bool], radius: u32) {
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 || valid.len() != w * h || radius == 0 {
        return;
    }
    let mut cur_valid = valid.to_vec();
    let mut next_valid = cur_valid.clone();
    let mut next_data = img.data.clone();
    for _ in 0..radius {
        let mut any = false;
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if cur_valid[idx] {
                    continue;
                }
                let mut sum = [0u32; 4];
                let mut cnt = 0u32;
                for dy in -1isize..=1 {
                    let ny = y as isize + dy;
                    if ny < 0 || ny >= h as isize {
                        continue;
                    }
                    for dx in -1isize..=1 {
                        let nx = x as isize + dx;
                        if nx < 0 || nx >= w as isize || (dx == 0 && dy == 0) {
                            continue;
                        }
                        let nidx = ny as usize * w + nx as usize;
                        if cur_valid[nidx] {
                            let o = nidx * 4;
                            for c in 0..4 {
                                sum[c] += img.data[o + c] as u32;
                            }
                            cnt += 1;
                        }
                    }
                }
                if cnt > 0 {
                    let o = idx * 4;
                    for c in 0..4 {
                        next_data[o + c] = ((sum[c] + cnt / 2) / cnt) as u8;
                    }
                    next_valid[idx] = true;
                    any = true;
                }
            }
        }
        img.data.copy_from_slice(&next_data);
        cur_valid.copy_from_slice(&next_valid);
        if !any {
            break;
        }
    }
}

/// `src` over the pixel at (`x`, `y`) of `layer` with coverage `a`.
fn over(dst: [u8; 4], rgb: [u8; 3], a: f32) -> [u8; 4] {
    let da = dst[3] as f32 / 255.0;
    let out_a = a + da * (1.0 - a);
    if out_a <= 0.0 {
        return [0; 4];
    }
    let mix = |s: u8, d: u8| ((s as f32 * a + d as f32 * da * (1.0 - a)) / out_a + 0.5) as u8;
    [mix(rgb[0], dst[0]), mix(rgb[1], dst[1]), mix(rgb[2], dst[2]), (out_a * 255.0 + 0.5) as u8]
}

impl Layer {
    pub fn new(name: &str, width: u32, height: u32) -> Layer {
        Layer { name: name.into(), pixels: Rgba8::new(width, height, [0; 4]), gloss: 0.5, opacity: 1.0, visible: true }
    }

    pub fn clear(&mut self) {
        self.pixels.data.fill(0);
    }

    /// Paints one brush imprint centred on `(cx, cy)` (texels).
    pub fn stamp(&mut self, brush: &Brush, cx: f32, cy: f32) {
        let (mw, mh) = (brush.mask.width as f32, brush.mask.height as f32);
        let scale = brush.size / mw.max(mh);
        if scale <= 0.0 {
            return;
        }
        let radius = 0.5 * scale * mw.hypot(mh);
        let (x0, x1) = ((cx - radius).floor().max(0.0) as u32, ((cx + radius).ceil().max(0.0) as u32).min(self.pixels.width));
        let (y0, y1) = ((cy - radius).floor().max(0.0) as u32, ((cy + radius).ceil().max(0.0) as u32).min(self.pixels.height));
        let (s, c) = brush.angle.sin_cos();
        for y in y0..y1 {
            for x in x0..x1 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                // Into mask space: undo the rotation, then the scale.
                let (u, v) = ((dx * c + dy * s) / scale + mw / 2.0, (-dx * s + dy * c) / scale + mh / 2.0);
                let a = brush.mask.sample(u, v) * brush.opacity.clamp(0.0, 1.0);
                if a > 0.0 {
                    let d = self.pixels.pixel(x, y);
                    self.pixels.set_pixel(x, y, over(d, brush.color, a));
                }
            }
        }
    }

    /// Imprints along the segment, spaced a quarter of the brush size.
    pub fn stroke(&mut self, brush: &Brush, from: [f32; 2], to: [f32; 2]) {
        let len = (to[0] - from[0]).hypot(to[1] - from[1]);
        let step = (brush.size * 0.25).max(1.0);
        let n = (len / step).ceil().max(1.0) as u32;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            self.stamp(brush, from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t);
        }
    }

    /// Fills the layer with `color`, limited to `mask` (the red channel of a sub-object mask) when given.
    pub fn fill(&mut self, color: [u8; 3], mask: Option<&Rgba8>) {
        for y in 0..self.pixels.height {
            for x in 0..self.pixels.width {
                let a = match mask {
                    Some(m) if m.width > 0 && m.height > 0 => {
                        m.pixel(x * m.width / self.pixels.width, y * m.height / self.pixels.height)[0] as f32 / 255.0
                    }
                    _ => 1.0,
                };
                if a > 0.0 {
                    let d = self.pixels.pixel(x, y);
                    self.pixels.set_pixel(x, y, over(d, color, a));
                }
            }
        }
    }
}

/// Base skin image plus layers, bottom to top.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub base: Rgba8,
    pub layers: Vec<Layer>,
}

impl Document {
    /// Plain colour (`gloss` 0..1 into the alpha channel).
    pub fn new(width: u32, height: u32, color: [u8; 3], gloss: f32) -> Document {
        let a = (gloss.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        Document { base: Rgba8::new(width, height, [color[0], color[1], color[2], a]), layers: Vec::new() }
    }

    /// Starts from an existing skin (alpha = gloss).
    pub fn from_skin(skin: Rgba8) -> Document {
        Document { base: skin, layers: Vec::new() }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.base.width, self.base.height)
    }

    pub fn add_layer(&mut self, name: &str) -> usize {
        let (w, h) = self.size();
        self.layers.push(Layer::new(name, w, h));
        self.layers.len() - 1
    }

    pub fn remove_layer(&mut self, i: usize) -> Option<Layer> {
        (i < self.layers.len()).then(|| self.layers.remove(i))
    }

    /// Moves layer `i` to position `to` (0 = bottom).
    pub fn move_layer(&mut self, i: usize, to: usize) {
        if i < self.layers.len() {
            let l = self.layers.remove(i);
            self.layers.insert(to.min(self.layers.len()), l);
        }
    }

    /// Applies a layer to an image as the painter's blend shader does.
    fn blend(dst: &mut Rgba8, l: &Layer) {
        let gloss = (l.gloss.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        for (d, s) in dst.data.as_chunks_mut::<4>().0.iter_mut().zip(l.pixels.data.as_chunks::<4>().0) {
            let a = s[3] as f32 / 255.0 * l.opacity.clamp(0.0, 1.0);
            if a > 0.0 {
                let lerp = |from: u8, to: u8| (from as f32 + (to as f32 - from as f32) * a + 0.5) as u8;
                d[0] = lerp(d[0], s[0]);
                d[1] = lerp(d[1], s[1]);
                d[2] = lerp(d[2], s[2]);
                d[3] = lerp(d[3], gloss);
            }
        }
    }

    /// The skin texture: base with all visible layers applied.
    pub fn flatten(&self) -> Rgba8 {
        let mut out = self.base.clone();
        for l in self.layers.iter().filter(|l| l.visible) {
            Self::blend(&mut out, l);
        }
        out
    }

    /// Bakes layer `i` into the one below (or the base for layer 0).
    pub fn merge_down(&mut self, i: usize) {
        if i >= self.layers.len() {
            return;
        }
        let l = self.layers.remove(i);
        if !l.visible {
            return;
        }
        if i == 0 {
            Self::blend(&mut self.base, &l);
        } else {
            // Stays a layer: straight-alpha "over" of the upper layer on the lower one.
            let below = &mut self.layers[i - 1];
            for (d, s) in below.pixels.data.as_chunks_mut::<4>().0.iter_mut().zip(l.pixels.data.as_chunks::<4>().0) {
                let a = s[3] as f32 / 255.0 * l.opacity.clamp(0.0, 1.0);
                if a > 0.0 {
                    *d = over(*d, [s[0], s[1], s[2]], a);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_blend_follows_the_painter_shader() {
        let mut doc = Document::new(8, 8, [200, 0, 0], 0.0);
        let i = doc.add_layer("blue");
        doc.layers[i].gloss = 1.0;
        doc.layers[i].fill([0, 0, 200], None);
        doc.layers[i].opacity = 0.5;
        let out = doc.flatten().pixel(3, 3);
        assert_eq!(out, [100, 0, 100, 128]);
        doc.layers[i].visible = false;
        assert_eq!(doc.flatten().pixel(3, 3), [200, 0, 0, 0]);
    }

    #[test]
    fn fill_respects_a_mask_of_another_size() {
        let mut mask = Rgba8::new(2, 1, [0, 0, 0, 255]);
        mask.set_pixel(1, 0, [255, 255, 255, 255]);
        let mut l = Layer::new("l", 8, 4);
        l.fill([10, 20, 30], Some(&mask));
        assert_eq!(l.pixels.pixel(1, 2), [0; 4]);
        assert_eq!(l.pixels.pixel(6, 2), [10, 20, 30, 255]);
    }

    #[test]
    fn round_brush_stamps_a_disc_and_strokes_connect() {
        let mut l = Layer::new("l", 64, 64);
        let brush = Brush::round(10.0, 1.0, [255, 255, 255]);
        l.stamp(&brush, 20.0, 20.0);
        assert_eq!(l.pixels.pixel(20, 20)[3], 255);
        assert_eq!(l.pixels.pixel(20, 28)[3], 0, "outside the disc");
        assert_eq!(l.pixels.pixel(10, 10)[3], 0);
        l.stroke(&brush, [20.0, 40.0], [50.0, 40.0]);
        assert!((20..=50).all(|x| l.pixels.pixel(x, 40)[3] == 255));
        // A soft brush is weaker at its rim than in the middle.
        let mut soft = Layer::new("s", 32, 32);
        soft.stamp(&Brush::round(20.0, 0.0, [1, 2, 3]), 16.0, 16.0);
        assert!(soft.pixels.pixel(16, 16)[3] > soft.pixels.pixel(23, 16)[3]);
    }

    #[test]
    fn brush_rotation_turns_the_shape() {
        let mut wide = Mask::square(16);
        wide.height = 4;
        wide.data.truncate(16 * 4);
        let brush = Brush { mask: wide, size: 16.0, angle: std::f32::consts::FRAC_PI_2, color: [255; 3], opacity: 1.0 };
        let mut l = Layer::new("l", 32, 32);
        l.stamp(&brush, 16.0, 16.0);
        assert!(l.pixels.pixel(16, 9)[3] > 200, "vertical bar after a quarter turn");
        assert_eq!(l.pixels.pixel(9, 16)[3], 0);
    }

    #[test]
    fn merging_and_ordering() {
        let mut doc = Document::new(4, 4, [0, 0, 0], 0.0);
        doc.add_layer("a");
        doc.add_layer("b");
        doc.layers[0].fill([255, 0, 0], None);
        doc.layers[1].fill([0, 255, 0], None);
        let before = doc.flatten();
        doc.merge_down(0);
        assert_eq!(doc.layers.len(), 1);
        assert_eq!(doc.flatten().pixel(0, 0)[..3], before.pixel(0, 0)[..3]);
        doc.add_layer("c");
        doc.move_layer(1, 0);
        assert_eq!(doc.layers[0].name, "c");
    }

    #[test]
    fn gutter_dilation_bleeds_edge_texels() {
        let mut img = Rgba8::new(4, 4, [0, 0, 0, 0]);
        img.set_pixel(1, 1, [200, 40, 20, 255]);
        let mut valid = vec![false; 16];
        valid[1 * 4 + 1] = true;
        dilate_uv_gutter(&mut img, &valid, 1);
        assert_eq!(img.pixel(2, 1), [200, 40, 20, 255]);
        assert_eq!(img.pixel(3, 3), [0, 0, 0, 0]);
    }
}
