//! Car painter (`FramePaintVehicle` / `CGameCtnPainter`): 3D garage stage with projective UV painting,
//! orbital camera, SubObject masks, Text-to-Bitmap, hotkeys (`DialogPainterHelp`), `FrameDialogSaveAs` and
//! `FrameAskYesNo` on unsaved exit.

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::path::{Path, PathBuf};

use egui::{Color32, Key, Pos2, Rect, Sense, TextureHandle, Vec2};
use tmf_menu::scene::{Catalog, Runtime};
use tmf_menu::screens;
use tmf_skin::paint::{Brush, Document, Mask, blend_texel, dilate_uv_gutter};
use tmf_skin::{Rgba8, SkinZip};

use crate::orig::{Map, OrigUi, Panel};
use crate::painter_3d::{self, CarHit, CarTarget, OrbitCam};

pub const FRAME: &str = "FramePaintVehicle";

/// Visible thumbnail slots in `GridButtons` (the game sets 7).
const VISIBLE_THUMBS: usize = 7;
const MAX_UNDO: usize = 8;

/// Initial color of the painter on open: `(0.22745, 0.4784, 0.6588)`.
const INIT_COLOR: [u8; 3] = [58, 122, 168];

/// Skin folder of a car per environment (`Skins\Vehicles\<folder>`) and the skin texture size.
pub fn car_of(environment: &str) -> Option<(&'static str, (u32, u32))> {
    Some(match environment.to_ascii_lowercase().as_str() {
        "stadium" => ("StadiumCar", (2048, 2048)),
        "speed" | "desert" => ("American", (1024, 1024)),
        "rally" => ("Rally", (1024, 1024)),
        "alpine" | "snow" => ("SnowCar", (1024, 2048)),
        "island" => ("SportCar", (1024, 2048)),
        "coast" => ("CoastCar", (1024, 2048)),
        "bay" => ("BayCar", (1024, 1024)),
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Fill,
    Brush,
    Sticker,
    Layer,
}

impl Tool {
    fn image(self) -> &'static str {
        match self {
            Tool::Fill => "FillPattern.tga",
            Tool::Brush => "Brush.tga",
            Tool::Sticker => "Sticker.tga",
            Tool::Layer => "Layer.dds",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Active modal dialog over `FramePaintVehicle`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Help,
    BackConfirm,
    SaveAs,
}

/// One entry of a tool's or sub-object's image list.
struct Entry {
    name: String,
    dir: PathBuf,
}

#[derive(Clone)]
struct ModeParams {
    color: [u8; 3],
    scale: f32,
    transparency: f32,
    shininess: f32,
}

pub struct PainterMode {
    pub environment: String,
    pub car: &'static str,
    pub name: String,
    doc: Document,
    undo: Vec<Rgba8>,
    redo: Vec<Rgba8>,
    pub tool: Tool,
    pub hue: f32,
    pub sat: f32,
    pub val: f32,
    pub custom: [[u8; 3]; 5],
    /// 0 opaque .. 1 transparent (`SliderTransparency`).
    pub transparency: f32,
    /// Per-mode scale (`Painter.PainterSetting.Gbx` ranges).
    pub scale: f32,
    pub shininess: f32,
    pub angle: f32,
    pub symmetry: bool,
    pub draw_line: bool,
    pub color_picker: bool,
    mode_params: [ModeParams; 4],
    entries: [Vec<Entry>; 4],
    sub_objects: Vec<Entry>,
    pub sub_selecting: bool,
    pub active_sub: Option<usize>,
    sub_masks: HashMap<usize, Option<Rgba8>>,
    sub_thumbs: HashMap<usize, Option<TextureHandle>>,
    sub_all_thumb: Option<TextureHandle>,
    pub selected: [usize; 4],
    pub grid_offset: [usize; 4],
    pub sub_offset: usize,
    images: HashMap<(usize, usize), Option<Rgba8>>,
    thumbs: HashMap<(usize, usize), Option<TextureHandle>>,
    view: Option<TextureHandle>,
    dirty: bool,
    stroke_from: Option<[f32; 2]>,
    pub text_input: String,
    text_bitmap: Option<Rgba8>,
    pub use_text_bitmap: bool,
    pub status: String,
    pub saved: Option<PathBuf>,
    pub modified: bool,
    preview_pending: bool,
    pub want_quit: bool,
    pub dialog: Option<DialogKind>,
    pub save_name_buf: String,
    pub save_existing: Vec<String>,
    // 3D state
    pub orbit_cam: OrbitCam,
    pub car_target: Option<CarTarget>,
    pub stage_loaded: bool,
    uv_mask: Vec<bool>,
    fade_brush: Option<Mask>,
    fade_sticker: Option<Mask>,
    hover_hit: Option<CarHit>,
    hover_dirty: bool,
    preview_buf: Option<Rgba8>,
    line_anchor: Option<CarHit>,
    drag_last_px: Option<Pos2>,
    drag_last_hit: Option<CarHit>,
    touched: Vec<u32>,
    stamp_id: u32,
}

fn read_image(path: &Path) -> Option<Rgba8> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if ext == "dds" {
        let d = tmf_skin::dds::read(&std::fs::read(path).ok()?).ok()?;
        return Some(d.base().clone());
    }
    let img = image::open(path).ok()?.to_rgba8();
    Some(Rgba8 { width: img.width(), height: img.height(), data: img.into_raw() })
}

pub(crate) fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h6 = (h.rem_euclid(1.0)) * 6.0;
    let (i, f) = (h6.floor() as i32, h6 - h6.floor());
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [(r * 255.0 + 0.5) as u8, (g * 255.0 + 0.5) as u8, (b * 255.0 + 0.5) as u8]
}

/// Greys get the hue 0.5 (analysis of the original executable).
pub(crate) fn to_hsv(c: [u8; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let d = mx - mn;
    let h = if d == 0.0 {
        0.5
    } else if mx == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if mx == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h, if mx == 0.0 { 0.0 } else { d / mx }, mx)
}

/// Hue bar and saturation/value field of a `CControlColorChooser2`; `unit` is the size of one menu unit.
pub(crate) fn draw_chooser(p: &egui::Painter, hue: Rect, sv: Rect, unit: Vec2, (h0, s0, v0): (f32, f32, f32)) {
    let column = |mesh: &mut egui::epaint::Mesh, x: f32, y: [f32; 2], c: [Color32; 2]| {
        let n = mesh.vertices.len() as u32;
        for (y, color) in y.into_iter().zip(c) {
            mesh.vertices.push(egui::epaint::Vertex { pos: Pos2::new(x, y), uv: egui::epaint::WHITE_UV, color });
        }
        if n >= 2 {
            mesh.indices.extend_from_slice(&[n - 2, n - 1, n, n - 1, n + 1, n]);
        }
    };
    let rgb = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
    // The bar is a small texture, filtered between its texel centres.
    let mut mesh = egui::epaint::Mesh::default();
    let own: Vec<[u8; 3]> = (0..24).map(|i| hsv((i as f32 + 0.5) / 24.0, 1.0, 1.0)).collect();
    let texels = crate::orig::HUES.get().filter(|t| !t.is_empty()).unwrap_or(&own);
    let y = [hue.top(), hue.bottom()];
    let at = |i: usize| hue.left() + hue.width() * (i as f32 + 0.5) / texels.len() as f32;
    column(&mut mesh, hue.left(), y, [rgb(texels[0]); 2]);
    for (i, t) in texels.iter().enumerate() {
        column(&mut mesh, at(i), y, [rgb(*t); 2]);
    }
    column(&mut mesh, hue.right(), y, [rgb(texels[texels.len() - 1]); 2]);
    p.add(egui::Shape::mesh(mesh));
    // White to the hue, times black upwards; both ramps end half a texel of an 8x8 texture before the edges (measured on
    // `mediatracker/19`: flat for 1/16 of the field on each side).
    let h = hsv(h0, 1.0, 1.0);
    const STEPS: usize = 16;
    let ramp = |i: usize| ((i as f32 * 8.0 / STEPS as f32 - 0.5) / 7.0).clamp(0.0, 1.0);
    for row in 0..STEPS {
        let mut mesh = egui::epaint::Mesh::default();
        let y = [row, row + 1].map(|r| sv.top() + sv.height() * r as f32 / STEPS as f32);
        for i in 0..=STEPS {
            let s = ramp(i);
            let c = [row, row + 1].map(|r| rgb(h.map(|c| ((255.0 + (f32::from(c) - 255.0) * s) * (1.0 - ramp(r)) + 0.5) as u8)));
            column(&mut mesh, sv.left() + sv.width() * i as f32 / STEPS as f32, y, c);
        }
        p.add(egui::Shape::mesh(mesh));
    }
    // Markers as in the reference: a square filled with the hue (black frame) on the bar, a square filled with the
    // current colour (light frame) on the field; sizes measured there.
    let c = hsv(h0, s0, v0);
    let hm = Rect::from_center_size(Pos2::new(hue.left() + hue.width() * h0, hue.center().y), Vec2::new(0.0275 * unit.x, 0.033 * unit.y));
    p.rect(hm, 0.0, Color32::from_rgb(h[0], h[1], h[2]), (2.5, Color32::BLACK), egui::StrokeKind::Inside);
    let sm = Rect::from_center_size(
        Pos2::new(sv.left() + sv.width() * s0, sv.top() + sv.height() * (1.0 - v0)),
        Vec2::new(0.0338 * unit.x, 0.0296 * unit.y),
    );
    p.rect(sm, 0.0, Color32::from_rgb(c[0], c[1], c[2]), (2.5, Color32::from_gray(200)), egui::StrokeKind::Inside);
    p.rect_stroke(sm, 0.0, (1.0, Color32::BLACK), egui::StrokeKind::Outside);
}

fn put_texel(dst: &mut Rgba8, x: u32, y: u32, rgb: [u8; 3], a: f32, gloss: f32) {
    if a <= 0.0 || x >= dst.width || y >= dst.height {
        return;
    }
    let idx = ((y * dst.width + x) * 4) as usize;
    let mut out = [dst.data[idx], dst.data[idx + 1], dst.data[idx + 2], dst.data[idx + 3]];
    blend_texel(&mut out, rgb, a, gloss);
    dst.data[idx..idx + 4].copy_from_slice(&out);
}

impl PainterMode {
    pub fn new(environment: &str, game_dir: &Path) -> Result<PainterMode, String> {
        let (car, (w, h)) = car_of(environment).ok_or_else(|| format!("no car for \"{environment}\""))?;
        let painter_dir = tmf_paths::child_ci(&tmf_paths::child_ci(game_dir, "GameData"), "Painter");
        let list = |sub: &str, by_car: bool| -> Vec<Entry> {
            let mut dir = tmf_paths::child_ci(&painter_dir, sub);
            if by_car {
                dir = tmf_paths::child_ci(&dir, car);
            }
            let mut v: Vec<Entry> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| Some(Entry { name: e.file_name().into_string().ok()?, dir: e.path() }))
                .collect();
            v.sort_by_key(|e| e.name.to_ascii_lowercase());
            v
        };
        let entries = [list("FillPatterns", false), list("Stencils", false), list("Stickers", false), list("Layers", true)];
        let sub_objects = list("SubObjects", true);
        let (hue, sat, val) = to_hsv(INIT_COLOR);
        let mut selected = [0usize; 4];
        if let Some(i) = entries[Tool::Brush.index()].iter().position(|e| e.name == "_Roundsharp") {
            selected[Tool::Brush.index()] = i;
        }
        let mut doc = Document::new(w, h, [200, 200, 200], 0.5);
        // Apply base PreLight ambient occlusion if available in GameData\Painter\Layers\<Car>\PreLight.
        if let Some(pre) = entries[Tool::Layer.index()].iter().find(|e| e.name.eq_ignore_ascii_case("PreLight"))
            && let Some(img) = read_image(&tmf_paths::child_ci(&pre.dir, "Layer.dds"))
        {
            let img = if (img.width, img.height) == (w, h) { img } else { img.resized(w, h) };
            for y in 0..h {
                for x in 0..w {
                    let p = img.pixel(x, y);
                    put_texel(&mut doc.base, x, y, [p[0], p[1], p[2]], p[3] as f32 / 255.0, 0.5);
                }
            }
        }
        let mode_params = [
            ModeParams { color: INIT_COLOR, scale: 0.1, transparency: 0.0, shininess: 0.5 },
            ModeParams { color: INIT_COLOR, scale: 0.1, transparency: 0.0, shininess: 0.5 },
            ModeParams { color: INIT_COLOR, scale: 0.25, transparency: 0.0, shininess: 0.5 },
            ModeParams { color: INIT_COLOR, scale: 1.0, transparency: 0.0, shininess: 0.5 },
        ];
        Ok(PainterMode {
            environment: environment.to_string(),
            car,
            name: String::new(),
            doc,
            undo: Vec::new(),
            redo: Vec::new(),
            // Opening the painter ends by choosing the fill mode (painter mode 1).
            tool: Tool::Fill,
            hue,
            sat,
            val,
            custom: [INIT_COLOR, [250, 200, 20], [30, 120, 220], [250, 250, 250], [20, 20, 20]],
            transparency: 0.0,
            scale: 0.1,
            shininess: 0.5,
            angle: 0.0,
            symmetry: false,
            draw_line: false,
            color_picker: false,
            mode_params,
            entries,
            sub_objects,
            sub_selecting: false,
            active_sub: None,
            sub_masks: HashMap::new(),
            sub_thumbs: HashMap::new(),
            sub_all_thumb: None,
            selected,
            grid_offset: [0; 4],
            sub_offset: 0,
            images: HashMap::new(),
            thumbs: HashMap::new(),
            view: None,
            dirty: true,
            stroke_from: None,
            text_input: String::new(),
            text_bitmap: None,
            use_text_bitmap: false,
            status: String::new(),
            saved: None,
            modified: false,
            preview_pending: true,
            want_quit: false,
            dialog: None,
            save_name_buf: String::new(),
            save_existing: Vec::new(),
            orbit_cam: OrbitCam::default(),
            car_target: None,
            stage_loaded: false,
            uv_mask: Vec::new(),
            fade_brush: None,
            fade_sticker: None,
            hover_hit: None,
            hover_dirty: false,
            preview_buf: None,
            line_anchor: None,
            drag_last_px: None,
            drag_last_hit: None,
            touched: vec![0; (w * h) as usize],
            stamp_id: 0,
        })
    }

    pub fn set_car_target(&mut self, model: &tmf_scene::CarModel, packs: Option<&Path>) {
        let target = CarTarget::from_model(model);
        let (w, h) = self.doc.size();
        self.uv_mask = target.uv_island_mask(w, h);
        self.car_target = Some(target);
        if let Some(p) = packs {
            let (b, s) = painter_3d::load_fade_masks(p);
            self.fade_brush = b;
            self.fade_sticker = s;
        }
        self.preview_pending = true;
    }

    /// `Painter.PainterSetting.Gbx` scale bounds per mode.
    pub fn scale_bounds(&self) -> (f32, f32) {
        let is_text = self.use_text_bitmap && self.text_bitmap.is_some();
        match self.tool {
            Tool::Fill => (0.01, 1.0),
            Tool::Brush => if is_text { (0.06, 1.0) } else { (0.01, 2.0) },
            Tool::Sticker => if is_text { (0.1, 3.0) } else { (0.03, 3.0) },
            Tool::Layer => (0.0, 1.0),
        }
    }

    pub fn set_scale(&mut self, s: f32) {
        let (lo, hi) = self.scale_bounds();
        self.scale = s.clamp(lo, hi);
        self.hover_dirty = true;
    }

    pub fn add_scale(&mut self, delta: f32) {
        self.set_scale(self.scale + delta);
    }

    pub fn set_tool(&mut self, next: Tool) {
        let cur = self.tool.index();
        self.mode_params[cur] = ModeParams {
            color: self.color(),
            scale: self.scale,
            transparency: self.transparency,
            shininess: self.shininess,
        };
        self.sub_selecting = false;
        self.draw_line = false;
        self.line_anchor = None;
        self.color_picker = false;
        self.tool = next;
        let p = self.mode_params[next.index()].clone();
        self.set_color(p.color);
        self.scale = p.scale;
        self.transparency = p.transparency;
        self.shininess = p.shininess;
        self.hover_dirty = true;
    }

    pub fn color(&self) -> [u8; 3] {
        hsv(self.hue, self.sat, self.val)
    }

    pub fn set_color(&mut self, c: [u8; 3]) {
        (self.hue, self.sat, self.val) = to_hsv(c);
        self.hover_dirty = true;
    }

    pub fn pixel_at(&self, fx: f32, fy: f32) -> [u8; 4] {
        let (w, h) = self.doc.size();
        self.doc.flatten().pixel(((fx * w as f32) as u32).min(w - 1), ((fy * h as f32) as u32).min(h - 1))
    }

    /// Texture coordinates under the pointer (scripts).
    pub fn hover_uv(&self) -> Option<[f32; 2]> {
        self.hover_hit.as_ref().map(|h| h.uv)
    }

    pub fn flattened(&self) -> Rgba8 {
        self.doc.flatten()
    }

    pub fn size_texels(&self) -> (u32, u32) {
        self.doc.size()
    }

    pub fn count(&self, tool: Tool) -> usize {
        self.entries[tool.index()].len()
    }

    pub fn entry_name(&self, tool: Tool, i: usize) -> Option<&str> {
        self.entries[tool.index()].get(i).map(|e| e.name.as_str())
    }

    fn active_sub_mask(&mut self) -> Option<Rgba8> {
        let idx = self.active_sub?;
        if !self.sub_masks.contains_key(&idx) {
            let img = self.sub_objects.get(idx).and_then(|e| read_image(&tmf_paths::child_ci(&e.dir, "SubObject.dds")));
            self.sub_masks.insert(idx, img);
        }
        self.sub_masks.get(&idx)?.clone()
    }

    fn active_stamp_and_tint(&mut self) -> Option<(Rgba8, Option<[u8; 3]>, bool)> {
        if self.use_text_bitmap
            && let Some(bmp) = &self.text_bitmap
        {
            return Some((bmp.clone(), Some(self.color()), true));
        }
        let sel = self.selected[self.tool.index()];
        let img = self.image(self.tool, sel)?.clone();
        match self.tool {
            Tool::Brush => Some((img, Some(self.color()), false)),
            Tool::Sticker => Some((img, None, false)),
            _ => None,
        }
    }

    /// The painted skin for `SceneRenderer::set_car_skin`; includes a live 3D hover stamp preview.
    pub fn preview(&mut self) -> Option<Rgba8> {
        let need_skin = std::mem::take(&mut self.preview_pending);
        let want_hover = self.car_target.is_some()
            && !self.color_picker
            && !self.sub_selecting
            && self.dialog.is_none()
            && matches!(self.tool, Tool::Brush | Tool::Sticker);
        if !need_skin && !self.hover_dirty {
            return None;
        }
        self.hover_dirty = false;
        if !want_hover || self.hover_hit.is_none() {
            if need_skin || self.preview_buf.take().is_some() {
                return Some(self.doc.flatten());
            }
            return None;
        }
        let hit = self.hover_hit?;
        if !hit.paintable {
            if need_skin || self.preview_buf.take().is_some() {
                return Some(self.doc.flatten());
            }
            return None;
        }
        let Some((stamp, tint, _is_text)) = self.active_stamp_and_tint() else {
            return need_skin.then(|| self.doc.flatten());
        };
        let sub_mask = self.active_sub_mask();
        let mut img = self.doc.flatten();
        let world_r = self.world_radius();
        let op = (1.0 - self.transparency) * 0.85;
        let mut id = self.next_stamp_id();
        let id2 = if self.symmetry { self.next_stamp_id() } else { 0 };
        let fade: Option<&Mask> = None;
        let target = self.car_target.as_ref()?;
        target.project_stamp(
            &hit,
            world_r,
            self.angle,
            &stamp,
            tint,
            op,
            self.shininess,
            sub_mask.as_ref(),
            fade,
            &mut img,
            &mut self.touched,
            id,
            false,
        );
        if self.symmetry {
            id = id2;
            target.project_stamp(
                &painter_3d::mirror_hit(hit),
                world_r,
                -self.angle,
                &stamp,
                tint,
                op,
                self.shininess,
                sub_mask.as_ref(),
                fade,
                &mut img,
                &mut self.touched,
                id,
                true,
            );
        }
        self.preview_buf = Some(img.clone());
        Some(img)
    }

    fn world_radius(&self) -> f32 {
        (self.scale * 1.45).max(0.025)
    }

    fn next_stamp_id(&mut self) -> u32 {
        self.stamp_id = self.stamp_id.wrapping_add(1);
        if self.stamp_id == 0 {
            self.touched.fill(0);
            self.stamp_id = 1;
        }
        self.stamp_id
    }

    fn image(&mut self, tool: Tool, i: usize) -> Option<&Rgba8> {
        let key = (tool.index(), i);
        if !self.images.contains_key(&key) {
            let img = self.entries[key.0].get(i).and_then(|e| read_image(&tmf_paths::child_ci(&e.dir, tool.image())));
            self.images.insert(key, img);
        }
        self.images.get(&key)?.as_ref()
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.doc.base.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.doc.base, prev));
            self.changed();
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.doc.base, next));
            self.changed();
        }
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.modified = true;
        self.preview_pending = true;
    }

    /// Commits one 3D stamp (and its X-mirrored counterpart if `symmetry` is enabled) onto `doc.base`.
    pub fn stamp_3d(&mut self, hit: CarHit) {
        if !hit.paintable {
            return;
        }
        let Some((stamp, tint, _is_text)) = self.active_stamp_and_tint() else { return };
        let sub_mask = self.active_sub_mask();
        let world_r = self.world_radius();
        let op = 1.0 - self.transparency;
        let gloss = self.shininess;
        let angle = self.angle;
        let sym = self.symmetry;
        let id1 = self.next_stamp_id();
        let id2 = if sym { self.next_stamp_id() } else { 0 };
        let Some(target) = &self.car_target else { return };
        let fade: Option<&Mask> = None;
        target.project_stamp(
            &hit,
            world_r,
            angle,
            &stamp,
            tint,
            op,
            gloss,
            sub_mask.as_ref(),
            fade,
            &mut self.doc.base,
            &mut self.touched,
            id1,
            false,
        );
        if sym {
            target.project_stamp(
                &painter_3d::mirror_hit(hit),
                world_r,
                -angle,
                &stamp,
                tint,
                op,
                gloss,
                sub_mask.as_ref(),
                fade,
                &mut self.doc.base,
                &mut self.touched,
                id2,
                true,
            );
        }
        self.changed();
    }

    /// Paints a continuous brush path between two 3D hits along camera rays (`DrawLine` / drag).
    pub fn stroke_3d_segment(&mut self, cam: &tmf_render::Camera, a: Pos2, b: Pos2, ppp: f32, size_px: [f32; 2]) {
        let dist_px = a.distance(b);
        let step_px = (self.world_radius() * 140.0).clamp(4.0, 14.0);
        let steps = (dist_px / step_px).ceil().clamp(1.0, 48.0) as u32;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let p = Pos2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            if let Some((orig, dir)) = self.orbit_cam.ray(cam, [p.x * ppp, p.y * ppp], size_px)
                && let Some(ref target) = self.car_target
                && let Some(hit) = target.raycast(orig, dir, self.orbit_cam.cam_up())
            {
                self.stamp_3d(hit);
            }
        }
    }

    pub fn draw_line_3d(&mut self, a: CarHit, b: CarHit) {
        let len = a.pos.distance(b.pos);
        let step = (self.world_radius() * 0.35).max(0.02);
        let n = (len / step).ceil().clamp(1.0, 96.0) as u32;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let hit = CarHit {
                pos: a.pos.lerp(b.pos, t),
                normal: a.normal.lerp(b.normal, t).try_normalize().unwrap_or(a.normal),
                cam_up: a.cam_up,
                uv: [a.uv[0] + (b.uv[0] - a.uv[0]) * t, a.uv[1] + (b.uv[1] - a.uv[1]) * t],
                paintable: true,
            };
            self.stamp_3d(hit);
        }
    }

    fn brush_2d(&mut self) -> Option<Brush> {
        let size = self.scale * self.doc.size().0.max(self.doc.size().1) as f32 * 0.5;
        let sel = self.selected[Tool::Brush.index()];
        let mask = if self.use_text_bitmap {
            self.text_bitmap.as_ref().map(|i| Mask::from_channel(i, 3))
        } else {
            self.image(Tool::Brush, sel).map(|i| Mask::from_channel(i, 3))
        }?;
        Some(Brush { mask, size: size.max(2.0), angle: self.angle, color: self.color(), opacity: 1.0 - self.transparency })
    }

    fn texel(&self, f: [f32; 2]) -> [f32; 2] {
        let (w, h) = self.doc.size();
        [f[0] * w as f32, f[1] * h as f32]
    }

    /// 2D fallback brush stroke from `from` to `to` (fractions of the texture), mirrored when symmetry is on.
    pub fn stroke(&mut self, from: [f32; 2], to: [f32; 2]) {
        let Some(brush) = self.brush_2d() else { return };
        let (a, b) = (self.texel(from), self.texel(to));
        let mut layer = tmf_skin::paint::Layer::new("tmp", self.doc.base.width, self.doc.base.height);
        layer.stroke(&brush, a, b);
        if self.symmetry {
            let w = self.doc.size().0 as f32;
            layer.stroke(&brush, [w - a[0], a[1]], [w - b[0], b[1]]);
        }
        let gloss = self.shininess;
        for (dst, src) in self.doc.base.data.as_chunks_mut::<4>().0.iter_mut().zip(layer.pixels.data.as_chunks::<4>().0) {
            if src[3] > 0 {
                blend_texel(dst, [src[0], src[1], src[2]], src[3] as f32 / 255.0, gloss);
            }
        }
        self.changed();
    }

    /// 2D fallback sticker imprint centred at `at` (fractions of the texture).
    pub fn sticker(&mut self, at: [f32; 2]) {
        let Some((img, tint, _)) = self.active_stamp_and_tint() else { return };
        let (w, h) = self.doc.size();
        let long = self.scale * w.max(h) as f32;
        let k = long / img.width.max(img.height) as f32;
        let (c, op) = (self.texel(at), 1.0 - self.transparency);
        let (x0, x1) = ((c[0] - long / 2.0).max(0.0) as u32, ((c[0] + long / 2.0) as u32).min(w));
        let (y0, y1) = ((c[1] - long / 2.0).max(0.0) as u32, ((c[1] + long / 2.0) as u32).min(h));
        let gloss = self.shininess;
        for y in y0..y1 {
            for x in x0..x1 {
                let (u, v) = (((x as f32 + 0.5 - c[0]) / k + img.width as f32 / 2.0) as i32, ((y as f32 + 0.5 - c[1]) / k + img.height as f32 / 2.0) as i32);
                if u < 0 || v < 0 || u >= img.width as i32 || v >= img.height as i32 {
                    continue;
                }
                let p = img.pixel(u as u32, v as u32);
                let rgb = tint.unwrap_or([p[0], p[1], p[2]]);
                put_texel(&mut self.doc.base, x, y, rgb, p[3] as f32 / 255.0 * op, gloss);
            }
        }
        self.changed();
    }

    /// Fills the skin (or active SubObject) with the chosen colour.
    pub fn fill_color(&mut self) {
        self.checkpoint();
        let (w, h) = self.doc.size();
        let (c, op, gloss) = (self.color(), 1.0 - self.transparency, self.shininess);
        let sub = self.active_sub_mask();
        for y in 0..h {
            for x in 0..w {
                let a = sub.as_ref().map_or(op, |m| {
                    op * m.pixel((x * m.width / w).min(m.width - 1), (y * m.height / h).min(m.height - 1))[2] as f32 / 255.0
                });
                put_texel(&mut self.doc.base, x, y, c, a, gloss);
            }
        }
        self.changed();
    }

    /// Fills the skin with the chosen pattern, tiled at the chosen scale.
    pub fn fill_pattern(&mut self) {
        let sel = self.selected[Tool::Fill.index()];
        let Some(img) = self.image(Tool::Fill, sel).cloned() else { return };
        self.checkpoint();
        let (w, h) = self.doc.size();
        let tile = (self.scale * 2.0 * w as f32).max(8.0);
        let k = tile / img.width as f32;
        let (op, gloss) = (1.0 - self.transparency, self.shininess);
        let sub = self.active_sub_mask();
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (((x as f32 / k) as u32) % img.width, ((y as f32 / k) as u32) % img.height);
                let p = img.pixel(u, v);
                let a = sub.as_ref().map_or(op, |m| {
                    op * m.pixel((x * m.width / w).min(m.width - 1), (y * m.height / h).min(m.height - 1))[2] as f32 / 255.0
                });
                put_texel(&mut self.doc.base, x, y, [p[0], p[1], p[2]], a, gloss);
            }
        }
        self.changed();
    }

    /// Applies the chosen layer image directly over the skin (`PainterBlendLayer`).
    pub fn apply_layer(&mut self) {
        let sel = self.selected[Tool::Layer.index()];
        let Some(img) = self.image(Tool::Layer, sel).cloned() else { return };
        self.checkpoint();
        let (w, h) = self.doc.size();
        let img = if (img.width, img.height) == (w, h) { img } else { img.resized(w, h) };
        let (op, gloss) = (1.0 - self.transparency, self.shininess);
        let sub = self.active_sub_mask();
        for y in 0..h {
            for x in 0..w {
                let p = img.pixel(x, y);
                let mut a = p[3] as f32 / 255.0 * op;
                if let Some(m) = &sub {
                    a *= m.pixel((x * m.width / w).min(m.width - 1), (y * m.height / h).min(m.height - 1))[2] as f32 / 255.0;
                }
                put_texel(&mut self.doc.base, x, y, [p[0], p[1], p[2]], a, gloss);
            }
        }
        self.changed();
    }

    pub fn open_save_as(&mut self) {
        self.save_name_buf = self.name.clone();
        self.save_existing = tmf_skin::own_skins_root()
            .map(|r| {
                let dir = r.join(self.car);
                let mut names: Vec<String> = std::fs::read_dir(dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        p.extension()?.eq_ignore_ascii_case("zip").then(|| p.file_stem().map(|s| s.to_string_lossy().into_owned())).flatten()
                    })
                    .collect();
                names.sort_by_key(|s| s.to_ascii_lowercase());
                names
            })
            .unwrap_or_default();
        self.dialog = Some(DialogKind::SaveAs);
    }

    /// Writes the skin zip below our own data folder with UV gutter dilation (`GutterCreateBitmap`).
    pub fn save(&mut self) -> Result<PathBuf, String> {
        let mut flat = self.doc.flatten();
        if !self.uv_mask.is_empty() {
            dilate_uv_gutter(&mut flat, &self.uv_mask, 2);
        }
        let mut zip = SkinZip::new(flat.clone());
        zip.set_icon(&flat.resized(128, 128));
        let p = tmf_skin::save_skin(self.car, &self.name, &zip).map_err(|e| e.to_string())?;
        self.status = format!("saved {}", crate::state::log_path(&p));
        self.saved = Some(p.clone());
        self.modified = false;
        Ok(p)
    }

    /// Opens an existing skin zip; its file name becomes the skin name.
    pub fn open_skin(&mut self, p: &Path) -> Result<(), String> {
        let z = SkinZip::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let (w, h) = self.doc.size();
        let img = if (z.diffuse.width, z.diffuse.height) == (w, h) { z.diffuse.clone() } else { z.diffuse.resized(w, h) };
        self.doc = Document::from_skin(img);
        self.name = p.file_stem().and_then(|s| s.to_str()).map(|s| s.trim_end_matches(".zip").to_string()).unwrap_or_default();
        self.saved = Some(p.to_path_buf());
        self.undo.clear();
        self.redo.clear();
        self.changed();
        self.modified = false;
        Ok(())
    }

    /// Loads the skin saved before.
    pub fn reload(&mut self) -> Result<(), String> {
        let p = self.saved.clone().ok_or("nothing saved yet")?;
        let z = SkinZip::read(&p).map_err(|e| e.to_string())?;
        self.doc = Document::from_skin(z.diffuse.clone());
        self.undo.clear();
        self.redo.clear();
        self.changed();
        self.modified = false;
        self.status = "skin reloaded".into();
        Ok(())
    }

    /// Flattened skin for 2D fallback display (alpha forced opaque).
    fn view_image(&self) -> egui::ColorImage {
        let flat = self.doc.flatten();
        let shown = if flat.width > 1024 { flat.resized(1024, flat.height * 1024 / flat.width) } else { flat };
        let mut px = shown.data.clone();
        for p in px.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        egui::ColorImage::from_rgba_unmultiplied([shown.width as usize, shown.height as usize], &px)
    }

    fn request_back(&mut self) {
        if self.modified {
            self.dialog = Some(DialogKind::BackConfirm);
        } else {
            self.want_quit = true;
        }
    }
}

/// Buttons of `FramePaintVehicle`, their icon cell and control style.
const ICONS: [(&str, &str, u32); 21] = [
    ("ButtonFill", "PainterButtonMainMode", 0),
    ("ButtonBrush", "PainterButtonMainMode", 3),
    ("ButtonSticker", "PainterButtonMainMode", 2),
    ("ButtonLayer", "PainterButtonMainMode", 1),
    ("ButtonSubObject", "PainterButtonMainMode", 9),
    ("ButtonPaintSymmetry", "PainterButtonMainMode", 8),
    ("ButtonColorPicker", "PainterButtonMainMode", 10),
    ("ButtonStepImagesOnRight", "PainterButtonMainMode", 11),
    ("ButtonStepImagesOnLeft", "PainterButtonMainMode", 12),
    ("ButtonBack", "PainterButtonSystem", 0),
    ("ButtonSave", "PainterButtonSystem", 1),
    ("ButtonSaveAs", "PainterButtonSystem", 2),
    ("ButtonReload", "PainterButtonSystem", 3),
    ("ButtonHelp", "PainterButtonSystem", 4),
    ("ButtonUndo", "PainterButtonSystem", 5),
    ("ButtonRedo", "PainterButtonSystem", 6),
    ("ButtonCustomColor0", "PainterPersonalColorButton", 0),
    ("ButtonCustomColor1", "PainterPersonalColorButton", 0),
    ("ButtonCustomColor2", "PainterPersonalColorButton", 0),
    ("ButtonCustomColor3", "PainterPersonalColorButton", 0),
    ("ButtonCustomColor4", "PainterPersonalColorButton", 0),
];

const LEAVE_QUESTION: &str = "You have modified this skin\ndo you really want to exit without saving ?";

/// Line advance of `TextStaticSmall` in menu units, measured on our own dialog (37 px of 1329).
const MESSAGE_LINE: f32 = 0.042;

/// The original lays out `GridContent` (message, then the buttons under it)
/// and fits `QuadBg` around it. `screens::ask_yes_no` places for one line; each further line moves the
/// buttons down by a line and the background's bottom edge with them.
fn fit_ask_dialog(root: &mut tmf_menu::model::Item, lines: usize) {
    // The window background is the sibling of `GridContent`, not the `QuadBg` inside the cards.
    fn grow(it: &mut tmf_menu::model::Item, extra: f32) -> bool {
        if it.children.iter().any(|c| c.id.as_deref() == Some("GridContent"))
            && let Some(bg) = it.children.iter_mut().find(|c| c.id.as_deref() == Some("QuadBg"))
        {
            let mut archive = (*bg.node.archive).clone();
            if let Some(node) = archive.nodes.get_mut(&bg.node.index) {
                for (name, v) in &mut node.fields {
                    if *name == "box"
                        && let tmf_menu::archive::Value::Floats(b) = v
                        && b.len() >= 5
                    {
                        b[1] -= extra * 0.5;
                        b[4] += extra * 0.5;
                    }
                }
            }
            bg.node.archive = std::sync::Arc::new(archive);
            return true;
        }
        it.children.iter_mut().any(|c| grow(c, extra))
    }
    let extra = MESSAGE_LINE * lines.saturating_sub(1) as f32;
    if extra <= 0.0 {
        return;
    }
    for id in ["ButtonYes", "ButtonNo"] {
        if let Some(it) = root.find_mut(id) {
            it.translate(0.0, -extra);
        }
    }
    grow(root, extra);
}

pub struct PainterUi {
    panel: Panel,
    help_panel: Option<Panel>,
    ask_panel: Option<Panel>,
    save_panel: Option<Panel>,
    loaded: bool,
    view_rect: Option<Rect>,
    cached_cam: Option<tmf_render::Camera>,
}

impl PainterUi {
    pub fn load(orig: &mut OrigUi) -> Option<PainterUi> {
        let root = orig.set.frame(FRAME)?.clone();
        let names = orig.load_painter_styles().ok()?;
        if std::env::var_os("TMF_DEBUG").is_some() {
            eprintln!("painter styles: {names:?}");
        }
        let help_panel = orig.set.frame("DialogPainterHelp").cloned().map(|f| {
            let mut rt = Runtime::default();
            rt.texts.insert("ButtonOk/EntryStrInt1".into(), orig.set.assets.catalog.tr("Ok").into());
            Panel::new(f, rt)
        });
        let ask_panel = screens::ask_yes_no(&orig.set, LEAVE_QUESTION).map(|mut s| {
            let lines = orig.set.assets.catalog.tr(LEAVE_QUESTION).lines().count();
            fit_ask_dialog(&mut s.root, lines);
            Panel::new(s.root, s.runtime)
        });
        Some(PainterUi {
            panel: Panel::new(root, Runtime::default()),
            help_panel,
            ask_panel,
            save_panel: None,
            loaded: true,
            view_rect: None,
            cached_cam: None,
        })
    }

    pub fn view_rect(&self) -> Option<Rect> {
        self.view_rect
    }

    pub fn center_of(&self, screen: Rect, id: &str) -> Option<Pos2> {
        if let Some(p) = self.modal_center_of(screen, id) {
            return Some(p);
        }
        let map = Map::stretched(screen);
        match id {
            "ColorChooserHue" => Some(Self::hue_rect(&map).center()),
            "ColorChooserSV" => Some(Self::sv_rect(&map).center()),
            _ if id.starts_with("Thumb") => id[5..].parse().ok().map(|n| Self::thumb_rect(&map, n).center()),
            _ => self.panel.rect_of(&map, id).map(|r| r.center()),
        }
    }

    fn modal_center_of(&self, screen: Rect, id: &str) -> Option<Pos2> {
        let map = Self::dialog_map(screen);
        for p in [&self.help_panel, &self.ask_panel, &self.save_panel] {
            if let Some(panel) = p
                && let Some(r) = panel.rect_of(&map, id)
            {
                return Some(r.center());
            }
        }
        None
    }

    fn dialog_map(screen: Rect) -> Map {
        let h = screen.height() * 0.80;
        Map::stretched(Rect::from_center_size(screen.center(), Vec2::new(h * 4.0 / 3.0, h)))
    }

    fn thumb_rect(map: &Map, slot: usize) -> Rect {
        let grid = Self::rect_at(map, 0.0, -0.585, 0.345, 0.045);
        let cell = grid.width() / VISIBLE_THUMBS as f32;
        let side = cell.min(grid.height());
        let pad_x = (cell - side) * 0.5;
        let pad_y = (grid.height() - side) * 0.5;
        Rect::from_min_size(grid.min + Vec2::new(slot as f32 * cell + pad_x, pad_y), Vec2::splat(side))
    }

    // Colour chooser rectangles (`ColorChooserSV`, `ColorChooserHue`, `ButtonCurrentColor`): the data gives only the
    // centres; the sizes are measured on the reference `original-lackierer-221047` (2546x1367).
    fn sv_rect(map: &Map) -> Rect {
        Self::rect_at(map, -0.8665, -0.5577, 0.1068, 0.1005)
    }

    fn hue_rect(map: &Map) -> Rect {
        Self::rect_at(map, -0.8677, -0.4314, 0.1057, 0.0148)
    }

    fn current_color_rect(map: &Map) -> Rect {
        Self::rect_at(map, -0.700, -0.481, 0.040, 0.075)
    }

    fn rect_at(map: &Map, x: f32, y: f32, hw: f32, hh: f32) -> Rect {
        map.menu_rect([x - hw, y - hh, x + hw, y + hh])
    }

    fn grid_count(pm: &PainterMode) -> usize {
        if pm.sub_selecting {
            pm.sub_objects.len() + 1
        } else {
            pm.count(pm.tool)
        }
    }

    fn sync(&mut self, pm: &PainterMode, tr: &Catalog) {
        let rt = &mut self.panel.runtime;
        rt.hidden.clear();
        rt.texts.clear();
        rt.sliders.clear();
        rt.selected.clear();
        rt.disabled.clear();
        rt.icons.clear();
        rt.styles.clear();

        let has_color = pm.tool != Tool::Layer;
        // Fill mode (1) hides SliderScale, GridButtons and both step arrows.
        let has_scale = !matches!(pm.tool, Tool::Layer | Tool::Fill);
        let has_transp = matches!(pm.tool, Tool::Brush | Tool::Sticker);
        let has_sym = matches!(pm.tool, Tool::Brush | Tool::Sticker);
        let has_text = matches!(pm.tool, Tool::Brush | Tool::Sticker);
        let has_sub = !pm.sub_objects.is_empty() && pm.tool != Tool::Fill;
        let has_arrows = pm.tool != Tool::Fill && Self::grid_count(pm) > VISIBLE_THUMBS;

        let vis = [
            ("ButtonFillPattern", pm.tool == Tool::Fill),
            ("ButtonFillColor", pm.tool == Tool::Fill),
            ("ButtonDrawLine", pm.tool == Tool::Brush),
            ("ButtonApplyLayer", pm.tool == Tool::Layer),
            ("ButtonSubObject", has_sub),
            ("ButtonPaintSymmetry", has_sym),
            ("CompleteColorChooser", has_color),
            ("ButtonColorPicker", has_color),
            ("ButtonCurrentColor", has_color),
            ("ButtonCustomColor0", has_color),
            ("ButtonCustomColor1", has_color),
            ("ButtonCustomColor2", has_color),
            ("ButtonCustomColor3", has_color),
            ("ButtonCustomColor4", has_color),
            ("SliderScale", has_scale),
            ("BgSliderScale", has_scale),
            ("SliderTransparency", has_transp),
            ("BgSliderTransparency", has_transp),
            ("EntryTextToBitmap", has_text),
            ("ButtonTextToBitmap", has_text),
            ("QuadTextBitmapBg", has_text),
            ("ButtonStepImagesOnLeft", has_arrows),
            ("ButtonStepImagesOnRight", has_arrows),
        ];
        for (id, on) in vis {
            if !on {
                rt.hidden.insert(id.into());
            }
        }
        for (id, style, cell) in ICONS {
            rt.styles.insert(format!("/{id}"), style.into());
            rt.icons.insert(format!("/{id}"), format!("#{cell}"));
        }
        // The action buttons keep their data labels (`_FillPattern`, `_FillColor`, `_ApplyLayer`, `_Draw Line`):
        // no catalog in the install translates them, so like every `_` label they draw no text.
        // The label shows the current skin's file name, empty for a new skin.
        rt.texts.insert("/LabelCurrentSkin".into(), pm.name.clone());

        let sel = match pm.tool {
            Tool::Fill => "ButtonFill",
            Tool::Brush => "ButtonBrush",
            Tool::Sticker => "ButtonSticker",
            Tool::Layer => "ButtonLayer",
        };
        rt.selected.insert(sel.into());
        // Initial button focus (flag 0x2000): the system buttons count as selected, else they stay grey.
        for id in [
            "ButtonBack",
            "ButtonSave",
            "ButtonSaveAs",
            "ButtonReload",
            "ButtonHelp",
            "ButtonUndo",
            "ButtonRedo",
            "ButtonStepImagesOnLeft",
            "ButtonStepImagesOnRight",
        ] {
            rt.selected.insert(id.into());
        }
        if pm.symmetry {
            rt.selected.insert("ButtonPaintSymmetry".into());
        }
        if pm.draw_line {
            rt.selected.insert("ButtonDrawLine".into());
        }
        if pm.color_picker {
            rt.selected.insert("ButtonColorPicker".into());
        }
        if pm.sub_selecting || pm.active_sub.is_some() {
            rt.selected.insert("ButtonSubObject".into());
        }
        if pm.undo.is_empty() {
            rt.disabled.insert("ButtonUndo".into());
        }
        if pm.redo.is_empty() {
            rt.disabled.insert("ButtonRedo".into());
        }
        let (s_lo, s_hi) = pm.scale_bounds();
        let s_norm = if s_hi > s_lo { ((pm.scale - s_lo) / (s_hi - s_lo)).clamp(0.0, 1.0) } else { 0.5 };
        rt.sliders.insert("/SliderTransparency".into(), 1.0 - pm.transparency);
        rt.sliders.insert("/SliderScale".into(), s_norm);
        rt.sliders.insert("/SliderShininess".into(), pm.shininess);

        let hover = self.panel.state.hover.and_then(|i| self.panel.state.targets.get(i)).map(|t| t.id.clone());
        let tip = hover.and_then(|id| {
            self.panel
                .root
                .find(&id)
                .and_then(|it| it.field("text_id").and_then(tmf_menu::archive::Value::as_str).filter(|s| !s.is_empty()).map(str::to_string))
        });
        // Only control tooltips: the original has no status texts in this label.
        let tip_text = tip.map(|t| tr.tr(&t).to_string()).unwrap_or_default();
        self.panel.runtime.texts.insert("/LabelToolTip".into(), tip_text);
    }

    fn activate(&mut self, id: &str, pm: &mut PainterMode, orig: &OrigUi) {
        match id {
            "ButtonBack" => pm.request_back(),
            "ButtonHelp" => pm.dialog = Some(DialogKind::Help),
            "ButtonFill" => pm.set_tool(Tool::Fill),
            "ButtonBrush" => pm.set_tool(Tool::Brush),
            "ButtonSticker" => pm.set_tool(Tool::Sticker),
            "ButtonLayer" => pm.set_tool(Tool::Layer),
            "ButtonPaintSymmetry" => {
                pm.symmetry ^= true;
                pm.hover_dirty = true;
            }
            "ButtonDrawLine" => {
                pm.draw_line ^= true;
                pm.line_anchor = None;
                pm.color_picker = false;
                if pm.draw_line {
                    pm.status = "1. Pick a point on the car".into();
                } else {
                    pm.status.clear();
                }
            }
            "ButtonColorPicker" => {
                pm.color_picker ^= true;
                pm.draw_line = false;
                pm.line_anchor = None;
                pm.hover_dirty = true;
            }
            "ButtonSubObject" => {
                if !pm.sub_objects.is_empty() {
                    pm.sub_selecting ^= true;
                    pm.hover_dirty = true;
                }
            }
            "ButtonTextToBitmap" => {
                let text = pm.text_input.trim().to_string();
                if !text.is_empty()
                    && let Some(bmp) = orig.set.assets.font.as_ref().and_then(|f| painter_3d::render_text_bitmap(f, &orig.set.textures, &text))
                {
                    pm.text_bitmap = Some(bmp);
                    pm.use_text_bitmap = true;
                    pm.set_scale(pm.scale);
                    pm.hover_dirty = true;
                    pm.status = format!("Text \"{text}\"");
                }
            }
            "ButtonUndo" => pm.undo(),
            "ButtonRedo" => pm.redo(),
            "ButtonSave" => {
                if pm.saved.is_none() {
                    pm.open_save_as();
                    self.save_panel = None;
                } else if let Err(e) = pm.save() {
                    pm.status = e;
                }
            }
            "ButtonSaveAs" => {
                pm.open_save_as();
                self.save_panel = None;
            }
            "ButtonReload" => {
                if let Err(e) = pm.reload() {
                    pm.status = e;
                }
            }
            "ButtonFillColor" => pm.fill_color(),
            "ButtonFillPattern" => pm.fill_pattern(),
            "ButtonApplyLayer" => pm.apply_layer(),
            "ButtonStepImagesOnRight" => {
                let n = Self::grid_count(pm);
                let max_off = n.saturating_sub(VISIBLE_THUMBS);
                if pm.sub_selecting {
                    pm.sub_offset = (pm.sub_offset + 1).min(max_off);
                } else {
                    let t = pm.tool.index();
                    pm.grid_offset[t] = (pm.grid_offset[t] + 1).min(max_off);
                }
            }
            "ButtonStepImagesOnLeft" => {
                if pm.sub_selecting {
                    pm.sub_offset = pm.sub_offset.saturating_sub(1);
                } else {
                    let t = pm.tool.index();
                    pm.grid_offset[t] = pm.grid_offset[t].saturating_sub(1);
                }
            }
            _ => {
                if let Some(n) = id.strip_prefix("ButtonCustomColor").and_then(|n| n.parse::<usize>().ok()).filter(|n| *n < 5) {
                    pm.set_color(pm.custom[n]);
                }
            }
        }
    }

    pub fn ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, pm: &mut PainterMode, tr: &Catalog, panels: &mut Vec<Rect>) -> bool {
        let screen = ui.max_rect();
        let map = Map::stretched(screen);
        panels.push(screen);
        self.sync(pm, tr);

        let bar_top = self.panel.rect_of(&map, "QuadTempBg").map_or(screen.bottom() - screen.height() * 0.3, |r| r.top());
        let area = Rect::from_min_max(screen.min + Vec2::splat(8.0), Pos2::new(screen.right() - 8.0, bar_top - 8.0));

        if pm.car_target.is_some() {
            // 3D garage + car rendered underneath by App::frame; keep viewport open above toolbar.
            self.view_rect = Some(area);
        } else {
            ui.painter().rect_filled(screen, 0.0, Color32::from_rgb(20, 22, 28));
            let (tw, th) = pm.size_texels();
            let k = (area.width() / tw as f32).min(area.height() / th as f32);
            let view = Rect::from_center_size(area.center(), Vec2::new(tw as f32 * k, th as f32 * k));
            self.view_rect = Some(view);
            if pm.dirty || pm.view.is_none() {
                let img = pm.view_image();
                match pm.view.as_mut() {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => pm.view = Some(ui.ctx().load_texture("painter-skin", img, egui::TextureOptions::LINEAR)),
                }
                pm.dirty = false;
            }
            if let Some(t) = &pm.view {
                ui.painter().rect_filled(view, 0.0, Color32::from_gray(60));
                ui.painter().image(t.id(), view, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
        }
        let view = self.view_rect.unwrap_or(area);

        // Cache current 3D camera matrix so raycasting matches the rendered frame 1:1.
        let aspect = screen.width() / screen.height().max(1.0);
        self.cached_cam = Some(pm.orbit_cam.camera(aspect));

        self.panel.paint(orig, &ui.painter().clone(), &map);
        self.text_entry_widget(ui, pm, &map);

        let modal_open = pm.dialog.is_some();
        if !modal_open {
            let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
            if let Some(p) = pos
                && let Some(id) = self.panel.pointer(&map, p, down, up)
            {
                self.activate(&id, pm, orig);
            }
            let over_panel = self.panel.state.hover.is_some()
                || self.panel.rect_of(&map, "QuadTempBg").is_some_and(|r| pos.is_some_and(|p| r.contains(p)));
            if !over_panel {
                self.canvas(ui, pm, view, screen);
            }
            self.sliders(ui, pm, &map);
        }
        // Colours and thumbnails stay visible under a dialog; they only stop reacting.
        self.colors(ui, pm, &map, !modal_open);
        self.images(ui, pm, &map, !modal_open);

        self.handle_keys(ui, pm);
        self.draw_dialog(orig, ui, pm, tr, screen);

        std::mem::take(&mut pm.want_quit)
    }

    fn text_entry_widget(&mut self, ui: &mut egui::Ui, pm: &mut PainterMode, map: &Map) {
        if !matches!(pm.tool, Tool::Brush | Tool::Sticker) || pm.dialog.is_some() {
            return;
        }
        let Some(r) = self.panel.rect_of(map, "EntryTextToBitmap") else { return };
        let edit = egui::TextEdit::singleline(&mut pm.text_input)
            .desired_width(r.width() - 6.0)
            .frame(egui::Frame::NONE)
            .text_color(Color32::WHITE);
        ui.put(r.shrink(2.0), edit);
    }

    fn handle_keys(&mut self, ui: &mut egui::Ui, pm: &mut PainterMode) {
        if ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        ui.input(|i| {
            if i.key_pressed(Key::Escape) {
                if pm.dialog.is_some() {
                    pm.dialog = None;
                } else if pm.color_picker {
                    pm.color_picker = false;
                } else if pm.draw_line {
                    pm.draw_line = false;
                    pm.line_anchor = None;
                } else if pm.sub_selecting {
                    pm.sub_selecting = false;
                } else {
                    pm.request_back();
                }
                return;
            }
            if i.key_pressed(Key::H) {
                pm.dialog = if pm.dialog == Some(DialogKind::Help) { None } else { Some(DialogKind::Help) };
                return;
            }
            if pm.dialog.is_some() {
                return;
            }
            if i.key_pressed(Key::S) {
                pm.angle -= 0.3;
                pm.hover_dirty = true;
            }
            if i.key_pressed(Key::F) {
                pm.angle += 0.3;
                pm.hover_dirty = true;
            }
            if i.key_pressed(Key::Z) {
                if i.modifiers.ctrl {
                    pm.undo();
                } else {
                    pm.angle -= FRAC_PI_2;
                    pm.hover_dirty = true;
                }
            }
            if i.key_pressed(Key::Y) && i.modifiers.ctrl {
                pm.redo();
            }
            if i.key_pressed(Key::R) {
                pm.angle += FRAC_PI_2;
                pm.hover_dirty = true;
            }
            if i.key_pressed(Key::X) || i.key_pressed(Key::C) {
                pm.angle = 0.0;
                pm.hover_dirty = true;
            }
            if i.key_pressed(Key::E) {
                pm.add_scale(0.05);
            }
            if i.key_pressed(Key::D) {
                pm.add_scale(-0.05);
            }
        });
    }

    fn canvas(&mut self, ui: &mut egui::Ui, pm: &mut PainterMode, view: Rect, screen: Rect) {
        let resp = ui.interact(view, egui::Id::unique("painter-canvas"), Sense::click_and_drag());
        let ppp = ui.ctx().pixels_per_point();
        let size_px = [screen.width() * ppp, screen.height() * ppp];

        // Mouse wheel + right/middle drag over viewport.
        let (hover_pos, mods, wheel_y, r_down, r_clicked, m_down, drag_delta) = ui.input(|i| {
            (
                i.pointer.hover_pos(),
                i.modifiers,
                i.smooth_scroll_delta.y,
                i.pointer.button_down(egui::PointerButton::Secondary),
                i.pointer.button_clicked(egui::PointerButton::Secondary),
                i.pointer.button_down(egui::PointerButton::Middle),
                i.pointer.delta(),
            )
        });
        let in_view = hover_pos.is_some_and(|p| view.contains(p));
        if in_view && wheel_y.abs() > 0.1 {
            let steps = (wheel_y / 40.0).clamp(-3.0, 3.0);
            if mods.shift {
                pm.angle += steps.signum() * 0.3;
                pm.hover_dirty = true;
            } else if mods.ctrl {
                pm.add_scale(steps.signum() * 0.05);
            } else if pm.car_target.is_some() {
                pm.orbit_cam.zoom(steps);
            }
        }
        if in_view && r_clicked && mods.shift {
            pm.angle = 0.0;
            pm.hover_dirty = true;
        } else if in_view && (r_down || m_down) && drag_delta != Vec2::ZERO && pm.car_target.is_some() {
            pm.orbit_cam.orbit(drag_delta.x, drag_delta.y);
            pm.hover_hit = None;
            pm.hover_dirty = true;
        }

        if pm.car_target.is_some() {
            let Some(cam) = self.cached_cam.as_ref() else { return };
            let hover_hit = hover_pos
                .filter(|p| view.contains(*p))
                .and_then(|p| pm.orbit_cam.ray(cam, [p.x * ppp, p.y * ppp], size_px))
                .and_then(|(o, d)| pm.car_target.as_ref()?.raycast(o, d, pm.orbit_cam.cam_up()));

            let moved = match (pm.hover_hit, hover_hit) {
                (None, None) => false,
                (Some(a), Some(b)) => a.pos.distance_squared(b.pos) > 1e-6,
                _ => true,
            };
            if moved {
                pm.hover_hit = hover_hit;
                pm.hover_dirty = true;
            }

            if pm.color_picker {
                if resp.clicked()
                    && let Some(h) = hover_hit
                {
                    let c = pm.pixel_at(h.uv[0].rem_euclid(1.0), h.uv[1].rem_euclid(1.0));
                    pm.set_color([c[0], c[1], c[2]]);
                    pm.color_picker = false;
                }
                return;
            }

            match pm.tool {
                Tool::Brush => {
                    if pm.draw_line {
                        if resp.clicked()
                            && let Some(h) = hover_hit
                            && h.paintable
                        {
                            match pm.line_anchor.take() {
                                None => {
                                    pm.line_anchor = Some(h);
                                    pm.status = "2. Pick a point on the car".into();
                                }
                                Some(a) => {
                                    pm.checkpoint();
                                    pm.draw_line_3d(a, h);
                                    pm.status.clear();
                                }
                            }
                        }
                    } else {
                        if resp.drag_started()
                            && let Some(p) = resp.interact_pointer_pos()
                            && let Some(h) = hover_hit
                        {
                            pm.checkpoint();
                            pm.stamp_3d(h);
                            pm.drag_last_px = Some(p);
                            pm.drag_last_hit = Some(h);
                        }
                        if resp.dragged()
                            && let Some(p) = resp.interact_pointer_pos()
                        {
                            if let Some(prev) = pm.drag_last_px
                                && p.distance(prev) >= 1.5
                            {
                                pm.stroke_3d_segment(cam, prev, p, ppp, size_px);
                                pm.drag_last_px = Some(p);
                            } else if pm.drag_last_px.is_none()
                                && let Some(h) = hover_hit
                            {
                                pm.checkpoint();
                                pm.stamp_3d(h);
                                pm.drag_last_px = Some(p);
                            }
                        }
                        if resp.drag_stopped() {
                            pm.drag_last_px = None;
                            pm.drag_last_hit = None;
                        }
                        if resp.clicked()
                            && let Some(h) = hover_hit
                        {
                            pm.checkpoint();
                            pm.stamp_3d(h);
                        }
                    }
                }
                Tool::Sticker => {
                    if resp.clicked()
                        && let Some(h) = hover_hit
                    {
                        pm.checkpoint();
                        pm.stamp_3d(h);
                    }
                }
                _ => {}
            }
            return;
        }

        // 2D fallback when no 3D car model is attached.
        let frac = |p: Pos2| [((p.x - view.left()) / view.width()).clamp(0.0, 1.0), ((p.y - view.top()) / view.height()).clamp(0.0, 1.0)];
        if pm.color_picker
            && resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let f = frac(p);
            let c = pm.pixel_at(f[0], f[1]);
            pm.set_color([c[0], c[1], c[2]]);
            pm.color_picker = false;
            return;
        }
        match pm.tool {
            Tool::Brush => {
                if resp.drag_started() {
                    pm.checkpoint();
                    pm.stroke_from = resp.interact_pointer_pos().map(frac);
                }
                if resp.dragged()
                    && let (Some(a), Some(p)) = (pm.stroke_from, resp.interact_pointer_pos())
                {
                    let b = frac(p);
                    pm.stroke(a, b);
                    pm.stroke_from = Some(b);
                }
                if resp.clicked()
                    && let Some(p) = resp.interact_pointer_pos()
                {
                    pm.checkpoint();
                    let a = frac(p);
                    pm.stroke(a, a);
                }
            }
            Tool::Sticker => {
                if resp.clicked()
                    && let Some(p) = resp.interact_pointer_pos()
                {
                    pm.checkpoint();
                    pm.sticker(frac(p));
                }
            }
            _ => {}
        }
    }

    fn sliders(&mut self, ui: &mut egui::Ui, pm: &mut PainterMode, map: &Map) {
        let mut active = vec!["SliderShininess"];
        if pm.tool != Tool::Layer {
            active.push("SliderScale");
        }
        if matches!(pm.tool, Tool::Brush | Tool::Sticker) {
            active.push("SliderTransparency");
        }
        for id in active {
            let Some(r) = self.panel.rect_of(map, id) else { continue };
            let resp = ui.interact(r, egui::Id::unique(("painter-slider", id)), Sense::click_and_drag());
            if (resp.dragged() || resp.clicked())
                && let Some(p) = resp.interact_pointer_pos()
            {
                let v = ((p.x - r.left()) / r.width()).clamp(0.0, 1.0);
                match id {
                    "SliderTransparency" => {
                        pm.transparency = 1.0 - v;
                        pm.hover_dirty = true;
                    }
                    "SliderScale" => {
                        let (lo, hi) = pm.scale_bounds();
                        pm.set_scale(lo + (hi - lo) * v);
                    }
                    _ => {
                        pm.shininess = v;
                        pm.hover_dirty = true;
                    }
                }
            }
        }
    }

    fn colors(&mut self, ui: &mut egui::Ui, pm: &mut PainterMode, map: &Map, interactive: bool) {
        if pm.tool == Tool::Layer {
            return;
        }
        let sv = Self::sv_rect(map);
        let hue = Self::hue_rect(map);
        let p = ui.painter();
        let c = pm.color();
        let unit = map.menu_rect([0.0, 0.0, 0.01, 0.01]);
        draw_chooser(p, hue, sv, Vec2::new(unit.width() / 0.01, unit.height() / 0.01), (pm.hue, pm.sat, pm.val));

        // Current and personal colours fill their whole box (reference).
        p.rect_filled(Self::current_color_rect(map), 0.0, Color32::from_rgb(c[0], c[1], c[2]));
        for (i, col) in pm.custom.iter().enumerate() {
            let id = format!("ButtonCustomColor{i}");
            if let Some(r) = self.panel.rect_of(map, &id) {
                p.rect_filled(r, 0.0, Color32::from_rgb(col[0], col[1], col[2]));
            }
        }

        if !interactive {
            return;
        }
        let hr = ui.interact(hue, egui::Id::unique("painter-hue"), Sense::click_and_drag());
        if (hr.dragged() || hr.clicked())
            && let Some(q) = hr.interact_pointer_pos()
        {
            pm.hue = ((q.x - hue.left()) / hue.width()).clamp(0.0, 1.0);
            pm.hover_dirty = true;
        }
        let sr = ui.interact(sv, egui::Id::unique("painter-sv"), Sense::click_and_drag());
        if (sr.dragged() || sr.clicked())
            && let Some(q) = sr.interact_pointer_pos()
        {
            pm.sat = ((q.x - sv.left()) / sv.width()).clamp(0.0, 1.0);
            pm.val = 1.0 - ((q.y - sv.top()) / sv.height()).clamp(0.0, 1.0);
            pm.hover_dirty = true;
        }
        let ctrl = ui.input(|i| i.modifiers.ctrl);
        for i in 0..5 {
            if let Some(r) = self.panel.rect_of(map, &format!("ButtonCustomColor{i}"))
                && ctrl
                && ui.interact(r, egui::Id::unique(("painter-custom", i)), Sense::click()).clicked()
            {
                pm.custom[i] = pm.color();
            }
        }
    }

    /// 7-slot thumbnail strip (`GridButtons`) showing SubObjects when `sub_selecting` else current tool assets.
    fn images(&mut self, ui: &mut egui::Ui, pm: &mut PainterMode, map: &Map, interactive: bool) {
        if pm.tool == Tool::Fill && !pm.sub_selecting {
            return;
        }
        if pm.sub_selecting {
            let n = pm.sub_objects.len() + 1;
            for slot in 0..VISIBLE_THUMBS {
                let i = pm.sub_offset + slot;
                if i >= n {
                    break;
                }
                let r = Self::thumb_rect(map, slot);
                let sel = if i == 0 { pm.active_sub.is_none() } else { pm.active_sub == Some(i - 1) };
                ui.painter().rect_filled(r, 3.0, if sel { Color32::from_rgb(90, 120, 160) } else { Color32::from_gray(70) });
                let label = if i == 0 {
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "ALL", egui::FontId::proportional(13.0), Color32::WHITE);
                    "All".to_string()
                } else {
                    let sub_idx = i - 1;
                    if let std::collections::hash_map::Entry::Vacant(e) = pm.sub_thumbs.entry(sub_idx) {
                        let dir = pm.sub_objects[sub_idx].dir.clone();
                        let tex = read_image(&tmf_paths::child_ci(&dir, "Icon.dds"))
                            .map(|im| ui.ctx().load_texture(format!("painter-sub-{sub_idx}"), egui::ColorImage::from_rgba_unmultiplied([im.width as usize, im.height as usize], &im.data), egui::TextureOptions::LINEAR));
                        e.insert(tex);
                    }
                    if let Some(Some(tex)) = pm.sub_thumbs.get(&sub_idx) {
                        ui.painter().image(tex.id(), r.shrink(2.0), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    }
                    pm.sub_objects[sub_idx].name.clone()
                };
                if !interactive {
                    continue;
                }
                let resp = ui.interact(r, egui::Id::unique(("painter-sub-img", i)), Sense::click());
                if resp.clicked() {
                    pm.active_sub = (i > 0).then_some(i - 1);
                    pm.sub_selecting = false;
                    pm.hover_dirty = true;
                }
                resp.on_hover_text(label);
            }
            let _ = &pm.sub_all_thumb;
            return;
        }

        let t = pm.tool.index();
        let n = pm.count(pm.tool);
        let offset = pm.grid_offset[t].min(n.saturating_sub(VISIBLE_THUMBS));
        for slot in 0..VISIBLE_THUMBS {
            let i = offset + slot;
            if i >= n {
                break;
            }
            let r = Self::thumb_rect(map, slot);
            let key = (t, i);
            if !pm.thumbs.contains_key(&key) {
                let dir = pm.entries[t][i].dir.clone();
                let img = read_image(&tmf_paths::child_ci(&dir, "Icon.dds"));
                let tex = img.map(|im| ui.ctx().load_texture(format!("painter-icon-{t}-{i}"), egui::ColorImage::from_rgba_unmultiplied([im.width as usize, im.height as usize], &im.data), egui::TextureOptions::LINEAR));
                pm.thumbs.insert(key, tex);
            }
            let sel = !pm.use_text_bitmap && pm.selected[t] == i;
            ui.painter().rect_filled(r, 3.0, if sel { Color32::from_rgb(90, 120, 160) } else { Color32::from_gray(70) });
            if let Some(Some(tex)) = pm.thumbs.get(&key) {
                ui.painter().image(tex.id(), r.shrink(2.0), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            if !interactive {
                continue;
            }
            let resp = ui.interact(r, egui::Id::unique(("painter-img", t, i)), Sense::click());
            if resp.clicked() {
                pm.selected[t] = i;
                pm.use_text_bitmap = false;
                pm.hover_dirty = true;
            }
            resp.on_hover_text(pm.entries[t][i].name.clone());
        }
        let _ = self.loaded;
    }

    fn draw_dialog(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, pm: &mut PainterMode, tr: &Catalog, screen: Rect) {
        let Some(kind) = pm.dialog.clone() else {
            self.save_panel = None;
            return;
        };
        let map = Self::dialog_map(screen);
        let lp = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("painter-dialog")));
        lp.rect_filled(screen, 0.0, Color32::from_black_alpha(125));

        match kind {
            DialogKind::Help => {
                if let Some(panel) = &mut self.help_panel {
                    panel.paint(orig, &lp, &map);
                    let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
                    if let Some(p) = pos
                        && let Some(id) = panel.pointer(&map, p, down, up)
                        && (id == "ButtonOk" || id == "ButtonSelection")
                    {
                        pm.dialog = None;
                    }
                } else {
                    pm.dialog = None;
                }
            }
            DialogKind::BackConfirm => {
                if let Some(panel) = &mut self.ask_panel {
                    panel.paint(orig, &lp, &map);
                    let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
                    if let Some(p) = pos
                        && let Some(id) = panel.pointer(&map, p, down, up)
                    {
                        if id == "ButtonYes" {
                            pm.dialog = None;
                            pm.want_quit = true;
                        } else if id == "ButtonNo" {
                            pm.dialog = None;
                        }
                    }
                } else {
                    pm.want_quit = true;
                }
            }
            DialogKind::SaveAs => {
                if self.save_panel.is_none() {
                    let dir = tmf_skin::own_skins_root().map(|r| r.join(pm.car).display().to_string()).unwrap_or_default();
                    self.save_panel = screens::save_as(None, &orig.set, tr.tr("Save"), &dir, "").map(|mut s| {
                        s.runtime.hidden.remove("ListFiles");
                        s.runtime.texts.insert("/EntryFileName".into(), String::new());
                        Panel::new(s.root, s.runtime)
                    });
                }
                if let Some(panel) = &mut self.save_panel {
                    panel.paint(orig, &lp, &map);
                    if let Some(list_r) = panel.rect_of(&map, "ListFiles") {
                        let y_step = 22.0;
                        for (idx, fname) in pm.save_existing.iter().take((list_r.height() / y_step) as usize).enumerate() {
                            let row = Rect::from_min_size(list_r.min + Vec2::new(6.0, idx as f32 * y_step), Vec2::new(list_r.width() - 12.0, y_step));
                            let r = ui.interact(row, egui::Id::unique(("painter-save-item", idx)), Sense::click());
                            if r.hovered() {
                                lp.rect_filled(row, 2.0, Color32::from_rgba_unmultiplied(60, 110, 170, 90));
                            }
                            lp.text(row.left_center(), egui::Align2::LEFT_CENTER, fname, egui::FontId::proportional(14.0), Color32::WHITE);
                            if r.clicked() {
                                pm.save_name_buf = fname.clone();
                            }
                        }
                    }
                    if let Some(er) = panel.rect_of(&map, "EntryFileName") {
                        let edit = egui::TextEdit::singleline(&mut pm.save_name_buf).desired_width(er.width() - 8.0);
                        ui.put(er.shrink(2.0), edit);
                    }
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
                    let clicked = pos.and_then(|p| panel.pointer(&map, p, down, up));
                    if enter || clicked.as_deref() == Some("ButtonSave") {
                        let clean = pm.save_name_buf.trim().trim_end_matches(".zip").to_string();
                        if !clean.is_empty() {
                            pm.name = clean;
                            if let Err(e) = pm.save() {
                                pm.status = e;
                            }
                        }
                        pm.dialog = None;
                        self.save_panel = None;
                    } else if clicked.as_deref() == Some("ButtonCancel") {
                        pm.dialog = None;
                        self.save_panel = None;
                    }
                } else {
                    pm.dialog = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_round_trip() {
        for c in [[200u8, 40, 40], [10, 250, 90], [255, 255, 255], [0, 0, 0]] {
            let (h, s, v) = to_hsv(c);
            let back = hsv(h, s, v);
            assert!((0..3).all(|i| (back[i] as i32 - c[i] as i32).abs() <= 1), "{c:?} -> {back:?}");
        }
    }

    #[test]
    fn every_environment_has_a_car() {
        for e in ["Stadium", "Speed", "Rally", "Alpine", "Island", "Coast", "Bay"] {
            assert!(car_of(e).is_some(), "{e}");
        }
        assert!(car_of("Nowhere").is_none());
    }

    #[test]
    #[ignore = "needs the game install"]
    fn real_assets_load() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let game = tmf_paths::game_dir_of(&packs);
        let mut pm = PainterMode::new("Stadium", &game).unwrap();
        for tool in [Tool::Fill, Tool::Brush, Tool::Sticker, Tool::Layer] {
            assert!(pm.count(tool) > 0, "{tool:?} list is empty");
            for i in 0..pm.count(tool) {
                let name = pm.entry_name(tool, i).unwrap().to_string();
                assert!(pm.image(tool, i).is_some(), "{tool:?} {name} does not load");
            }
        }
        pm.set_color([10, 20, 250]);
        pm.selected[Tool::Brush.index()] = pm.entries[Tool::Brush.index()].iter().position(|e| e.name == "_Roundsharp").unwrap();
        pm.stroke([0.3, 0.3], [0.6, 0.3]);
        assert_eq!(&pm.pixel_at(0.45, 0.3)[..3], &[10, 20, 250]);
        pm.selected[Tool::Sticker.index()] = 0;
        pm.sticker([0.5, 0.7]);
        assert_ne!(pm.pixel_at(0.5, 0.7), [200, 200, 200, 128]);
    }

    #[test]
    fn starts_in_fill_mode() {
        let pm = PainterMode::new("Bay", Path::new("/nonexistent")).unwrap();
        assert_eq!(pm.tool, Tool::Fill);
    }

    #[test]
    fn fill_and_undo() {
        let mut pm = PainterMode::new("Bay", Path::new("/nonexistent")).unwrap();
        pm.set_color([10, 200, 30]);
        pm.fill_color();
        let flat = pm.doc.flatten();
        assert_eq!(&flat.pixel(5, 5)[..3], &[10, 200, 30]);
        pm.undo();
        assert_eq!(pm.doc.flatten().pixel(5, 5)[..3], [200, 200, 200]);
        pm.redo();
        assert_eq!(&pm.doc.flatten().pixel(5, 5)[..3], &[10, 200, 30]);
    }
}
