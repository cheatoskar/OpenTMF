//! The game's own interface frames (menu data of the packs, read by `tmf-menu`) drawn through egui:
//! the MediaTracker (`Interface\Mobil\Control\UIMediaTracker.Frame.Gbx`), the painter screen
//! (`FramePaintVehicle`) and dialogs such as `FrameDialogCreateObjectives`.
//!
//! `tmf-menu` turns a control tree into quads in a nominal pixel space ([`NOMINAL`]); [`Map`] places
//! that space on the window. Values the game's script fills in come from [`Runtime`], hit testing from
//! `tmf_menu::interact`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use egui::epaint::{Mesh, Vertex};
use egui::{Color32, Pos2, Rect, Shape, TextureId};
use tmf_menu::archive::{Library, Options};
use tmf_menu::draw::{Blend, DrawList};
use tmf_menu::interact::{Event, Input, MenuState};
use tmf_menu::model::{self, Item, NodeRef};
use tmf_menu::scene::{self, Runtime, Viewport};
use tmf_menu::set::MenuSet;

/// Texture key bit of the `BackgroundLayerBlur` variant of a texture.
const BLUR_KEY: usize = 1 << 30;
/// Stand-in for the blurred scene behind `BackgroundLayerBlur` windows (also used for masked windows below).
const BLUR_STAND_IN: [f32; 3] = [0.10, 0.11, 0.14];
use tmf_menu::style;
use tmf_menu::texture::Textures;

/// Size of the nominal pixel space the menu scene is built in (menu x -1..1 and y -0.75..0.75).
pub const NOMINAL: (u32, u32) = (2000, 1500);

pub const MEDIA_TRACKER: &str = r"Interface\Mobil\Control\UIMediaTracker.Frame.Gbx";

/// Texture of the colour choosers' hue bar (`ColorChooserHueSlider` shader), and its texels from left to right.
const HUE_BAR: &str = r"Menu\Media\Texture\HueChooser.Texture.Gbx";
pub static HUES: std::sync::OnceLock<Vec<[u8; 3]>> = std::sync::OnceLock::new();

/// Styles of the MediaTracker frame that are not part of the menu style sheet.
const TRACKER_STYLES: [&str; 5] = [
    r"United\TrackerText",
    r"United\TrackListItem",
    r"United\TrackListLine",
    "MediaTrackerListBg",
    "MediaTrackerIcon",
];

/// Styles of the painter screen that are not part of the menu style sheet.
const PAINTER_STYLES: [&str; 5] =
    ["PainterButtonMainMode", "PainterButtonSystem", "PainterPersonalColorButton", "PainterQuadTextBitmapBg", "PainterQuadTempBg"];

/// Everything the original frames need, loaded once (about a second).
pub struct OrigUi {
    pub set: MenuSet,
    pub media_tracker: Option<Item>,
    packs_dir: std::path::PathBuf,
    handles: HashMap<usize, egui::TextureHandle>,
    avatars: HashMap<String, Option<usize>>,
    pub warnings: Vec<String>,
}

impl OrigUi {
    pub fn load(packs_dir: &Path, lang: &str) -> Result<OrigUi, String> {
        let packs = tmf_pak::PackSet::open(packs_dir).map_err(|e| e.to_string())?;
        let game = tmf_paths::game_dir_of(packs_dir);
        let mut set = MenuSet::load(&packs, &game, lang).map_err(|e| e.to_string())?;
        crate::panel::add_texts(&mut set.assets.catalog, lang);
        let mut warnings = std::mem::take(&mut set.warnings);
        let media_tracker = match load_media_tracker(&mut set, &packs) {
            Ok(f) => Some(f),
            Err(e) => {
                warnings.push(format!("media tracker frame: {e}"));
                None
            }
        };
        Ok(OrigUi { set, media_tracker, packs_dir: packs_dir.to_path_buf(), handles: HashMap::new(), avatars: HashMap::new(), warnings })
    }

    /// The picture of a player as a texture of the set, read once.
    pub fn avatar(&mut self, rel: &str) -> Option<usize> {
        if let Some(&i) = self.avatars.get(rel) {
            return i;
        }
        let file = crate::tags::avatar_file(&tmf_paths::game_dir_of(&self.packs_dir), rel);
        let img = file.and_then(|f| std::fs::read(f).ok()).and_then(|b| tmf_menu::texture::decode_rgba(&b));
        let i = img.map(|img| self.set.add_texture(img));
        self.avatars.insert(rel.to_string(), i);
        i
    }

    /// Styles of the painter screen (`Menu\Media\ControlStyle`), which the game's exe assigns to its buttons;
    /// every cell of their icon grids becomes an icon `#<cell>`. Returns the style names found.
    /// Stored paths of the musics a track can carry (see [`crate::trackfiles::musics`]).
    pub fn musics(&self) -> Vec<String> {
        let packs = tmf_pak::PackSet::open(&self.packs_dir).ok();
        let stock: Vec<String> = packs.iter().flat_map(|p| p.list()).map(|e| e.path.to_string()).collect();
        crate::trackfiles::musics(stock.into_iter(), &crate::trackfiles::roots(Some(&self.packs_dir)))
    }

    pub fn load_painter_styles(&mut self) -> Result<Vec<String>, String> {
        let packs = tmf_pak::PackSet::open(&self.packs_dir).map_err(|e| e.to_string())?;
        let mut lib = Library::new(&packs, Options::default());
        let mut tex = Textures::new(&packs);
        tex.images = std::mem::take(&mut self.set.textures);
        let mut names = Vec::new();
        for name in PAINTER_STYLES {
            let path = format!(r"Menu\Media\ControlStyle\{name}.ControlStyle.Gbx");
            let Ok(a) = lib.load(&path) else { continue };
            let mut st = style::load_style(&mut lib, &mut tex, &NodeRef { archive: a, index: 0 });
            if st.name.is_empty() {
                st.name = name.to_string();
            }
            if let Some(atlas) = st.atlas.as_deref() {
                let mut atlas = atlas.clone();
                // Some icon strips (the system buttons) declare one cell but hold square cells side by side.
                if atlas.columns * atlas.rows == 1
                    && let Some(img) = atlas.texture.and_then(|t| tex.images.get(t))
                    && img.height > 0
                    && img.width % img.height == 0
                {
                    atlas.columns = img.width / img.height;
                }
                for cell in 0..atlas.columns * atlas.rows {
                    let icon = style::Icon { cells: [cell, cell, cell, u32::MAX, u32::MAX, u32::MAX], border: [0.0; 2] };
                    atlas.icons.insert(format!("#{cell}"), icon);
                }
                st.atlas = Some(Arc::new(atlas));
            }
            names.push(st.name.clone());
            self.set.assets.styles.styles.insert(st.name.clone(), Arc::new(st));
        }
        self.set.textures = std::mem::take(&mut tex.images);
        Ok(names)
    }

    /// `blur`: what the copy of the blurred scene leaves (`Blend::Blur`, client `menu_gfx.rs` `fs_blur`). egui cannot read
    /// that scene, so it is the constant [`BLUR_STAND_IN`], and only under texels that cover more than half: under the
    /// soft edges of buttons a constant would show as a box.
    fn texture_as(&mut self, ctx: &egui::Context, i: usize, blur: bool) -> Option<TextureId> {
        let key = if blur { i | BLUR_KEY } else { i };
        if let Some(h) = self.handles.get(&key) {
            return Some(h.id());
        }
        let img = self.set.textures.get(i)?;
        let pixels: Vec<u8> = if blur {
            img.pixels
                .chunks_exact(4)
                .flat_map(|p| {
                    if p[3] < 128 {
                        return [0, 0, 0, 0];
                    }
                    [ch(BLUR_STAND_IN[0]), ch(BLUR_STAND_IN[1]), ch(BLUR_STAND_IN[2]), 255]
                })
                .collect()
        } else {
            img.pixels.clone()
        };
        let color = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &pixels);
        let h = ctx.load_texture(format!("orig-{key}"), color, egui::TextureOptions::LINEAR);
        let id = h.id();
        self.handles.insert(key, h);
        Some(id)
    }

    /// One line in the menus' main font (`Assets::font`), left-aligned and vertically centred on the capitals at
    /// `left_centre` (valign 4 of the entries), `size` the text size in points. The glyph layout of
    /// `tmf_menu::scene::draw_text` for a font that keeps its page aspect (no bold or codes); `shadow` (`$s`) draws
    /// the black copy first, offset like there (0.05 text sizes, at least 1.5 px, down and right); `squeeze` scales
    /// the glyph widths. Returns the width drawn, `None` without the font.
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, painter: &egui::Painter, text: &str, left_centre: Pos2, size: f32, squeeze: f32, color: Color32, shadow: bool) -> Option<f32> {
        if shadow {
            let screen = painter.ctx().content_rect();
            let dy = (0.05 * size).max(1.5);
            let off = egui::vec2(dy * 0.75 * screen.width() / screen.height(), dy);
            let dark = Color32::from_black_alpha((f32::from(color.a()) * 0.8) as u8);
            self.text(painter, text, left_centre + off, size, squeeze, dark, false)?;
        }
        use tmf_menu::scene::FONT_LINE;
        let ctx = painter.ctx().clone();
        let font = self.set.assets.font.as_ref()?;
        let m = font.metrics;
        let s = size * m.cell_scale / FONT_LINE;
        let sx = s * font.aspect * squeeze;
        let base = left_centre.y + 0.5 * size * (m.capital[0] + m.capital[1]);
        let glyphs: Vec<_> = text.chars().filter_map(|c| font.glyphs.get(&(c as u32)).copied()).collect();
        let pages = font.pages.clone();
        let mut x = left_centre.x;
        for g in glyphs {
            let left = x + g.xoff * sx;
            let bottom = base - (g.yoff + m.cell_shift * FONT_LINE) * s;
            let r = Rect::from_min_max(Pos2::new(left, bottom - g.height * s), Pos2::new(left + g.width * sx, bottom));
            x += g.advance * sx;
            let Some(id) = pages.get(g.page).copied().flatten().and_then(|t| self.texture_as(&ctx, t, false)) else { continue };
            let mut mesh = Mesh::with_texture(id);
            mesh.add_rect_with_uv(r, Rect::from_min_max(Pos2::new(g.uv[0], 1.0 - g.uv[1]), Pos2::new(g.uv[2], 1.0 - g.uv[3])), color);
            painter.add(Shape::mesh(mesh));
        }
        Some(x - left_centre.x)
    }

    /// Draws the quads of `list` (built in [`NOMINAL`] pixels) through `map`.
    pub fn paint(&mut self, painter: &egui::Painter, list: &DrawList, map: &Map) {
        let ctx = painter.ctx().clone();
        for q in &list.quads {
            let r = Rect::from_min_max(map.pt(q.rect[0], q.rect[1]), map.pt(q.rect[2], q.rect[3]));
            if r.width() < 0.01 || r.height() < 0.01 {
                continue;
            }
            let p = match q.clip {
                Some(c) => painter.with_clip_rect(painter.clip_rect().intersect(Rect::from_min_max(map.pt(c[0], c[1]), map.pt(c[2], c[3])))),
                None => painter.clone(),
            };
            let (texture, uv, mut color) = match q.mask {
                // Blurred-scene windows: the shape comes from the mask, the colour is a dark stand-in.
                Some(m) => (Some(m), q.mask_uv, [BLUR_STAND_IN[0], BLUR_STAND_IN[1], BLUR_STAND_IN[2], 0.82 * q.color[3]]),
                None => (q.texture, q.uv, q.color),
            };
            color[3] = color[3].clamp(0.0, 1.0);
            let c = if q.blend == Blend::Add {
                let a = color[3];
                Color32::from_rgba_premultiplied(ch(color[0] * a), ch(color[1] * a), ch(color[2] * a), 0)
            } else {
                Color32::from_rgba_unmultiplied(ch(color[0]), ch(color[1]), ch(color[2]), ch(color[3]))
            };
            let Some(t) = texture else {
                p.rect_filled(r, 0.0, c);
                continue;
            };
            let Some(id) = self.texture_as(&ctx, t, q.blend == Blend::Blur && q.mask.is_none()) else { continue };
            let skew = q.skew * map.sx;
            let mut mesh = Mesh::with_texture(id);
            let v = |x: f32, y: f32, u: f32, vv: f32| Vertex { pos: Pos2::new(x, y), uv: Pos2::new(u, vv), color: c };
            mesh.vertices.push(v(r.min.x + skew, r.min.y, uv[0], uv[1]));
            mesh.vertices.push(v(r.max.x + skew, r.min.y, uv[2], uv[1]));
            mesh.vertices.push(v(r.max.x, r.max.y, uv[2], uv[3]));
            mesh.vertices.push(v(r.min.x, r.max.y, uv[0], uv[3]));
            mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
            p.add(Shape::mesh(mesh));
        }
    }
}

fn ch(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn load_media_tracker(set: &mut MenuSet, packs: &tmf_pak::PackSet) -> Result<Item, String> {
    let mut lib = Library::new(packs, Options::default());
    let a = lib.load(MEDIA_TRACKER)?;
    let root = model::build(&mut lib, NodeRef { archive: a, index: 0 }).ok_or("frame does not build")?;
    // Textures of the extra styles continue the set's list, so draw lists keep one index space.
    let mut tex = Textures::new(packs);
    tex.images = std::mem::take(&mut set.textures);
    for name in TRACKER_STYLES {
        let path = format!(r"Interface\Media\ControlStyle\{name}.ControlStyle.Gbx");
        let Ok(a) = lib.load(&path) else { continue };
        let st = style::load_style(&mut lib, &mut tex, &NodeRef { archive: a, index: 0 });
        if !st.name.is_empty() {
            set.assets.styles.styles.insert(st.name.clone(), Arc::new(st));
        }
    }
    scene::collect_inline_styles(&root, &mut lib, &mut tex, &mut set.assets.inline_styles);
    if let Some(img) = tmf_menu::engine_res::load_texture(&mut tex, HUE_BAR).and_then(|i| tex.images.get(i)) {
        let row = (img.height / 2 * img.width) as usize * 4;
        HUES.get_or_init(|| img.pixels[row..].chunks_exact(4).take(img.width as usize).map(|p| [p[0], p[1], p[2]]).collect());
    }
    set.textures = std::mem::take(&mut tex.images);
    Ok(root)
}

/// Places the nominal pixel space on the window: nominal pixel (x, y) is at `origin + (x * sx, y * sy)` points.
#[derive(Clone, Copy, Debug)]
pub struct Map {
    pub origin: Pos2,
    pub sx: f32,
    pub sy: f32,
}

impl Map {
    /// The whole nominal space stretched over `rect`.
    pub fn stretched(rect: Rect) -> Map {
        Map { origin: rect.min, sx: rect.width() / NOMINAL.0 as f32, sy: rect.height() / NOMINAL.1 as f32 }
    }

    pub fn pt(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.origin.x + x * self.sx, self.origin.y + y * self.sy)
    }

    pub fn nominal(&self, p: Pos2) -> [f32; 2] {
        [(p.x - self.origin.x) / self.sx, (p.y - self.origin.y) / self.sy]
    }

    /// Menu rectangle (min x, min y, max x, max y; x mirrored as in the data) to window points.
    pub fn menu_rect(&self, r: [f32; 4]) -> Rect {
        let vp = viewport();
        let a = vp.px(r[2], r[3]);
        let b = vp.px(r[0], r[1]);
        Rect::from_min_max(self.pt(a[0], a[1]), self.pt(b[0], b[1]))
    }
}

pub fn viewport() -> Viewport {
    Viewport::new(NOMINAL.0, NOMINAL.1)
}

/// A frame with its runtime values and pointer state.
pub struct Panel {
    pub root: Item,
    pub runtime: Runtime,
    pub state: MenuState,
    list: DrawList,
    dirty: bool,
}

impl Panel {
    pub fn new(root: Item, runtime: Runtime) -> Panel {
        let state = MenuState::with_runtime(&root, &runtime);
        Panel { root, runtime, state, list: DrawList::default(), dirty: true }
    }

    /// Call after changing the runtime values or the tree.
    pub fn touch(&mut self) {
        self.dirty = true;
    }

    /// Rebuilds hit targets and quads (hidden parts and the draw state change with the runtime).
    /// `width`: nominal width that gives the pixel space the proportions of the window, so glyphs and frame corners are
    /// not stretched with the menu space (references `mediatracker/01` to `25`).
    fn rebuild(&mut self, set: &MenuSet, width: u32) {
        let keep = (self.state.hover, self.state.focus, self.state.pressed);
        self.state = MenuState::with_runtime(&self.root, &self.runtime);
        (self.state.hover, self.state.focus, self.state.pressed) = keep;
        self.list = scene::draw_over_scene(&self.root, &set.assets, &self.runtime, width, NOMINAL.1, &self.state.visuals());
        self.dirty = false;
    }

    pub fn paint(&mut self, orig: &mut OrigUi, painter: &egui::Painter, map: &Map) {
        // The hover state changes the picture, so the quads are rebuilt every frame.
        let width = (NOMINAL.0 as f32 * map.sx / map.sy).round().max(1.0);
        self.rebuild(&orig.set, width as u32);
        orig.paint(painter, &self.list, &Map { sx: map.sx * NOMINAL.0 as f32 / width, ..*map });
    }

    /// Pointer input in window points; returns the activated control id on a click.
    pub fn pointer(&mut self, map: &Map, p: Pos2, down: bool, up: bool) -> Option<String> {
        let px = map.nominal(p);
        let vp = viewport();
        self.state.handle(vp, Input::PointerMove(px));
        if down {
            self.state.handle(vp, Input::PointerDown(px));
        }
        if up && let Some(Event::Activated(id)) = self.state.handle(vp, Input::PointerUp(px)) {
            return Some(id);
        }
        None
    }

    /// Window rectangle of a control (by id), if it has a box.
    pub fn rect_of(&self, map: &Map, id: &str) -> Option<Rect> {
        let it = self.root.find(id)?;
        // Cards have no size of their own; their button does.
        let (c, half) = scene::geometry(it).or_else(|| it.children.iter().find_map(scene::geometry))?;
        Some(map.menu_rect([c[0] - half[0], c[1] - half[1], c[0] + half[0], c[1] + half[1]]))
    }
}

/// Buttons without an icon name show a cell of their style's atlas grid, given by `button_16c`
/// (`TrackerIcons` is a 16x4 grid with only nine named icons). Each used cell becomes a named icon `#<cell>`.
pub fn icon_defaults(set: &mut MenuSet, root: &Item, rt: &mut Runtime) {
    use tmf_menu::archive::Value;
    let mut all = Vec::new();
    root.walk(&mut all);
    for it in all {
        if !tmf_menu::classes::is_kind_of(it.class, tmf_menu::classes::CCONTROL_BUTTON) {
            continue;
        }
        let Some(id) = it.id.as_deref() else { continue };
        let named = |k: &str| it.field(k).and_then(Value::as_str).is_some_and(|s| !s.is_empty());
        if named("button_id") || named("label") {
            continue;
        }
        let (Some(cell), Some(idx)) = (it.field("button_16c").and_then(Value::as_u32), it.field("style").and_then(Value::as_node)) else { continue };
        let key = scene::inline_key(&it.node.archive, idx);
        let Some(mut st) = set.assets.inline_styles.get(&key).map(|s| (**s).clone()) else { continue };
        let Some(mut atlas) = st.atlas.as_deref().cloned() else { continue };
        let name = format!("#{cell}");
        atlas.icons.entry(name.clone()).or_insert(tmf_menu::style::Icon { cells: [cell, cell, cell, u32::MAX, u32::MAX, u32::MAX], border: [0.0; 2] });
        st.atlas = Some(Arc::new(atlas));
        set.assets.inline_styles.insert(key, Arc::new(st));
        rt.icons.insert(format!("/{id}"), name);
    }
}

/// Opacity helper for panels that are drawn only when the pointer is inside (hit tests of the 3D view).
pub fn contains(rects: &[Rect], p: Pos2) -> bool {
    rects.iter().any(|r| r.contains(p))
}

/// A small text box next to the pointer that edits one entry of a frame: Enter or a click elsewhere commits,
/// Escape cancels.
pub struct EditBox {
    pub id: String,
    pub buf: String,
    first: bool,
}

impl EditBox {
    pub fn new(id: &str, buf: String) -> EditBox {
        EditBox { id: id.to_string(), buf, first: true }
    }

    /// `Some(true)` when the text is to be taken, `Some(false)` when cancelled, `None` while editing.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<bool> {
        let mut done = None;
        let at = ctx.pointer_latest_pos().unwrap_or(Pos2::ZERO) - egui::vec2(60.0, 12.0);
        egui::Area::new(egui::Id::unique("orig-edit")).order(egui::Order::Foreground).fade_in(false).fixed_pos(at).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.buf).desired_width(180.0));
                if self.first {
                    r.request_focus();
                    self.first = false;
                } else if r.lost_focus() {
                    done = Some(!ui.input(|i| i.key_pressed(egui::Key::Escape)));
                }
            });
        });
        done
    }
}
