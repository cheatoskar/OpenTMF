//! Turns a resolved control tree into a quad draw list (screen space).
//!
//! Menu space: x in [-1, 1] across the full width, mirrored (positive x is the left edge), y in
//! [-0.75, 0.75] bottom to top, larger z further away. A control covers
//! `pos + box.center ± box.half` (chunk 0700100e: centre then half size). Colours, text sizes and
//! atlases come from the control styles ([`crate::style`]).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use crate::archive::{Archive, Library, Value};
use crate::classes;
use crate::draw::{Blend, DrawList, Quad};
use crate::effect::{self, FocusClock, Since};
use crate::model::Item;
use crate::style::{self, Atlas, Shading, Style, StyleSheet, TextSize, TextState};
use crate::texture::Textures;

#[path = "font_audit.rs"]
mod font_audit;

/// Text the original fills in at runtime, as English msgids.
pub type Texts = HashMap<String, String>;

/// gettext catalogue (`GameData\Translations\<lang>\<lang>.mo`).
#[derive(Default)]
pub struct Catalog(HashMap<String, String>);

impl Catalog {
    pub fn load(path: &std::path::Path) -> Option<Catalog> {
        let d = std::fs::read(path).ok()?;
        let u = |o: usize| -> Option<u32> { Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?)) };
        if u(0)? != 0x9504_12de {
            return None;
        }
        let (n, oo, to) = (u(8)? as usize, u(12)? as usize, u(16)? as usize);
        let mut m = HashMap::new();
        for i in 0..n {
            let (l, o) = (u(oo + 8 * i)? as usize, u(oo + 8 * i + 4)? as usize);
            let (l2, o2) = (u(to + 8 * i)? as usize, u(to + 8 * i + 4)? as usize);
            let k = String::from_utf8_lossy(d.get(o..o + l)?).into_owned();
            let v = String::from_utf8_lossy(d.get(o2..o2 + l2)?).into_owned();
            m.insert(k, v);
        }
        Some(Catalog(m))
    }

    /// Adds translations for msgids the catalogue does not have (own texts of added controls); existing ones stay.
    pub fn add_missing(&mut self, pairs: &[(&str, &str)]) {
        for (k, v) in pairs {
            self.0.entry((*k).to_string()).or_insert_with(|| (*v).to_string());
        }
    }

    pub fn knows(&self, msgid: &str) -> bool {
        self.0.contains_key(msgid)
    }

    pub fn tr<'a>(&'a self, s: &'a str) -> &'a str {
        strip_context(self.0.get(s).map_or(s, String::as_str))
    }
}

/// `|Context|Text` (gettext-style context in msgids such as `|Inputs|Keys`): the context is never
/// shown. The German catalogue keeps the prefix in some translations; the reference page shows
/// `Tasten`, not `|Inputs|Tasten`.
fn strip_context(t: &str) -> &str {
    match t.strip_prefix('|').and_then(|r| r.split_once('|')) {
        Some((_, text)) => text,
        None => t,
    }
}

/// Glyphs of a CPlugFontBitmap (SLetter: code, uv rect, then i16 advance, x offset, cell width,
/// y offset, cell height, page; font units). The third value is the cell: `k` is 17 px = 1088
/// units on the page and advances 960, so neighbours overlap its empty right edge.
#[derive(Clone)]
pub struct Font {
    pub glyphs: HashMap<u32, Glyph>,
    /// Texture index per page.
    pub pages: Vec<Option<usize>>,
    /// Width of a font unit relative to its height, from the glyph pixel sizes: the metrics are
    /// square but the pages store glyphs narrower (`M`: 1536x1536 units, 24x32 px).
    pub aspect: f32,
    pub metrics: FontMetrics,
}

/// Vertical metrics of a bitmap font as fractions of the text size (one glyph cell is
/// [`FONT_LINE`] units).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontMetrics {
    /// `FontAscent / FontHeight` (CPlugFontBitmap 0904e003/007: 1674 / 2232 for United).
    pub ascent_ratio: f32,
    /// y range of the capital letters (0904e006, normalised): `VCenter2` centres on it.
    pub capital: [f32; 2],
    /// Height of a glyph cell relative to the text size, `FONT_LINE / FontAscent`. Fits the
    /// reference shots: text there is 0.93 +- 0.02 as tall as cells of the full size.
    pub cell_scale: f32,
    /// Shift of the glyph cells (in cells) so that the baseline sits at `1 - ascent_ratio` of
    /// the cell, where the font pages draw it (capitals: rows 2..24 of 32); the letter records
    /// say 1/3 (`yoff` -512 of 1536).
    pub cell_shift: f32,
}

impl Default for FontMetrics {
    fn default() -> Self {
        FontMetrics { ascent_ratio: 0.75, capital: [-0.2007, 0.6595], cell_scale: 1536.0 / 1674.0, cell_shift: 1.0 / 12.0 }
    }
}

impl FontMetrics {
    /// Top and bottom of the placed glyph cells relative to the baseline, in text sizes.
    pub fn cell_top(&self) -> f32 {
        self.ascent_ratio * self.cell_scale
    }
    pub fn cell_bottom(&self) -> f32 {
        (self.ascent_ratio - 1.0) * self.cell_scale
    }
}

#[derive(Clone, Copy)]
pub struct Glyph {
    pub uv: [f32; 4],
    pub width: f32,
    pub xoff: f32,
    pub advance: f32,
    pub yoff: f32,
    pub height: f32,
    pub page: usize,
}

/// Font units of one glyph cell (Latin glyph height).
pub const FONT_LINE: f32 = 1536.0;

fn load_font_page_path(tex: &mut Textures, p: &str) -> Option<usize> {
    // The font is only known by its hashed name, so relative refs resolve one folder
    // too high (Menu\Font\.. instead of Menu\Media\Font\..).
    let fixed = if p.len() >= 10 && p[..10].eq_ignore_ascii_case(r"Menu\Font\") {
        format!(r"Menu\Media\Font\{}", &p[10..])
    } else {
        p.to_string()
    };
    let loose = if fixed.len() >= 12 && fixed[fixed.len() - 12..].eq_ignore_ascii_case(".Texture.Gbx") {
        format!("{}.dds", &fixed[..fixed.len() - 12])
    } else {
        fixed.clone()
    };
    tex.get_image(&loose).or_else(|| tex.get(&fixed)).or_else(|| tex.get(p))
}

fn resolve_font_page(a: &Archive, tex: &mut Textures, index: u32) -> Option<usize> {
    let load = |tex: &mut Textures, p: &str| {
        if p.starts_with("resource:") {
            crate::engine_res::load_texture(tex, p)
        } else {
            load_font_page_path(tex, p)
        }
    };
    if let Some(p) = a.external.get(&index) {
        return load(tex, p);
    }
    let shader = a.node(index)?;
    let applies = shader.get("bitmap_applies").and_then(Value::as_list)?;
    for ap in applies {
        let Some(ap_idx) = ap.as_node() else { continue };
        let Some(ap_node) = a.node(ap_idx) else { continue };
        let Some(bmp_idx) = ap_node.node("bitmap") else { continue };
        if let Some(p) = a.external.get(&bmp_idx)
            && let Some(t) = load(tex, p)
        {
            return Some(t);
        }
    }
    None
}

fn add_glyph_aliases(root: &crate::archive::Node, letters: &[Glyph], glyphs: &mut HashMap<u32, Glyph>) {
    let Some(Value::Bytes(ranges)) = root.get("font_colors") else { return };
    let Some(Value::Bytes(table)) = root.get("0904e_004_1") else { return };
    for rec in ranges.as_chunks::<16>().0 {
        let start = u32::from_le_bytes(rec[0..4].try_into().unwrap());
        let end = u32::from_le_bytes(rec[4..8].try_into().unwrap());
        let base = u32::from_le_bytes(rec[8..12].try_into().unwrap()) as usize;
        let count = end.saturating_sub(start) as usize + 1;
        for off in 0..count {
            let Some(slot) = table.get((base + off) * 2..(base + off) * 2 + 2) else { break };
            let idx = u16::from_le_bytes([slot[0], slot[1]]) as usize;
            // Index 0 is the replacement box (U+25A1); keep genuinely unmapped codes missing.
            if idx > 0
                && let Some(&g) = letters.get(idx)
            {
                glyphs.entry(start + off as u32).or_insert(g);
            }
        }
    }
}

impl Font {
    pub fn load(lib: &mut Library, tex: &mut Textures, path: &str) -> Option<Font> {
        let a = lib.load(path).ok()?;
        let root = a.root()?;
        let Some(Value::Bytes(b)) = root.get("letters") else { return None };
        let mut glyphs = HashMap::new();
        let mut letter_vec = Vec::with_capacity(b.len() / 32);
        for rec in b.as_chunks::<32>().0 {
            let code = u32::from_le_bytes(rec[0..4].try_into().ok()?);
            let f = |k: usize| f32::from_le_bytes(rec[4 + 4 * k..8 + 4 * k].try_into().unwrap());
            let h = |k: usize| i16::from_le_bytes(rec[20 + 2 * k..22 + 2 * k].try_into().unwrap()) as f32;
            let glyph = Glyph {
                uv: [f(0), f(1), f(2), f(3)],
                // The record holds the right edge, counted from the pen like `xoff`: a "J" reaches left of it.
                width: h(2) - h(1),
                xoff: h(1),
                advance: h(0),
                yoff: h(3),
                height: h(4),
                page: h(5) as usize,
            };
            letter_vec.push(glyph);
            glyphs.insert(code, glyph);
        }
        add_glyph_aliases(root, &letter_vec, &mut glyphs);
        let page_nodes: Vec<u32> = root
            .get("font_page_fids")
            .or_else(|| root.get("pages"))
            .and_then(Value::as_list)
            .map(|l| l.iter().filter_map(|v| v.as_u32().or_else(|| v.as_node())).collect())
            .unwrap_or_default();
        let pages: Vec<Option<usize>> = page_nodes.iter().map(|&i| resolve_font_page(&a, tex, i)).collect();
        let mut ratios: Vec<f32> = letter_vec
            .iter()
            .filter(|g| g.width > 0.0 && g.height > 0.0)
            .filter_map(|g| {
                let img = &tex.images[(*pages.get(g.page)?)?];
                let px_w = (g.uv[2] - g.uv[0]).abs() * img.width as f32;
                let px_h = (g.uv[3] - g.uv[1]).abs() * img.height as f32;
                (px_h > 0.0).then(|| (px_w / g.width) / (px_h / g.height))
            })
            .collect();
        ratios.sort_by(f32::total_cmp);
        let aspect = ratios.get(ratios.len() / 2).copied().unwrap_or(1.0);
        let mut metrics = FontMetrics::default();
        if let (Some(h), Some(a)) = (root.u32("font_height"), root.u32("font_ascent"))
            && h > 0
            && a > 0
        {
            metrics.ascent_ratio = a as f32 / h as f32;
            metrics.cell_scale = FONT_LINE / a as f32;
        }
        if let Some(b) = root.floats("font_bbox").filter(|b| b.len() == 4 && b[1] <= b[3]) {
            metrics.capital = [b[1], b[3]];
        } else if let Some(g) = glyphs.get(&('0' as u32)) {
            // Led.Font stores an empty box (min > max): its digits' cells are taken instead,
            // in text sizes relative to the baseline.
            let s = metrics.cell_scale / FONT_LINE;
            let shift = (metrics.ascent_ratio - 1.0) - glyphs.get(&('M' as u32)).map_or(g.yoff, |m| m.yoff) / FONT_LINE;
            let bottom = (g.yoff + shift * FONT_LINE) * s;
            metrics.capital = [bottom, bottom + g.height * s];
        }
        if let Some(m) = glyphs.get(&('M' as u32)) {
            metrics.cell_shift = (metrics.ascent_ratio - 1.0) - m.yoff / FONT_LINE;
        }
        Some(Font { glyphs, pages, aspect, metrics })
    }

    pub fn measure(&self, s: &str) -> f32 {
        s.chars().filter_map(|c| self.glyphs.get(&(c as u32))).map(|g| g.advance).sum()
    }
}

pub struct Assets {
    pub font: Option<Font>,
    /// Other fonts named by styles (the race HUD's LED digits), by path.
    pub fonts: HashMap<String, Font>,
    pub styles: StyleSheet,
    /// Styles stored inline in a control (`0700_1010` with an empty id), by [`inline_key`].
    pub inline_styles: HashMap<String, Arc<Style>>,
    pub background: Option<usize>,
    /// Colour the still background is drawn with (stand-in for the planet video).
    pub background_tint: [f32; 4],
    pub catalog: Catalog,
}

impl Assets {
    /// The font a style names: `menu\` paths are the main font, others are looked up by lower-case path; an
    /// unresolved path falls back to the main font.
    pub fn font_of(&self, path: Option<&str>) -> Option<&Font> {
        let key = path.map(str::to_ascii_lowercase)?;
        if key.starts_with("menu\\") {
            return self.font.as_ref();
        }
        self.fonts.get(&key).or(self.font.as_ref())
    }

    /// [`Self::font_of`], but a style without any font path also gets the main font.
    pub fn font_or_main(&self, path: Option<&str>) -> Option<&Font> {
        self.font_of(path).or(self.font.as_ref())
    }
}

/// Values the original sets at runtime, keyed by `<card id>/<control id>`
/// (the card is the nearest `CGameControlCard*` ancestor; empty outside a card).
#[derive(Debug, Clone, Default)]
pub struct Runtime {
    /// Texts (English msgids, translated through the catalogue) and icon names of `CControlEnum`s.
    pub texts: Texts,
    /// Keys of [`Runtime::texts`] that hold names from user data (profiles, players, tracks): never translated.
    pub literal: HashSet<String>,
    /// Controls the original hides, by id, `<card id>/<control id>` or `<parent id>><control id>`;
    /// the whole subtree is skipped.
    pub hidden: HashSet<String>,
    /// Images the original puts into controls (track thumbnails, flags), by `<card id>/<control id>`:
    /// index into the texture list, stretched over the control (measured: not cropped).
    pub images: HashMap<String, usize>,
    /// Controls drawn in the selected state (the chosen difficulty), by id or `<card>/<id>`.
    pub selected: HashSet<String>,
    /// Open dialog frame: only its controls react ([`crate::interact::targets`]).
    pub modal: Option<String>,
    /// Window quads (`<parent id>><id>`) that hide the menu under them (dialog backgrounds).
    pub backdrops: HashSet<String>,
    /// Controls drawn disabled (the previous-page arrow on the first page), by id or `<card>/<id>`.
    pub disabled: HashSet<String>,
    /// Text colours the original sets (checkpoint delta), keyed like [`Runtime::texts`].
    pub colors: HashMap<String, [f32; 4]>,
    /// Scale about the centre and opacity of quads, keyed like [`Runtime::texts`].
    pub effects: HashMap<String, (f32, f32)>,
    /// Seconds since a quad was shown, for the effect its style has for that (3-2-1-Go), keyed like [`Runtime::texts`].
    pub shown_for: HashMap<String, f32>,
    /// Extra height (menu units) a box gets at its bottom edge, keyed `<parent id>><id>`: dialog windows the original
    /// sizes to their text.
    pub grow: HashMap<String, f32>,
    /// Extra width (menu units) a box gets, half on each side, keyed like [`Runtime::grow`]: windows the original
    /// sizes to their card count.
    pub widen: HashMap<String, f32>,
    /// Slider positions (0 = left .. 1 = right), keyed like [`Runtime::texts`]. Only sliders
    /// with a value are drawn and react.
    pub sliders: HashMap<String, f32>,
    /// Control styles replaced by name (in-race variants of menu styles), keyed like
    /// [`Runtime::texts`].
    pub styles: HashMap<String, String>,
    /// Icon names the original sets on buttons (the medal of a position card), keyed like
    /// [`Runtime::texts`]; replaces the control's `button_id`.
    pub icons: HashMap<String, String>,
    /// Still picture drawn full screen instead of the menu background (loading screens).
    pub background: Option<usize>,
    /// Entries (`CControlEntry`) that act as buttons (the nickname on the profile page), keyed like
    /// [`Runtime::texts`].
    pub clickable: HashSet<String>,
    /// Ids of buttons inside cards that are targets of their own (the remove cross of a profile card)
    /// instead of part of the card.
    pub inner_buttons: HashSet<String>,
    /// Those of [`Runtime::inner_buttons`] the arrow keys and a gamepad reach too.
    pub inner_keys: HashSet<String>,
    /// Rows of a `CControlList` (its items are drawn by the original), by list id: action text and
    /// value text per row, shown as the key list of the inputs page.
    pub list_rows: HashMap<String, Vec<[String; 2]>>,
    /// Entries the player can edit: drawn on a dark strip with the style's second text colour (reference
    /// `screenshot_233115.png`: nickname, e-mail and description of the profile page), keyed like [`Runtime::texts`].
    /// Enums get the same strip and the first text colour.
    pub editable: HashSet<String>,
    /// Entries whose text carries colour codes (`$f00`): drawn per character in those colours (player names,
    /// reference `profilwahl-start-globus.png`), keyed like [`Runtime::texts`].
    pub coded: HashSet<String>,
    /// Texts that break at their width and show only so many of their last lines (the chat), keyed like
    /// [`Runtime::texts`].
    pub tail: HashMap<String, usize>,
    /// Card a dialog opens focused on when the original picks one inside its grid (target id); `None` = the
    /// rule of [`crate::interact::MenuState::focus_default`].
    pub focus: Option<String>,
}

/// Strip behind an editable entry, fitted to the reference (background rgb 93,47,44 becomes 75,46,46).
const EDIT_FIELD_FILL: [f32; 4] = [0.08, 0.2, 0.22, 0.25];

impl Runtime {
    pub fn set(&mut self, key: &str, value: &str) {
        self.texts.insert(key.to_string(), value.to_string());
        self.literal.remove(key);
    }

    pub fn set_literal(&mut self, key: &str, value: &str) {
        self.texts.insert(key.to_string(), value.to_string());
        self.literal.insert(key.to_string());
    }

    pub fn is_literal(&self, key: &str) -> bool {
        self.literal.contains(key)
    }

    pub fn hide(&mut self, key: &str) {
        self.hidden.insert(key.to_string());
    }

    pub fn is_hidden(&self, it: &Item, card: Option<&str>, parent: Option<&str>) -> bool {
        let Some(id) = it.id.as_deref() else { return false };
        self.hidden.contains(id)
            || self.hidden.contains(&format!("{}/{id}", card.unwrap_or("")))
            || parent.is_some_and(|p| self.hidden.contains(&format!("{p}>{id}")))
    }
}

/// State a control is drawn in. Selects the icon cell (`CControlIconIndex`: normal, focus,
/// disabled, then the same three when selected) and the text settings of the style.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Visual {
    #[default]
    Normal,
    Focus,
    Pressed,
    Disabled,
    /// Checked/selected (the chosen difficulty): the second set of icon cells.
    Selected,
}

impl Visual {
    pub fn icon_state(self) -> usize {
        match self {
            Visual::Normal => 0,
            Visual::Focus | Visual::Pressed => 1,
            Visual::Disabled => 2,
            Visual::Selected => 3,
        }
    }

    /// Index into the style's three `STextSettings` (0701701b). Index 2 is the normal state
    /// (reference shots); 0 is the brighter focus colour, 1 the dimmed one (TextTitle3 grey,
    /// TrackListItem orange), used here for pressed and disabled.
    pub fn text_state(self) -> usize {
        match self {
            Visual::Normal | Visual::Selected => 2,
            Visual::Focus => 0,
            Visual::Pressed | Visual::Disabled => 1,
        }
    }
}

/// Path of a control: child indices from the frame root.
pub type ItemPath = Vec<usize>;

pub fn inline_key(a: &Arc<Archive>, index: u32) -> String {
    format!("{:p}#{index}", Arc::as_ptr(a))
}

/// Loads the styles stored inline in controls of `root` into `out`.
pub fn collect_inline_styles(root: &Item, lib: &mut Library, tex: &mut Textures, out: &mut HashMap<String, Arc<Style>>) {
    let mut all = Vec::new();
    root.walk(&mut all);
    for it in all {
        for field in ["style", "icon_style"] {
            let Some(idx) = it.field(field).and_then(Value::as_node).filter(|i| *i != u32::MAX) else { continue };
            let key = inline_key(&it.node.archive, idx);
            if out.contains_key(&key) {
                continue;
            }
            if let Some(r) = crate::model::resolve(lib, &it.node.archive, idx) {
                out.insert(key, Arc::new(style::load_style(lib, tex, &r)));
            }
        }
    }
}

/// Maps menu space to window pixels. Each axis is stretched to the full window (the 4:3 menu
/// space fills a wide screen).
#[derive(Debug, Clone, Copy)]
pub struct Viewport {
    pub w: f32,
    pub h: f32,
}

impl Viewport {
    pub fn new(w: u32, h: u32) -> Viewport {
        Viewport { w: w as f32, h: h as f32 }
    }

    /// Menu point to pixels (menu x is mirrored: +1 is the left edge; y up in [-0.75, 0.75]).
    pub fn px(&self, x: f32, y: f32) -> [f32; 2] {
        [(1.0 - x) * 0.5 * self.w, (0.75 - y) / 1.5 * self.h]
    }

    /// Pixels to a menu point.
    pub fn menu(&self, px: f32, py: f32) -> [f32; 2] {
        [1.0 - 2.0 * px / self.w, 0.75 - 1.5 * py / self.h]
    }

    /// Menu box (centre, half size) to a pixel rect (x0, y0, x1, y1).
    pub fn rect(&self, c: [f32; 2], half: [f32; 2]) -> [f32; 4] {
        let a = self.px(c[0] + half[0].abs(), c[1] + half[1].abs());
        let b = self.px(c[0] - half[0].abs(), c[1] - half[1].abs());
        [a[0], a[1], b[0], b[1]]
    }
}

struct Ctx<'a> {
    vp: Viewport,
    assets: &'a Assets,
    runtime: &'a Runtime,
    visuals: &'a HashMap<ItemPath, Visual>,
    clock: &'a FocusClock,
    /// Focus change of the control being drawn or of the card it is on.
    since: Option<Since>,
    /// An effect drawn so far still changes.
    running: bool,
    out: Vec<(f32, Quad)>,
    background: Option<usize>,
    root_id: Option<&'a str>,
    /// The control being drawn is in [`Runtime::selected`] (flag 0x2000 of the original), also while focused.
    chosen: bool,
    /// An ancestor is chosen: its parts (the card background) carry the flag too.
    chosen_above: bool,
    /// Controls whose drawn extent is wanted ([`draw_over_scene_extents`]), and what was found.
    wanted: &'a [&'a str],
    extents: Vec<[f32; 4]>,
    /// See [`View::shifts`].
    shifts: &'a [Shift<'a>],
    /// Quads of each control with a `BackgroundLayerBlur` material, and whether it is a dialog's window.
    blurred: Vec<(Range<usize>, bool)>,
    /// The control being drawn is in [`Runtime::backdrops`].
    dialog: bool,
}

impl<'a> Ctx<'a> {
    fn new(vp: Viewport, assets: &'a Assets, runtime: &'a Runtime, visuals: &'a HashMap<ItemPath, Visual>) -> Ctx<'a> {
        static STILL: std::sync::LazyLock<FocusClock> = std::sync::LazyLock::new(FocusClock::default);
        Ctx {
            vp,
            assets,
            runtime,
            visuals,
            clock: &STILL,
            since: None,
            running: false,
            out: Vec::new(),
            background: None,
            root_id: None,
            chosen: false,
            chosen_above: false,
            wanted: &[],
            extents: Vec::new(),
            shifts: &[],
            blurred: Vec::new(),
            dialog: false,
        }
    }
}

pub fn style_of<'a>(assets: &'a Assets, it: &Item) -> Option<&'a Arc<Style>> {
    if let Some(name) = str_field(it, "style_id") {
        return assets.styles.get(name);
    }
    let idx = it.field("style").and_then(Value::as_node)?;
    assets.inline_styles.get(&inline_key(&it.node.archive, idx))
}

fn quad(rect: [f32; 4], uv: [f32; 4], color: [f32; 4], texture: Option<usize>) -> Quad {
    Quad::new(rect, uv, color, texture)
}

/// Draws `root` (a frame) into a draw list of `w`×`h` pixels, every control in its normal state.
pub fn draw(root: &Item, assets: &Assets, runtime: &Runtime, w: u32, h: u32) -> DrawList {
    draw_with(root, assets, runtime, w, h, &HashMap::new())
}

/// Like [`draw`]; `visuals` sets the state of a control and its whole subtree by path.
pub fn draw_with(
    root: &Item,
    assets: &Assets,
    runtime: &Runtime,
    w: u32,
    h: u32,
    visuals: &HashMap<ItemPath, Visual>,
) -> DrawList {
    draw_view(root, assets, runtime, w, h, &View { visuals, clock: &FocusClock::default(), over: false, wanted: &[], shifts: &[] }).list
}

/// How [`draw_view`] shows a screen.
pub struct View<'a> {
    pub visuals: &'a HashMap<ItemPath, Visual>,
    pub clock: &'a FocusClock,
    /// Over the running race ([`draw_over_scene`]).
    pub over: bool,
    /// See [`draw_over_scene_extents`].
    pub wanted: &'a [&'a str],
    pub shifts: &'a [Shift<'a>],
}

/// A control drawn away from its place, with all it holds.
#[derive(Debug, Clone, Copy)]
pub struct Shift<'a> {
    pub id: &'a str,
    /// Menu units (x to the left, y up).
    pub by: [f32; 2],
    /// Only what lies in the control's box at its place is seen.
    pub window: bool,
}

pub struct Drawn {
    pub list: DrawList,
    pub extents: Vec<[f32; 4]>,
    /// A control effect goes on: the list is another one a moment later.
    pub running: bool,
}

/// [`draw_with`] or [`draw_over_scene_extents`] with running control effects.
pub fn draw_view(root: &Item, assets: &Assets, runtime: &Runtime, w: u32, h: u32, view: &View) -> Drawn {
    let background = runtime.background.or(assets.background).filter(|_| !view.over);
    let mut d = draw_impl(root, assets, runtime, w, h, view, background);
    if view.over {
        d.list.clear = [0.0; 4];
    }
    d
}

/// Like [`draw_with`] for a dialog over the running race: no still background (behind a window
/// the original shows the live 3D scene) and a transparent clear, so the list composes over it.
pub fn draw_over_scene(
    root: &Item,
    assets: &Assets,
    runtime: &Runtime,
    w: u32,
    h: u32,
    visuals: &HashMap<ItemPath, Visual>,
) -> DrawList {
    draw_over_scene_extents(root, assets, runtime, w, h, visuals, &[]).0
}

/// [`draw_over_scene`], and for each drawn control with an id in `wanted` the pixel rectangle (x0, y0, x1, y1) that its
/// quads and those of its children cover.
pub fn draw_over_scene_extents(
    root: &Item,
    assets: &Assets,
    runtime: &Runtime,
    w: u32,
    h: u32,
    visuals: &HashMap<ItemPath, Visual>,
    wanted: &[&str],
) -> (DrawList, Vec<[f32; 4]>) {
    let d = draw_view(root, assets, runtime, w, h, &View { visuals, clock: &FocusClock::default(), over: true, wanted, shifts: &[] });
    (d.list, d.extents)
}

fn extent(quads: &[(f32, Quad)]) -> Option<[f32; 4]> {
    quads
        .iter()
        .map(|(_, q)| match q.clip {
            Some(c) => [q.rect[0].max(c[0]), q.rect[1].max(c[1]), q.rect[2].min(c[2]), q.rect[3].min(c[3])],
            None => q.rect,
        })
        .filter(|r| r[2] > r[0] && r[3] > r[1])
        .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// Part of an environment's loading picture (`LoadScreen.Texture.gbx`, 1024x1024) shown: a 4:3
/// image in the middle of the square texture (black rows above and below, measured: v 0.125 to
/// 0.875), stretched over the whole screen like the original does (reference 0612b/005; the
/// logo baked into the picture's bottom right corner stays visible, which cropping to the
/// screen's aspect would lose). The picture is a motion blur, so the stretch does not show.
fn load_screen_uv() -> [f32; 4] {
    [0.0, 0.125, 1.0, 0.875]
}

fn draw_impl(root: &Item, assets: &Assets, runtime: &Runtime, w: u32, h: u32, view: &View, background: Option<usize>) -> Drawn {
    let mut cx = Ctx { background, root_id: root.id.as_deref(), wanted: view.wanted, clock: view.clock, shifts: view.shifts, ..Ctx::new(Viewport::new(w, h), assets, runtime, view.visuals) };
    if let Some(bg) = background {
        // Placeholder for the planet video (BgPlanete.bik): the still background, tinted.
        let (w, h) = (cx.vp.w, cx.vp.h);
        let tint = if runtime.background.is_some() { [1.0; 4] } else { assets.background_tint };
        let uv = if runtime.background.is_some() { load_screen_uv() } else { [0.0, 0.0, 1.0, 1.0] };
        cx.out.push((1e9, quad([0.0, 0.0, w, h], uv, tint, Some(bg))));
    }
    let mut path = Vec::new();
    draw_tree(&mut cx, root, None, None, root.id.as_deref(), Visual::Normal, &mut path);
    // One list for the whole menu, far first, as the original draws an overlay zone: every blended
    // visual is keyed by its view depth and that one list is sorted by depth;
    // frames are not drawn as blocks. Stable for equal depth (tree order).
    let first = usize::from(background.is_some());
    let list = DrawList {
        width: w,
        height: h,
        clear: [0.08, 0.0, 0.0, 1.0],
        textures: Vec::new(),
        quads: blur_first(&cx.out, &cx.blurred, first),
    };
    Drawn { list, extents: cx.extents, running: cx.running }
}

/// `out` far first, with the blurred scene copied in before anything else is drawn
/// (analysis of the original executable): a first pass over the zone copies it into the shapes of the
/// `BackgroundLayerBlur` controls, the second draws all controls with plain alpha blending. So the soft edge of a focused
/// card tints the picture under it. A control inside the box of one that has copied already copies nothing.
/// A dialog is an overlay zone of its own and covers its page. `first`: quads before the first zone.
fn blur_first(out: &[(f32, Quad)], blurred: &[(Range<usize>, bool)], first: usize) -> Vec<Quad> {
    const NONE: usize = usize::MAX;
    let mut owner = vec![NONE; out.len()];
    for (k, (r, _)) in blurred.iter().enumerate() {
        owner[r.clone()].fill(k);
    }
    let mut order: Vec<usize> = (0..out.len()).collect();
    order.sort_by(|&a, &b| out[b].0.partial_cmp(&out[a].0).unwrap_or(std::cmp::Ordering::Equal));

    let mut quads: Vec<Quad> = Vec::with_capacity(out.len() * 2);
    let (mut start, mut copies, mut boxes): (usize, Vec<Quad>, Vec<[f32; 4]>) = (first, Vec::new(), Vec::new());
    let mut seen = vec![false; blurred.len()];
    for i in order {
        let k = owner[i];
        if k != NONE && !std::mem::replace(&mut seen[k], true) {
            let (range, dialog) = &blurred[k];
            if *dialog {
                quads.splice(start..start, copies.drain(..));
                start = quads.len();
                boxes.clear();
            }
            let own = &out[range.clone()];
            let b = own.iter().map(|(_, q)| q.rect).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
            if let Some(b) = b
                && !boxes.iter().any(|o| inside(b, *o))
            {
                boxes.push(b);
                copies.extend(own.iter().map(|(_, q)| q).filter(|q| q.blend == Blend::Blur && q.mask.is_none()));
            }
        }
        let mut q = out[i].1;
        if q.blend == Blend::Blur {
            q.blend = Blend::Alpha;
        }
        quads.push(q);
    }
    quads.splice(start..start, copies);
    quads
}

fn inside(b: [f32; 4], outer: [f32; 4]) -> bool {
    // Boxes of equal size differ by rounding.
    const EPS: f32 = 0.01;
    b[0] >= outer[0] - EPS && b[1] >= outer[1] - EPS && b[2] <= outer[2] + EPS && b[3] <= outer[3] + EPS
}

/// Card id that runtime values of the children of `it` are keyed by.
pub fn card_scope<'a>(it: &'a Item, card: Option<&'a str>) -> Option<&'a str> {
    if classes::is_kind_of(it.class, classes::CGAME_CONTROL_CARD) { it.id.as_deref() } else { card }
}

fn draw_tree(cx: &mut Ctx, it: &Item, card: Option<&str>, parent: Option<&str>, frame: Option<&str>, visual: Visual, path: &mut ItemPath) {
    if cx.runtime.is_hidden(it, card, parent) {
        return;
    }
    let frame = if parent == cx.root_id
        && (it.class == classes::CGAME_MENU_FRAME || classes::is_kind_of(it.class, classes::CCONTROL_FRAME))
        && !matches!(it.id.as_deref(), Some("MenuFrameInstance" | "FrameTemplate" | "FrameContent"))
    {
        it.id.as_deref().or(frame)
    } else {
        frame
    };
    let mut visual = cx.visuals.get(path.as_slice()).copied().unwrap_or(visual);
    let since_above = cx.since;
    cx.since = cx.clock.since(path).or(cx.since);
    cx.chosen = cx.chosen_above;
    if let Some(id) = it.id.as_deref() {
        let scoped = |set: &HashSet<String>| {
            set.contains(id)
                || card.is_some_and(|c| set.contains(&format!("{c}/{id}")))
                || parent.is_some_and(|p| set.contains(&format!("{p}>{id}")))
        };
        cx.chosen |= scoped(&cx.runtime.selected);
        if scoped(&cx.runtime.disabled) {
            visual = Visual::Disabled;
        } else if visual == Visual::Normal && cx.chosen {
            visual = Visual::Selected;
        }
    }
    cx.dialog = parent.is_some_and(|p| it.id.as_deref().is_some_and(|id| cx.runtime.backdrops.contains(&format!("{p}>{id}"))));
    if cx.dialog
        && let Some((c, half)) = grown_geometry(cx.runtime, it, parent)
    {
        // Bgs1 is BackgroundLayerBlur: a window shows the (blurred) 3D scene behind it, not the
        // menu controls under it. Redraw the background there so a dialog covers its page.
        // Over the race there is no blur to draw and no reference for a stand-in: nothing is drawn.
        if let Some(bg) = cx.background {
            let r = cx.vp.rect(c, half);
            let uv = [r[0] / cx.vp.w, r[1] / cx.vp.h, r[2] / cx.vp.w, r[3] / cx.vp.h];
            cx.out.push((it.pos[2] + QUAD_DEPTH + 0.0005, quad(r, uv, cx.assets.background_tint, Some(bg))));
        }
    }
    let start = cx.out.len();
    if it.class == classes::CCONTROL_LIST {
        draw_list_rows(cx, it, frame, path);
    } else {
        draw_item(cx, it, card, parent, frame, visual);
    }
    let card = card_scope(it, card);
    let above = cx.chosen_above;
    cx.chosen_above = cx.chosen;
    for (i, c) in it.children.iter().enumerate() {
        path.push(i);
        draw_tree(cx, c, card, it.id.as_deref(), frame, visual, path);
        path.pop();
    }
    cx.chosen_above = above;
    cx.since = since_above;
    if let Some(s) = cx.shifts.iter().find(|s| it.id.as_deref() == Some(s.id)) {
        let (o, p) = (cx.vp.px(0.0, 0.0), cx.vp.px(s.by[0], s.by[1]));
        shift_quads(&mut cx.out[start..], [p[0] - o[0], p[1] - o[1]]);
        if let Some((c, half)) = geometry(it).filter(|_| s.window) {
            clip_quads(&mut cx.out[start..], cx.vp.rect(c, half));
        }
    }
    if it.id.as_deref().is_some_and(|id| cx.wanted.contains(&id))
        && let Some(r) = extent(&cx.out[start..])
    {
        cx.extents.push(r);
    }
    // A disabled card without a dedicated disabled atlas cell has no visible disabled state in
    // its styles, so fade the whole card (our choice; the original's dimming is not in the data).
    // Cards whose icons define a disabled cell (`cells[2]`, e.g. `Bgs1InRace` `BgButtonSmall`
    // cell 3 grey pill) already switch artwork and keep full alpha.
    if classes::is_kind_of(it.class, classes::CGAME_CONTROL_CARD)
        && it.id.as_deref().is_some_and(|id| cx.runtime.disabled.contains(id))
        && !has_disabled_icon_cell(cx, it, it.id.as_deref())
    {
        for (_, q) in &mut cx.out[start..] {
            q.color[3] *= DISABLED_CARD_ALPHA;
        }
    }
}

/// `quads` moved by `by` pixels.
fn shift_quads(quads: &mut [(f32, Quad)], by: [f32; 2]) {
    for (_, q) in quads {
        for r in std::iter::once(&mut q.rect).chain(q.clip.as_mut()) {
            for (i, v) in r.iter_mut().enumerate() {
                *v += by[i % 2];
            }
        }
    }
}

fn clip_quads(quads: &mut [(f32, Quad)], to: [f32; 4]) {
    for (_, q) in quads {
        let c = q.clip.unwrap_or(to);
        q.clip = Some([c[0].max(to[0]), c[1].max(to[1]), c[2].min(to[2]), c[3].min(to[3])]);
    }
}

fn has_disabled_icon_cell(cx: &Ctx, it: &Item, card: Option<&str>) -> bool {
    let key = format!("{}/{}", card.unwrap_or(""), it.id.as_deref().unwrap_or(""));
    let style = cx.runtime.styles.get(&key).and_then(|n| cx.assets.styles.get(n)).or_else(|| style_of(cx.assets, it));
    if let Some(atlas) = style.and_then(|s| s.atlas.as_ref()) {
        let name = str_field(it, "substyle").unwrap_or("");
        if let Some(icon) = atlas.icons.get(name)
            && icon.cells[2] != u32::MAX
            && icon.cells[2] != icon.cells[0]
        {
            return true;
        }
    }
    it.children.iter().any(|c| {
        !c.id.as_deref().is_some_and(|id| cx.runtime.hidden.contains(id))
            && has_disabled_icon_cell(cx, c, card)
    })
}

/// Opacity of a disabled card when its styles have no disabled atlas cell (our choice; not in menu data).
const DISABLED_CARD_ALPHA: f32 = 0.35;

/// Depth of a quad's picture behind its control: the original places the icon tree at
/// the alignment offset and z 0.001. The third box value is not used there.
const QUAD_DEPTH: f32 = 0.001;

/// Depth of a slider's bar and cursor in front of the slider: the original moves both
/// trees to z -0.5, so they cover the `BgSlider` groove quads next to them.
const SLIDER_DEPTH: f32 = -0.5;

/// Centre and half size of a control in menu space (chunk 0700100e: centre then half size,
/// relative to the control's origin). `None` for controls without a box.
pub fn geometry(it: &Item) -> Option<([f32; 2], [f32; 2])> {
    let b = it.field("box").and_then(Value::as_floats)?;
    if b[3] < 0.0 || b[4] < 0.0 {
        return None;
    }
    Some(([it.pos[0] + b[0], it.pos[1] + b[1]], [b[3], b[4]]))
}

fn str_field<'a>(it: &'a Item, k: &str) -> Option<&'a str> {
    it.field(k).and_then(Value::as_str)
}

fn runtime_value<'a>(cx: &'a Ctx, it: &Item, card: Option<&str>) -> Option<&'a String> {
    let key = format!("{}/{}", card.unwrap_or(""), it.id.as_deref().unwrap_or(""));
    cx.runtime.texts.get(&key)
}

/// Alignment codes of chunk 0700100e (vertical first): halign 0 left, 1 centre, 2 right,
/// 3 none; valign 0 top, 1 centre, 2 bottom, 3 none, 4 centre of the capitals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Align {
    pub h: u32,
    pub v: u32,
}

impl Align {
    pub fn of(it: &Item) -> Align {
        let g = |k| it.field(k).and_then(Value::as_u32).unwrap_or(3);
        Align { h: g("halign"), v: g("valign") }
    }
}

/// Anchor of a text in its box (text drawing of a `CControlStyle`). Menu x is mirrored, so the left
/// edge is `cx + hx`. Code 3 keeps the control's origin.
pub fn text_anchor(align: Align, origin: [f32; 2], c: [f32; 2], half: [f32; 2]) -> [f32; 2] {
    let x = match align.h {
        0 => c[0] + half[0],
        1 => c[0],
        2 => c[0] - half[0],
        _ => origin[0],
    };
    let y = match align.v {
        0 => c[1] + half[1],
        1 | 4 => c[1],
        2 => c[1] - half[1],
        _ => origin[1],
    };
    [x, y]
}

/// Baseline of a text of `size` whose anchor is at `anchor_y` (`CPlugTreeGenText`): centre puts
/// half the ascent (`FontAscent / FontHeight`) below the anchor, centre2 the middle of the
/// capitals, top/bottom the glyph cell edges.
pub fn baseline(valign: u32, anchor_y: f32, size: f32, m: &FontMetrics) -> f32 {
    match valign {
        0 => anchor_y - size * m.cell_top(),
        1 => anchor_y - 0.5 * size * m.ascent_ratio,
        2 => anchor_y - size * m.cell_bottom(),
        4 => anchor_y - 0.5 * size * (m.capital[0] + m.capital[1]),
        _ => anchor_y,
    }
}

/// Left end (on screen, i.e. the larger menu x) of a text `width` wide at `anchor_x`.
pub fn text_start(halign: u32, anchor_x: f32, width: f32) -> f32 {
    match halign {
        1 => anchor_x + 0.5 * width,
        2 => anchor_x + width,
        _ => anchor_x,
    }
}

/// Row layout of the inputs list (`FrameConfigureInputs/ListInputs`, list chunk 0700f007/00a): two
/// columns of 0.5 and 0.828, row pitch 0.05 (chunk values); first row, bar width and the gap to the
/// header measured on the reference shot `steuerung-tastenbelegung-1.png`.
const LIST_COL1: f32 = 0.5;
const LIST_PITCH: f32 = 0.05;
const LIST_BAR_HEIGHT: f32 = 0.046;
const LIST_BAR_WIDTH: f32 = 1.386;
const LIST_FIRST_ROW_Y: f32 = 0.409;

/// File list of the save dialog (`FrameDialogSaveAs/ListFiles`). Chunk 0700f007: 12 rows, a bar column 0.75 wide
/// in style `ListFocus` and the text column `ShortFileName` 0.75 wide in `TextStaticSmall`; chunk 0700f00a: row
/// pitch 0.0625 and gap 0.005 (bar = pitch - gap, as the inputs list's measured 0.046 for 0.05 - 0.005). The rows
/// start at the list's position (its box is not used): 12 rows from y 0.391 end at the bottom of `QuadBg1`.
/// First row centred on that position as measured for the inputs list; no reference picture of this dialog.
const FILES_PITCH: f32 = 0.0625;
const FILES_BAR_HEIGHT: f32 = 0.0575;
const FILES_WIDTH: f32 = 0.75;

/// Rows of a list are targets of their own: their path is the list's path with this plus the row index.
const LIST_ROW_PATH: usize = 1 << 20;

/// Path of row `k` of the list at `path` (the hover and focus state of the row, see [`list_row_rect`]).
pub fn list_row_path(path: &[usize], k: usize) -> ItemPath {
    let mut p = path.to_vec();
    p.push(LIST_ROW_PATH + k);
    p
}

/// Left edge (mirrored x), centre of the first row, pitch, bar width and height of the rows of a list.
fn list_rows_layout(it: &Item) -> Option<(f32, f32, f32, f32, f32)> {
    if it.id.as_deref() == Some("ListFiles") {
        return Some((it.pos[0], it.pos[1], FILES_PITCH, FILES_WIDTH, FILES_BAR_HEIGHT));
    }
    let (c, half) = geometry(it)?;
    Some((c[0] + half[0], LIST_FIRST_ROW_Y, LIST_PITCH, LIST_BAR_WIDTH, LIST_BAR_HEIGHT))
}

/// Hit rectangle of row `k` of a list drawn by [`draw_list_rows`] (min x, min y, max x, max y; x mirrored as in
/// the data): the row's bar.
pub fn list_row_rect(it: &Item, k: usize) -> Option<[f32; 4]> {
    let (left, first, pitch, width, height) = list_rows_layout(it)?;
    let y = first - k as f32 * pitch;
    Some([left - width, y - height * 0.5, left, y + height * 0.5])
}

fn draw_list_rows(cx: &mut Ctx, it: &Item, frame: Option<&str>, path: &[usize]) {
    let Some(rows) = it.id.as_deref().and_then(|id| cx.runtime.list_rows.get(id)) else { return };
    let Some((left, first, pitch, width, height)) = list_rows_layout(it) else { return };
    let files = it.id.as_deref() == Some("ListFiles");
    let z = it.pos[2];
    let assets = cx.assets;
    // Both bar styles draw the `BgCard` cell of `BgsPlayerCard` (`ListFocus.ControlStyle.Gbx`: default_substyle).
    let bar_style = assets.styles.get(if files { "ListFocus" } else { "BgCard" }).cloned();
    let label = assets.styles.get("TextStaticSmall").cloned();
    let value = assets.styles.get("TextValueSmall").cloned();
    for (k, row) in rows.iter().enumerate() {
        let y = first - k as f32 * pitch;
        // Only the file list shows the hovered/focused row (its bar style is `ListFocus`).
        let visual = if files { cx.visuals.get(&list_row_path(path, k)).copied().unwrap_or(Visual::Normal) } else { Visual::Normal };
        if let Some(atlas) = bar_style.as_ref().and_then(|s| s.atlas.clone()) {
            draw_icon(cx, z + 0.001, [left - width * 0.5, y], [width * 0.5, height * 0.5], &atlas, "BgCard", visual);
        }
        let align = Align { h: 0, v: 1 };
        let columns = if files { 1 } else { 2 };
        for (col, (text, style_id, style)) in [(&row[0], "TextStaticSmall", &label), (&row[1], "TextValueSmall", &value)].into_iter().enumerate().take(columns) {
            let font = style.as_deref().map_or(assets.font.as_ref(), |s| assets.font_or_main(s.font.as_deref()));
            font_audit::audit_list_row(assets, frame, it.id.as_deref(), col, style_id, style.as_deref(), font, text);
            let Some(style) = style else { continue };
            // The value column is white in the reference; the style's first state is the blue of
            // a value in a card, its third the plain white. A focused file row takes the focused state
            // (state index: +2 when focused).
            let state = if col == 1 || files && matches!(visual, Visual::Focus | Visual::Pressed) { 2 } else { 0 };
            let ts = style.text.get(state).cloned().map(|mut t| {
                t.format.clear();
                t
            });
            let Some(ts) = ts else { continue };
            let x = left - 0.002 - if col == 0 { 0.0 } else { LIST_COL1 };
            let width = match (files, col) {
                (true, _) => FILES_WIDTH - 0.02,
                (false, 0) => LIST_COL1 - 0.02,
                _ => 0.85,
            };
            draw_text(cx, font, (z - 0.001, [x, y]), align, text, style.letters(), Some(width), &ts, None);
        }
    }
}

/// [`geometry`] with the box grown downwards by [`Runtime::grow`] and sideways by [`Runtime::widen`].
fn grown_geometry(runtime: &Runtime, it: &Item, parent: Option<&str>) -> Option<([f32; 2], [f32; 2])> {
    let (mut c, mut half) = geometry(it)?;
    if let (Some(p), Some(id)) = (parent, it.id.as_deref()) {
        let key = format!("{p}>{id}");
        if let Some(g) = runtime.grow.get(&key) {
            c[1] -= g * 0.5;
            half[1] += g * 0.5;
        }
        if let Some(w) = runtime.widen.get(&key) {
            half[0] += w * 0.5;
        }
    }
    Some((c, half))
}

fn draw_item(cx: &mut Ctx, it: &Item, card: Option<&str>, parent: Option<&str>, frame: Option<&str>, visual: Visual) {
    let Some((c, half)) = grown_geometry(cx.runtime, it, parent) else { return };
    let z = it.pos[2];
    let key = format!("{}/{}", card.unwrap_or(""), it.id.as_deref().unwrap_or(""));
    let swapped_id = cx.runtime.styles.get(&key).map(String::as_str);
    let swapped = swapped_id.and_then(|n| cx.assets.styles.get(n));
    let style = swapped.or_else(|| style_of(cx.assets, it)).cloned();
    if let Some(&t) = cx.runtime.images.get(&key) {
        cx.out.push((z, quad(cx.vp.rect(c, half), [0.0, 0.0, 1.0, 1.0], [1.0; 4], Some(t))));
        return;
    }
    if it.class == classes::CCONTROL_UI_RANGE {
        // The original fills the range (loading bar) from the left with the style's "ProgressBar" icon
        // (Bgs1 atlas cell 18, 9-slice), not with a flat colour; menu x runs right to left.
        if let Some(&v) = cx.runtime.sliders.get(&key) {
            let v = v.clamp(0.0, 1.0);
            let r = cx.vp.rect(c, half);
            let w = (r[2] - r[0]) * v;
            if w > 0.5 {
                match style.as_ref().and_then(|s| s.atlas.clone()).filter(|a| a.icons.contains_key("ProgressBar")) {
                    Some(atlas) => {
                        let fc = [c[0] + half[0] * (1.0 - v), c[1]];
                        draw_icon(cx, z, fc, [half[0] * v, half[1]], &atlas, "ProgressBar", visual);
                    }
                    None => cx.out.push((z, quad([r[0], r[1], r[0] + w, r[3]], [0.0, 0.0, 1.0, 1.0], [0.96, 0.62, 0.05, 1.0], None))),
                }
            }
        }
        return;
    }
    if classes::is_kind_of(it.class, classes::CCONTROL_SLIDER)
        && let Some(&v) = cx.runtime.sliders.get(&key)
    {
        if let Some(st) = style.as_ref() {
            draw_slider(cx, z + SLIDER_DEPTH, c, half, it, st, v, visual);
        }
        return;
    }
    if classes::is_kind_of(it.class, classes::CCONTROL_QUAD)
        && let Some(&v) = cx.runtime.sliders.get(&key)
    {
        if let Some(atlas) = style.as_ref().and_then(|s| s.atlas.clone()) {
            draw_icon(cx, z + QUAD_DEPTH, c, half, &atlas, str_field(it, "substyle").unwrap_or(""), visual);
        }
        draw_hue_bar(cx, z, c, half, v);
        return;
    }
    if classes::is_kind_of(it.class, classes::CCONTROL_QUAD) {
        let sub = cx.runtime.icons.get(&key).map(String::as_str).or_else(|| str_field(it, "substyle")).unwrap_or("");
        // Blinking highlights are switched on by the original only on events.
        if sub.ends_with("Blink") {
            return;
        }
        if let Some(atlas) = style.as_ref().and_then(|s| s.atlas.clone()) {
            let shown = cx.runtime.shown_for.get(&key).and_then(|t| style.as_ref()?.effect.as_ref()?.shown.as_ref()?.sample(*t));
            let (scale, alpha) = shown.map(|k| (k.scale[0], k.alpha)).or_else(|| cx.runtime.effects.get(&key).copied()).unwrap_or((1.0, 1.0));
            let first = cx.out.len();
            // A negative width turns the picture over the control's place (the card behind the own rank on servers; reference:
            // the original on a server, 14.11.2026).
            let turned = it.field("quad_uv").and_then(Value::as_f32).is_some_and(|w| w < 0.0);
            let c = if turned { [2.0 * it.pos[0] - c[0], c[1]] } else { c };
            draw_icon(cx, z + QUAD_DEPTH, c, [half[0] * scale, half[1] * scale], &atlas, sub, visual);
            let middle = cx.vp.rect(c, half);
            for (_, q) in &mut cx.out[first..] {
                q.color[3] *= alpha;
                if turned {
                    mirror(q, middle[0] + middle[2]);
                }
            }
        }
        return;
    }
    if classes::is_kind_of(it.class, classes::CCONTROL_BUTTON) {
        // The icon is `button_id` of the button's icon style (or its style); pager arrows and
        // list tools have none and name their icon in the label.
        let icon_node = it.field("icon_style").and_then(Value::as_node);
        let has_icons = |s: &&Arc<Style>| s.atlas.as_ref().is_some_and(|a| !a.icons.is_empty());
        // An icon style that is a FuncEnum file (`Icons64x64_1.FuncEnum.Gbx`, the green arrows of the
        // vehicle cards) is the style sheet entry of the same name.
        let named = || {
            let path = it.node.archive.external.get(&icon_node?)?;
            let file = path.rsplit(['\\', '/']).next()?;
            let stem = file.split('.').next()?;
            cx.assets.styles.get(stem).filter(has_icons).cloned()
        };
        let icon_style = icon_node
            .and_then(|i| cx.assets.inline_styles.get(&inline_key(&it.node.archive, i)))
            .filter(has_icons)
            .cloned()
            .or_else(named)
            .or(style.clone());
        let name = cx.runtime.icons.get(&key).map(String::as_str);
        let name = name.or_else(|| str_field(it, "button_id").filter(|n| !n.is_empty())).or_else(|| str_field(it, "label"));
        if let Some(atlas) = icon_style.and_then(|s| s.atlas.clone())
            && let Some(name) = name
        {
            let first = cx.out.len();
            draw_icon(cx, z, c, half, &atlas, name, visual);
            paint_shape(cx, first, &key);
            for (_, q) in &mut cx.out[first..] {
                q.turn = it.turn;
            }
        }
        // Text buttons (player count) show a text only when the original sets one.
        if runtime_value(cx, it, card).is_none() {
            return;
        }
    }
    let is_enum = classes::is_kind_of(it.class, classes::CCONTROL_ENUM);
    let literal_enum = is_enum && cx.runtime.is_literal(&format!("{}/{}", card.unwrap_or(""), it.id.as_deref().unwrap_or("")));
    if is_enum && !literal_enum && let Some(atlas) = style.as_ref().and_then(|s| s.atlas.clone()) {
        // The icon (enum value) is set by the original.
        if let Some(name) = runtime_value(cx, it, card).cloned() {
            let first = cx.out.len();
            draw_icon(cx, z, c, half, &atlas, &name, visual);
            paint_shape(cx, first, &key);
        }
        return;
    }
    let is_label = classes::is_kind_of(it.class, classes::CCONTROL_LABEL);
    let is_entry = classes::is_kind_of(it.class, classes::CCONTROL_ENTRY);
    let editable = (is_entry || is_enum) && cx.runtime.editable.contains(&key);
    if editable {
        cx.out.push((z, quad(cx.vp.rect(c, half), [0.0; 4], EDIT_FIELD_FILL, None)));
    }
    // An enum with a text style (the video dialog's antialias list) shows its value as text.
    if !(is_label || is_entry || is_enum || classes::is_kind_of(it.class, classes::CCONTROL_BUTTON)) {
        return;
    }
    let raw = runtime_value(cx, it, card).cloned();
    let raw = raw.or_else(|| if is_label { str_field(it, "label").map(str::to_string) } else { None });
    let Some(raw) = raw else { return };
    let literal = cx.runtime.is_literal(&format!("{}/{}", card.unwrap_or(""), it.id.as_deref().unwrap_or("")));
    // Placeholders the original replaces or hides at runtime; a literal (a file or player name) is shown as it is.
    if raw.is_empty() || !literal && (raw.starts_with('_') || raw == "Label" || raw == "Version") {
        return;
    }
    let text = if literal { raw.clone() } else { cx.assets.catalog.tr(&raw).to_string() };
    let (text, marks) = if cx.runtime.coded.contains(&key) {
        let (t, c) = crate::codes::parse(&text);
        (t, Some(c))
    } else {
        (text, None)
    };
    font_audit::audit_item(cx.assets, it, frame, &key, swapped_id, swapped.is_some(), style.as_deref(), visual, &text);
    let Some(style) = style else { return };
    // A plain label with `text_124` 3 shows the style's first text state, colour and format codes
    // (reference shots: "Editor auswählen" help text TextInfoSmall rgb 173,216,252 = state 0;
    // credits names TextCredits blue-grey and not bold = state 0; LabelNewTimeValue blue = state 0,
    // while LabelBestTimeValue with `text_124` 2 stays white = state 2).
    let label_first_state = is_label && card.is_none() && visual == Visual::Normal && it.field("text_124").and_then(Value::as_u32) == Some(3);
    let state = if label_first_state {
        0
    } else if editable && visual == Visual::Normal {
        // `nacht-2212/hs-01`: the game mode (enum) blue, the time limit (entry) gold.
        usize::from(is_entry)
    } else {
        visual.text_state()
    };
    let mut ts = style.text.get(state).or_else(|| style.normal_text()).cloned().unwrap_or_default();
    // Only the colour changes with the state; the format codes (bold, italic, shadow) are
    // the normal state's, so a hovered button keeps its typeface.
    if !label_first_state && let Some(normal) = style.text.get(Visual::Normal.text_state()) {
        ts.format = normal.format.clone();
    }
    // A focused control that is also the chosen one keeps the selection colour (reference: the focused profile card).
    let chosen = visual == Visual::Focus
        && (cx.chosen || cx.runtime.selected.contains(&format!("{}/{}", card.unwrap_or(""), it.id.as_deref().unwrap_or(""))));
    if visual == Visual::Selected || chosen {
        ts.color = [SELECTED_TEXT[0], SELECTED_TEXT[1], SELECTED_TEXT[2], ts.color[3]];
    }
    if let Some(c) = cx.runtime.colors.get(&format!("{}/{}", card.unwrap_or(""), it.id.as_deref().unwrap_or(""))) {
        ts.color = *c;
    }
    let size = style.letters();
    let max_width = it.field("text_max_width").and_then(Value::as_f32).filter(|w| *w > 0.0);
    let align = Align::of(it);
    let anchor = text_anchor(align, [it.pos[0], it.pos[1]], c, half);
    let font = cx.assets.font_or_main(style.font.as_deref());
    // `MaxLine` (CControlText member, `text_128`; -1 = one line, squeezed to the width): long
    // texts break at spaces into at most that many lines (reference: the editor choice hint
    // breaks after "einfachen Editor." in a 1.0625 wide box with MaxLine 3).
    let max_lines = it.field("text_128").and_then(Value::as_u32).filter(|n| (1..=64).contains(n));
    let (text, marks) = match (font, max_width, max_lines) {
        (Some(f), Some(w), Some(n)) => {
            let wrapped = wrap_text(f, &text, size, ts.bold(), w, n as usize);
            let marks = marks.map(|m| marks_of(&text, &m, &wrapped));
            (wrapped, marks)
        }
        _ => (text, marks),
    };
    let (text, marks) = match (font, max_width, cx.runtime.tail.get(&key)) {
        (Some(f), Some(w), Some(n)) => last_lines(&text, &wrap_text(f, &text, size, ts.bold(), w, usize::MAX), marks, *n),
        _ => (text, marks),
    };
    let first = cx.out.len();
    draw_text(cx, font, (z - 0.001, anchor), align, &text, size, max_width, &ts, marks.as_deref());
    // A chosen card keeps its parts in the focused look (analysis of the original executable).
    let lit = matches!(visual, Visual::Focus | Visual::Pressed) || card.is_some() && (visual == Visual::Selected || chosen);
    if visual != Visual::Disabled
        && let Some((k, running)) = style.effect.as_ref().and_then(|e| e.text(lit, cx.since, cx.clock.now()))
    {
        cx.running |= running;
        apply_effect(&mut cx.out[first..], &k);
    }
}

/// The key `k` on the text drawn as `quads` (analysis of the original executable): scaled about the middle of its
/// box, the letters towards the key's colour. The shadow stays black.
fn apply_effect(quads: &mut [(f32, Quad)], k: &effect::Key) {
    let Some(b) = extent(quads) else { return };
    let mid = [(b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5];
    for (_, q) in quads {
        for (i, v) in q.rect.iter_mut().enumerate() {
            *v = mid[i % 2] + (*v - mid[i % 2]) * k.scale[i % 2];
        }
        q.skew *= k.scale[0];
        let shadow = q.color[..3] == [0.0; 3];
        q.color = if shadow { [0.0, 0.0, 0.0, q.color[3] * k.alpha] } else { k.tint(q.color) };
    }
}

/// The marks of `text` for its wrapped form: a break stands for the space it replaces, spaces at a break are gone.
fn marks_of(text: &str, marks: &[crate::codes::Mark], wrapped: &str) -> Vec<crate::codes::Mark> {
    let mut from = text.chars().zip(marks);
    let same = |c: char, w: char| c == w || w == '\n' && c == ' ';
    wrapped.chars().map(|w| from.find(|(c, _)| same(*c, w)).map(|(_, m)| *m).unwrap_or_default()).collect()
}

/// The last `n` lines of `wrapped`, and the marks of `text` that belong to them. Wrapping turns spaces into line ends
/// and may drop one of several.
fn last_lines(text: &str, wrapped: &str, marks: Option<Vec<crate::codes::Mark>>, n: usize) -> (String, Option<Vec<crate::codes::Mark>>) {
    let start = wrapped.rmatch_indices('\n').nth(n.max(1) - 1).map_or(0, |(i, _)| i + 1);
    let gone = wrapped[..start].chars().count();
    let marks = marks.map(|m| {
        let mut from = text.chars().zip(m);
        let carried = wrapped.chars().map(|w| from.find(|(c, _)| *c == w || (w == '\n' && *c == ' ')).map_or_else(Default::default, |(_, m)| m));
        carried.skip(gone).collect()
    });
    (wrapped[start..].to_string(), marks)
}

/// Breaks `text` at spaces so that each line fits `max_width` (greedy, explicit `\n` kept), at
/// most `max_lines` lines; a single word wider than the box stays on its own line (squeezed).
pub fn wrap_text(font: &Font, text: &str, size: TextSize, bold: bool, max_width: f32, max_lines: usize) -> String {
    let fits = |s: &str| text_width(font, s, size, bold, None).0 <= max_width;
    let mut lines: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            if line.is_empty() {
                line.push_str(word);
                continue;
            }
            let candidate = format!("{line} {word}");
            if fits(&candidate) {
                line = candidate;
            } else {
                lines.push(std::mem::take(&mut line));
                line.push_str(word);
            }
        }
        lines.push(line);
    }
    // Trailing empty lines (labels ending in "\n") take no room.
    while lines.len() > 1 && lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.truncate(max_lines.max(1));
    lines.join("\n")
}

/// Part of the colour chooser's half width over which the hue runs; beyond it the bar stays red up to [`HUE_END`].
pub const HUE_TRAVEL: f32 = 0.85;
const HUE_END: f32 = 0.93;

/// Colour chooser (a quad with a slider value): a hue ramp inside the box and a marker of the
/// chosen colour. The original's `CControlColorChooser` draws it in code, not in the data; measured on
/// `abgleich/orig/24-erweitert.png` (bar, black frame of the marker, its place at the end for plain red).
fn draw_hue_bar(cx: &mut Ctx, z: f32, c: [f32; 2], half: [f32; 2], v: f32) {
    let r = cx.vp.rect(c, [half[0] * HUE_END, half[1] * 0.3]);
    // One quad for each column of pixels.
    let (from, to) = (r[0].min(r[2]).round(), r[0].max(r[2]).round());
    let mut x = from;
    while x < to {
        let at = (x + 0.5 - from) / (to - from) * 2.0 - 1.0;
        let hue = (at * HUE_END / HUE_TRAVEL).clamp(-1.0, 1.0) * 0.5 + 0.5;
        cx.out.push((z, quad([x, r[1], x + 1.0, r[3]], [0.0; 4], hue_rgb(hue), None)));
        x += 1.0;
    }
    // Menu x is mirrored: hue 0 at the left end (the larger x).
    let v = v.clamp(0.0, 1.0);
    let x = c[0] + half[0] * if v == 0.0 { 0.975 } else { HUE_TRAVEL * (1.0 - 2.0 * v) };
    let marker = |k: f32| [half[1] * 0.56 * k, half[1] * 0.71 * k];
    cx.out.push((z - 0.001, quad(cx.vp.rect([x, c[1]], marker(1.0)), [0.0; 4], [0.0, 0.0, 0.0, 1.0], None)));
    cx.out.push((z - 0.002, quad(cx.vp.rect([x, c[1]], marker(0.75)), [0.0; 4], hue_rgb(v), None)));
}

/// Fully saturated colour of hue `h` (0..1).
pub fn hue_rgb(h: f32) -> [f32; 4] {
    let h = h.rem_euclid(1.0) * 6.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    [r, g, b, 1.0]
}

/// The bar over the whole box, the cursor (as high as 1.4 boxes) at the value.
/// Bar and cursor of a slider. Chunk 0700b003 names the substyles (`SliderBar2`/`SliderCursor2` in the system
/// overlay: the wedge and the small ball); the cursor cell spans the box height (reference
/// `profilwahl-start-globus.png`: ball 25x17 px at 2552x1367 inside a 0.031 high box, ball = 2/3 of its cell).
#[allow(clippy::too_many_arguments)]
fn draw_slider(cx: &mut Ctx, z: f32, c: [f32; 2], half: [f32; 2], it: &Item, st: &Style, v: f32, visual: Visual) {
    let bar_name = str_field(it, "0700b_003_0").filter(|s| !s.is_empty()).unwrap_or("SliderBar");
    let cursor_name = str_field(it, "0700b_003_1").filter(|s| !s.is_empty()).unwrap_or("SliderCursor");
    if let Some(bar) = [&st.bar_atlas, &st.atlas].into_iter().flatten().find(|a| a.icons.contains_key(bar_name)) {
        draw_icon(cx, z, c, half, bar, bar_name, visual);
    }
    if let Some(a) = &st.atlas {
        let h = half[1];
        let travel = slider_travel(half);
        let x = c[0] + travel - 2.0 * travel * v.clamp(0.0, 1.0);
        draw_icon(cx, z - 0.001, [x, c[1]], [h, h], a, cursor_name, visual);
    }
}

/// Half the distance the cursor centre moves: the ball stays inside the bar (references: the volume ball at 0 sits
/// its radius, 2/3 of the half box height, in from the bar's left end; the dialog defaults "1" at the right end).
pub fn slider_travel(half: [f32; 2]) -> f32 {
    (half[0] - half[1] * 2.0 / 3.0).max(0.0)
}

/// Of the icon drawn since quad `first` only the shape, in the colour set for `key`.
fn paint_shape(cx: &mut Ctx, first: usize, key: &str) {
    let Some(color) = cx.runtime.colors.get(key).copied() else { return };
    for (_, q) in &mut cx.out[first..] {
        (q.mask, q.mask_uv, q.texture, q.color) = (q.texture, q.uv, None, color);
    }
}

/// Atlas icon `name` stretched over the control; icons with a border are drawn as a 9-slice.
#[allow(clippy::too_many_arguments)]
fn draw_icon(cx: &mut Ctx, z: f32, c: [f32; 2], half: [f32; 2], atlas: &Atlas, name: &str, visual: Visual) {
    let Some(icon) = atlas.icons.get(name) else { return };
    // Cells of `CControlIconIndex`: [normal, focus, disabled] and the same three when selected (Bgs1 `BgCard1`:
    // 12 13 8 / 6 10 8), so a focused chosen card shows its selected-focus cell.
    let chosen = usize::from(cx.chosen && matches!(visual, Visual::Focus | Visual::Pressed | Visual::Disabled));
    let Some(cell) = icon.cell(visual.icon_state() + 3 * chosen) else { return };
    let rect = cx.vp.rect(c, half);
    let uv = atlas.cell_uv_inset(cell);
    // State index: selected (0x2000) + 2 focused + 4 disabled.
    let state = match visual {
        Visual::Disabled => 4,
        Visual::Focus | Visual::Pressed => 2,
        Visual::Normal | Visual::Selected => 0,
    } + usize::from(visual == Visual::Selected || cx.chosen);
    let texture = atlas.texture_for(state);
    let first = cx.out.len();
    if icon.border != [0.0; 2] {
        // analysis of the original executable: each axis in its own menu units, at most half the box.
        let bx = (icon.border[0] * 0.5 * cx.vp.w).min((rect[2] - rect[0]) * 0.5);
        let by = (icon.border[1] / 1.5 * cx.vp.h).min((rect[3] - rect[1]) * 0.5);
        nine_slice(cx, z, rect, uv, atlas, texture, [bx, by]);
    } else {
        let mut q = atlas_quad(rect, uv, atlas, texture);
        for (c, t) in q.color.iter_mut().zip(atlas.tint_for(state)) {
            *c *= t;
        }
        // A disabled icon without a picture of its own (no disabled texture, same cell as normal) is drawn darker:
        // MediaTracker reference 11 shows such buttons at 102/191 of their normal brightness.
        let own = atlas.states.get(4).copied().flatten().is_some() || icon.cell(2 + 3 * chosen) != icon.cell(3 * chosen);
        if visual == Visual::Disabled && !own {
            for k in 0..3 {
                q.color[k] *= DISABLED_DIM;
            }
        }
        cx.out.push((z, q));
    }
    if atlas.shading == Shading::BackgroundLayer {
        cx.blurred.push((first..cx.out.len(), cx.dialog));
    }
}

/// Turned over the vertical line at half of `sum`.
fn mirror(q: &mut Quad, sum: f32) {
    (q.rect[0], q.rect[2]) = (sum - q.rect[2], sum - q.rect[0]);
    q.uv.swap(0, 2);
}

const DISABLED_DIM: f32 = 102.0 / 191.0;

fn atlas_quad(rect: [f32; 4], uv: [f32; 4], atlas: &Atlas, texture: Option<usize>) -> Quad {
    // `BackgroundLayerBlur`: see `blur_first`. Every other atlas is texture x colour.
    let mut q = quad(rect, uv, [1.0; 4], texture);
    if atlas.shading == Shading::BackgroundLayer {
        q.blend = Blend::Blur;
    }
    q
}

/// Atlas cell drawn as a 9-slice: the four quadrants of the cell become the corners (`bx` x `by`
/// pixels), the centre lines stretch. An axis without a border shows the whole cell (`BgPlayerCard`, `BgButton`: their
/// split of the picture, the icon's fields before the border, is 0 there and 100 % where a border is).
fn nine_slice(cx: &mut Ctx, z: f32, r: [f32; 4], uv: [f32; 4], atlas: &Atlas, texture: Option<usize>, [bx, by]: [f32; 2]) {
    let cuts = |r0: f32, r1: f32, t0: f32, t1: f32, b: f32| {
        let mid = [t0, t1].map(|t| if b > 0.0 { (t0 + t1) * 0.5 } else { t });
        ([r0, r0 + b, r1 - b, r1], [t0, mid[0], mid[1], t1])
    };
    let (xs, us) = cuts(r[0], r[2], uv[0], uv[2], bx);
    let (ys, vs) = cuts(r[1], r[3], uv[1], uv[3], by);
    for j in 0..3 {
        for i in 0..3 {
            if xs[i + 1] <= xs[i] || ys[j + 1] <= ys[j] {
                continue;
            }
            let q = atlas_quad([xs[i], ys[j], xs[i + 1], ys[j + 1]], [us[i], vs[j], us[i + 1], vs[j + 1]], atlas, texture);
            cx.out.push((z, q));
        }
    }
}

/// Menu x units per font unit (analysis of the original executable): letters are measured against `FontHeight` and
/// stretch with the window like the controls; bold ones are wider (analysis of the original executable).
fn glyph_scale_x(font: &Font, size: TextSize, bold: bool) -> f32 {
    // `cell_scale` is measured against `FontAscent`.
    let per_height = font.metrics.cell_scale * font.metrics.ascent_ratio / FONT_LINE;
    size.height * size.width * if bold { BOLD_WIDTH } else { 1.0 } * per_height
}

const BOLD_WIDTH: f32 = 1.3;

/// Letter width of a line that is not part of a menu page: the letters keep the shape they have on the font's pages.
fn page_letters(font: &Font, vp: Viewport, height: f32) -> TextSize {
    TextSize { height, width: font.aspect * (vp.h / 1.5) / (vp.w / 2.0) / font.metrics.ascent_ratio }
}

/// Colour of the chosen entry's text (difficulty, vehicle, skin). Not in the text styles; the
/// original colours it in code. Sampled from the reference shots (22, 157, 247).
const SELECTED_TEXT: [f32; 3] = [0.086, 0.616, 0.969];


/// Width of `text` in menu x units and the x scale used. A text wider than `max_width` (the
/// control's text width = its box width, `FitTextSize`) is squeezed horizontally.
pub fn text_width(font: &Font, text: &str, size: TextSize, bold: bool, max_width: Option<f32>) -> (f32, f32) {
    let mut sx = glyph_scale_x(font, size, bold);
    let units = font.measure(text);
    if let Some(m) = max_width
        && units * sx > m
    {
        sx = m / units;
    }
    (units * sx, sx)
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    cx: &mut Ctx,
    font: Option<&Font>,
    (z, anchor): (f32, [f32; 2]),
    align: Align,
    text: &str,
    size: TextSize,
    max_width: Option<f32>,
    ts: &TextState,
    marks: Option<&[crate::codes::Mark]>,
) {
    let Some(font) = font else { return };
    if text.contains('\n') {
        let lines: Vec<&str> = text.split('\n').collect();
        // One text size per line: credits names on the reference shot are 20.3 px apart at
        // 607 px height, TextCredits 0.05 gives 20.2 px.
        let lh = size.height;
        let span = lh * (lines.len() - 1) as f32;
        let top = anchor[1] + match align.v {
            1 => span * 0.5,
            2 => span,
            _ => 0.0,
        };
        let mut at = 0;
        for (k, l) in lines.iter().enumerate() {
            draw_text(cx, Some(font), (z, [anchor[0], top - k as f32 * lh]), align, l, size, max_width, ts, marks.and_then(|m| m.get(at..)));
            at += l.chars().count() + 1;
        }
        return;
    }
    let s = size.height * font.metrics.cell_scale / FONT_LINE;
    let (width, sx) = text_width(font, text, size, ts.bold(), max_width);
    let x0 = text_start(align.h, anchor[0], width);
    let base_y = baseline(align.v, anchor[1], size.height, &font.metrics);
    let shade = shadow_color(ts.color);
    let mut x = x0;
    for (k, ch) in text.chars().enumerate() {
        let m = marks.and_then(|m| m.get(k)).copied().unwrap_or_default();
        let color = m.color.map_or(ts.color, |c| {
            let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
            [r, g, b, ts.color[3]]
        });
        let Some(g) = font.glyphs.get(&(ch as u32)) else { continue };
        if let Some(tex) = font.pages.get(g.page).copied().flatten() {
            let y_bottom = base_y + (g.yoff + font.metrics.cell_shift * FONT_LINE) * s;
            let (left, width) = (x - g.xoff * sx, g.width * sx);
            let mut copy = |[dx, dy]: [f32; 2], wider: f32, color: [f32; 4]| {
                let more = width * (wider - 1.0) * 0.5;
                let r0 = cx.vp.px(left + dx + more, y_bottom + dy + g.height * s);
                let r1 = cx.vp.px(left + dx - width - more, y_bottom + dy);
                let mut q = quad([r0[0], r0[1], r1[0], r1[1]], [g.uv[0], 1.0 - g.uv[1], g.uv[2], 1.0 - g.uv[3]], color, Some(tex));
                q.skew = if ts.italic() || m.italic { ITALIC * size.height * cx.vp.w * 0.5 } else { 0.0 };
                cx.out.push((z, q));
            };
            let shadow = ts.shadow() || m.shadow;
            if ts.bold() || m.bold {
                let [ox, low, high] = [BOLD_X * size.height * size.width, -BOLD_LOW * size.height, 2.0 * BOLD_LOW * size.height];
                copy([ox, low], BOLD_COPY, color);
                copy([-ox, low], BOLD_COPY, if shadow { shade } else { color });
                copy([0.0, high], BOLD_COPY, color);
            } else {
                if shadow {
                    copy([-SHADOW * size.height; 2], 1.0, shade);
                }
                copy([0.0; 2], 1.0, color);
            }
        }
        x -= g.advance * sx;
    }
}

// Letters of analysis of the original executable in text sizes. A bold letter is three copies, each a little wider;
// with a shadow the second one takes its colour.
const BOLD_X: f32 = 0.015_155_4;
const BOLD_LOW: f32 = 0.008_75;
const BOLD_COPY: f32 = 1.075;
const SHADOW: f32 = 1.0 / 30.0;
/// The top edge of a letter against its bottom edge.
const ITALIC: f32 = 0.2;

/// Black behind a light text, white behind a dark one (`CreateVisual`).
fn shadow_color(text: [f32; 4]) -> [f32; 4] {
    let v = if text[..3].iter().any(|c| *c >= 0.5) { 0.0 } else { 1.0 };
    [v, v, v, text[3]]
}

/// A name tag over an opponent in the race (analysis of the original executable).
#[derive(Clone, Debug, PartialEq)]
pub struct NameTag {
    /// Window pixel of the car position lifted by 1 m.
    pub anchor: [f32; 2],
    /// 0..1: fades out between 200 and 250 m from the camera.
    pub alpha: f32,
    /// World-up part of the camera's up vector: the box rises over the car by it, so it sinks as the camera looks down.
    pub up: f32,
    pub text: String,
    /// The player's avatar, left of the name.
    pub icon: Option<usize>,
}

/// Distance fade of a name tag (`PlayerInfosUpdate`): full up to 200 m, gone beyond 250 m.
pub fn name_tag_alpha(distance: f32) -> f32 {
    if distance > 250.0 {
        0.0
    } else if distance <= 200.0 {
        1.0
    } else {
        1.0 - (distance - 200.0) / 50.0
    }
}

// `PlayerInfosUpdate` lays the tags out in an overlay spanning [-1, 1] vertically (one unit = half the window height),
// sized by `PlayerInfoDisplaySize` (system config default 3, analysis of the original executable) and the environment
// manager's defaults (analysis of the original executable).
const TAG_DISPLAY_SIZE: f32 = 3.0;
const TAG_TEXT: f32 = 0.015 * TAG_DISPLAY_SIZE;
const TAG_BOX: f32 = 0.02 * TAG_DISPLAY_SIZE;
const TAG_ALTITUDE: f32 = 0.15;
const TAG_CLIP_RATIO: f32 = 10.0;
const TAG_LINE_WIDTH: f32 = 0.0025 * TAG_DISPLAY_SIZE;
// Measured on the reference capture (box 46 x 241 px, text 19 x 217 px at 1362 px window height): the letters are
// 1.25 times as wide as the menu font at the same height, and the box reaches 0.0225 units past them on each side.
// Gap: the font format behind both (analysis of the original executable in `PlayerInfosUpdate`) is not traced.
const TAG_TEXT_STRETCH: f32 = 1.25;
const TAG_PAD: f32 = 0.0225;
// The overlay spans [-1, 1] horizontally as well, so the avatar keeps its size against the window width: `TAG_TEXT` of
// half the width, 4/3 of that of half the height, and a tenth of its width to the name.
const TAG_ICON_GAP: f32 = 0.1;

/// Quads of the name tags (drawn under the HUD): `BgRacePlayerName` of `BgsPlayerCard` as the box, the avatar and the
/// white name in it, `BgRacePlayerLine` from the box down to the car.
pub fn draw_name_tags(assets: &Assets, tags: &[NameTag], w: u32, h: u32) -> Vec<Quad> {
    let runtime = Runtime::default();
    let visuals = HashMap::new();
    let mut cx = Ctx::new(Viewport::new(w, h), assets, &runtime, &visuals);
    let atlas = assets.styles.get("BgsPlayerCard").and_then(|s| s.atlas.clone());
    let font = assets.font.as_ref();
    let u = cx.vp.h * 0.5;
    let half_w = cx.vp.w * 0.5;
    let to_menu_x = |px: f32| px / half_w;
    for (k, t) in tags.iter().enumerate() {
        if t.alpha <= 0.0 {
            continue;
        }
        // Later tags in front, all of them behind the HUD.
        let z = 1e6 - k as f32;
        let first = cx.out.len();
        let mut size = TextSize { height: TAG_TEXT * u / (cx.vp.h / 1.5), width: 1.0 };
        if let Some(f) = font {
            size.width = page_letters(f, cx.vp, size.height).width * TAG_TEXT_STRETCH;
        }
        let text_w = font.map_or(0.0, |f| text_width(f, &t.text, size, false, Some(to_menu_x(TAG_CLIP_RATIO * TAG_TEXT * u))).0 * cx.vp.w * 0.5);
        let border = atlas.as_ref().and_then(|a| a.icons.get("BgRacePlayerName")).map_or(0.0, |i| i.border[0]);
        let icon = t.icon.map(|tex| (tex, TAG_TEXT * half_w, TAG_TEXT * 4.0 / 3.0 * u));
        let icon_w = icon.map_or(0.0, |(_, iw, _)| iw * if t.text.is_empty() { 1.0 } else { 1.0 + TAG_ICON_GAP });
        let (bw, bh) = (icon_w + text_w + 2.0 * TAG_PAD * u, (TAG_BOX + border) * u);
        // The offset leads to the lower edge of the box.
        let bottom = t.anchor[1] - TAG_ALTITUDE * t.up * u;
        let rect = [t.anchor[0] - bw * 0.5, bottom - bh, t.anchor[0] + bw * 0.5, bottom];
        let cy = bottom - bh * 0.5;
        if let Some(a) = atlas.as_ref() {
            if let Some(cell) = a.icons.get("BgRacePlayerName").and_then(|i| i.cell(0)) {
                nine_slice(&mut cx, z, rect, a.cell_uv_inset(cell), a, a.texture_for(0), [(border * u).min(bw * 0.5).min(bh * 0.5); 2]);
            }
            if let Some(cell) = a.icons.get("BgRacePlayerLine").and_then(|i| i.cell(0))
                && t.anchor[1] > rect[3]
            {
                let lw = TAG_LINE_WIDTH * u * 0.5;
                let line = [t.anchor[0] - lw, rect[3], t.anchor[0] + lw, t.anchor[1]];
                cx.out.push((z, atlas_quad(line, a.cell_uv_inset(cell), a, a.texture_for(0))));
            }
        }
        let mut text_x = t.anchor[0];
        if let Some((tex, iw, ih)) = icon {
            let x = rect[0] + border * half_w;
            cx.out.push((z, quad([x, cy - ih * 0.5, x + iw, cy + ih * 0.5], [0.0, 0.0, 1.0, 1.0], [1.0; 4], Some(tex))));
            text_x = (x + icon_w + rect[2] - border * half_w) * 0.5;
        }
        let ts = TextState { flags: 0, color: [1.0; 4], format: String::new() };
        let anchor = cx.vp.menu(text_x, cy);
        draw_text(&mut cx, font, (z, anchor), Align { h: 1, v: 1 }, &t.text, size, Some(to_menu_x(TAG_CLIP_RATIO * TAG_TEXT * u)), &ts, None);
        for (_, q) in &mut cx.out[first..] {
            q.color[3] *= t.alpha;
        }
    }
    cx.out.into_iter().map(|(_, q)| q).collect()
}

/// Quads of one line of plain `text` in the main menu font for a `w` x `h` window: `anchor` in pixels, `size_px` the
/// text size in pixels (the glyph cell is `cell_scale` times it), placed by `align`. Codes are not interpreted.
pub fn text_quads(assets: &Assets, w: u32, h: u32, text: &str, anchor: [f32; 2], size_px: f32, align: Align, color: [f32; 4]) -> Vec<Quad> {
    let runtime = Runtime::default();
    let visuals = HashMap::new();
    let mut cx = Ctx::new(Viewport::new(w, h), assets, &runtime, &visuals);
    let Some(font) = assets.font.as_ref() else { return Vec::new() };
    let size = page_letters(font, cx.vp, size_px / (cx.vp.h / 1.5));
    let anchor = cx.vp.menu(anchor[0], anchor[1]);
    let ts = TextState { flags: 0, color, format: String::new() };
    draw_text(&mut cx, Some(font), (0.0, anchor), align, text, size, None, &ts, None);
    cx.out.into_iter().map(|(_, q)| q).collect()
}

/// [`text_quads`] for a line with format codes ([`crate::codes`]), squeezed where it is wider than `most` pixels.
#[allow(clippy::too_many_arguments)]
pub fn coded_quads(assets: &Assets, w: u32, h: u32, text: &str, anchor: [f32; 2], size_px: f32, align: Align, color: [f32; 4], most: f32) -> Vec<Quad> {
    let (text, marks) = crate::codes::parse(text);
    let runtime = Runtime::default();
    let visuals = HashMap::new();
    let mut cx = Ctx::new(Viewport::new(w, h), assets, &runtime, &visuals);
    let Some(font) = assets.font.as_ref() else { return Vec::new() };
    let size = page_letters(font, cx.vp, size_px / (cx.vp.h / 1.5));
    let anchor = cx.vp.menu(anchor[0], anchor[1]);
    let ts = TextState { flags: 0, color, format: String::new() };
    let most = most.max(1.0) * 2.0 / cx.vp.w;
    draw_text(&mut cx, Some(font), (0.0, anchor), align, &text, size, Some(most), &ts, Some(&marks));
    cx.out.into_iter().map(|(_, q)| q).collect()
}

/// Width in pixels of `text` drawn by [`coded_quads`] with room enough.
pub fn coded_width_px(assets: &Assets, w: u32, h: u32, text: &str, size_px: f32) -> f32 {
    text_width_px(assets, w, h, &crate::codes::parse(text).0, size_px)
}

/// Width in pixels of `text` drawn by [`text_quads`].
pub fn text_width_px(assets: &Assets, w: u32, h: u32, text: &str, size_px: f32) -> f32 {
    let vp = Viewport::new(w, h);
    assets.font.as_ref().map_or(0.0, |f| text_width(f, text, page_letters(f, vp, size_px / (vp.h / 1.5)), false, None).0 * vp.w * 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_without_font_path_uses_main_font() {
        let font = Font { glyphs: HashMap::new(), pages: Vec::new(), aspect: 1.0, metrics: M };
        let assets = Assets {
            font: Some(font),
            fonts: HashMap::new(),
            styles: StyleSheet::default(),
            inline_styles: HashMap::new(),
            background: None,
            background_tint: [1.0; 4],
            catalog: Catalog::default(),
        };
        assert!(assets.font_of(None).is_none());
        assert!(assets.font_or_main(None).is_some());
        assert!(assets.font_or_main(Some("other\\missing.font.gbx")).is_some());
    }

    #[test]
    fn an_effect_scales_the_text_about_its_middle_and_leaves_the_shadow_black() {
        let q = |r: [f32; 4], c: [f32; 4]| (0.0, quad(r, [0.0; 4], c, None));
        let mut quads = [q([10.0, 10.0, 20.0, 30.0], [1.0; 4]), q([20.0, 10.0, 30.0, 30.0], [0.0, 0.0, 0.0, 0.8])];
        let k = effect::Key { time: 0.0, scale: [1.5, 1.1], alpha: 0.5, weight: 1.0, color: [0.0, 0.5, 1.0] };
        apply_effect(&mut quads, &k);
        assert_eq!(quads[0].1.rect.map(|v| v.round()), [5.0, 9.0, 20.0, 31.0]);
        assert_eq!(quads[1].1.rect.map(|v| v.round()), [20.0, 9.0, 35.0, 31.0]);
        assert_eq!((quads[0].1.color, quads[1].1.color), ([0.0, 0.5, 1.0, 0.5], [0.0, 0.0, 0.0, 0.4]));
    }

    #[test]
    fn shifted_quads_take_their_clip_along() {
        let mut q = quad([1.0, 2.0, 3.0, 4.0], [0.0; 4], [1.0; 4], None);
        q.clip = Some([0.0, 0.0, 5.0, 5.0]);
        let mut quads = [(0.0, q)];
        shift_quads(&mut quads, [10.0, -20.0]);
        assert_eq!((quads[0].1.rect, quads[0].1.clip), ([11.0, -18.0, 13.0, -16.0], Some([10.0, -20.0, 15.0, -15.0])));
        clip_quads(&mut quads, [12.0, -30.0, 20.0, -17.0]);
        assert_eq!(quads[0].1.clip, Some([12.0, -20.0, 15.0, -17.0]));
    }

    #[test]
    fn a_wrapped_text_keeps_its_colours() {
        let (text, marks) = crate::codes::parse("$f00aa $0f0bb  $00fcc dd");
        let colour = |w: &str| w.chars().zip(marks_of(&text, &marks, w)).filter(|(c, _)| c.is_alphabetic()).map(|(c, m)| (c, m.color.unwrap())).collect::<Vec<_>>();
        let (r, g, b) = ([255, 0, 0], [0, 255, 0], [0, 0, 255]);
        assert_eq!(colour("aa\nbb\ncc dd"), [('a', r), ('a', r), ('b', g), ('b', g), ('c', b), ('c', b), ('d', b), ('d', b)]);
        assert_eq!(colour("aa bb"), [('a', r), ('a', r), ('b', g), ('b', g)]);
    }

    #[test]
    fn the_last_lines_keep_their_marks() {
        let (text, marks) = crate::codes::parse("$f00ab\n$0f0cd\n$00fe");
        let (text, marks) = last_lines(&text, &text, Some(marks), 2);
        assert_eq!((text.as_str(), marks.unwrap()[0].color), ("cd\ne", Some([0, 255, 0])));
        assert_eq!(last_lines("a\nb", "a\nb", None, 5).0, "a\nb");
        let (text, marks) = crate::codes::parse("aa  $f00b");
        let (text, marks) = last_lines(&text, "aa\nb", Some(marks), 1);
        assert_eq!((text.as_str(), marks.unwrap()[0].color), ("b", Some([255, 0, 0])), "a space was dropped");
    }

    #[test]
    fn wrap_breaks_at_spaces_up_to_max_lines() {
        let g = Glyph { uv: [0.0; 4], width: 100.0, xoff: 0.0, advance: 100.0, yoff: 0.0, height: 100.0, page: 0 };
        let glyphs: HashMap<u32, Glyph> = [('a' as u32, g), (' ' as u32, g)].into_iter().collect();
        let font = Font { glyphs, pages: Vec::new(), aspect: 1.0, metrics: M };
        let size = TextSize { height: 0.04, width: 0.8 };
        let w = text_width(&font, "aa aa", size, false, None).0;
        assert_eq!(wrap_text(&font, "aa aa aa aa", size, false, w, 3), "aa aa\naa aa");
        assert_eq!(wrap_text(&font, "aa aa aa aa aa", size, false, w * 0.5, 2), "aa\naa");
        assert_eq!(wrap_text(&font, "aa\n", size, false, w, 3), "aa");
    }

    #[test]
    fn letters_are_as_wide_as_in_the_original() {
        // "Gold-Medaille" of the opponent window: 11456 units of `United`, 209 px in a 2553 px wide window (29.12.2026).
        let g = Glyph { uv: [0.0; 4], width: 0.0, xoff: 0.0, advance: 11456.0, yoff: 0.0, height: 0.0, page: 0 };
        let font = Font { glyphs: [('x' as u32, g)].into_iter().collect(), pages: Vec::new(), aspect: 0.75, metrics: FontMetrics::default() };
        let style = Style { text_size: Some(0.04), text_width: Some(1.0), ..Style::default() };
        let px = |bold| text_width(&font, "x", style.letters(), bold, None).0 * 2553.0 / 2.0;
        assert!((px(false) - 209.0).abs() < 2.0, "{}", px(false));
        assert!((px(true) / px(false) - 1.3).abs() < 1e-5);
        let own = Style { font: Some("Interface/Media/Font/Led.Font.Gbx".into()), ..style.clone() };
        assert_eq!((own.letters().width, style.letters().width), (1.0, 0.8));
        let resource = Style { font: Some("resource:5".into()), ..style };
        assert_eq!(resource.letters().width, 0.8);
    }

    #[test]
    fn an_axis_without_a_border_shows_the_whole_cell() {
        let atlas = Atlas {
            name: String::new(),
            texture: None,
            columns: 1,
            rows: 1,
            uv0: [0.0; 2],
            uv1: [1.0; 2],
            icons: HashMap::new(),
            order: Vec::new(),
            shading: Shading::Plain,
            texel: [0.0; 2],
            states: Vec::new(),
            tints: Vec::new(),
        };
        let assets = Assets {
            font: None,
            fonts: HashMap::new(),
            styles: StyleSheet::default(),
            inline_styles: HashMap::new(),
            background: None,
            background_tint: [1.0; 4],
            catalog: Catalog::default(),
        };
        let (runtime, visuals) = (Runtime::default(), HashMap::new());
        let quads = |border: [f32; 2]| {
            let mut cx = Ctx::new(Viewport::new(100, 100), &assets, &runtime, &visuals);
            nine_slice(&mut cx, 0.0, [0.0, 0.0, 100.0, 20.0], [0.0, 0.0, 1.0, 1.0], &atlas, None, border);
            cx.out.into_iter().map(|(_, q)| (q.rect, q.uv)).collect::<Vec<_>>()
        };
        let card = quads([30.0, 0.0]);
        assert_eq!(card.len(), 3);
        assert_eq!(card[0], ([0.0, 0.0, 30.0, 20.0], [0.0, 0.0, 0.5, 1.0]));
        assert_eq!(card[1], ([30.0, 0.0, 70.0, 20.0], [0.5, 0.0, 0.5, 1.0]));
        assert_eq!(quads([30.0, 5.0]).len(), 9);
    }

    #[test]
    fn the_shadow_stands_out_from_the_text() {
        assert_eq!(shadow_color([0.2, 0.5, 0.1, 0.7]), [0.0, 0.0, 0.0, 0.7]);
        assert_eq!(shadow_color([0.2, 0.2, 0.1, 1.0]), [1.0; 4]);
    }

    #[test]
    fn context_prefix_is_not_shown() {
        let mut c = Catalog::default();
        c.0.insert("|Inputs|Keys".into(), "|Inputs|Tasten".into());
        assert_eq!(c.tr("|Inputs|Keys"), "Tasten");
        assert_eq!(c.tr("Plain"), "Plain");
    }

    const M: FontMetrics = FontMetrics { ascent_ratio: 0.75, capital: [-0.2, 0.66], cell_scale: 1.0, cell_shift: 1.0 / 12.0 };

    #[test]
    fn anchors_follow_align_codes() {
        let (o, c, h) = ([0.0, 0.0], [0.5, 0.1], [0.2, 0.05]);
        // Mirrored x: the left edge is centre + half.
        assert_eq!(text_anchor(Align { h: 0, v: 0 }, o, c, h), [0.7, 0.15]);
        assert_eq!(text_anchor(Align { h: 1, v: 1 }, o, c, h), [0.5, 0.1]);
        assert_eq!(text_anchor(Align { h: 2, v: 2 }, o, c, h), [0.3, 0.05]);
        assert_eq!(text_anchor(Align { h: 3, v: 3 }, [0.25, -0.5], c, h), [0.25, -0.5]);
        assert_eq!(text_start(0, 0.7, 0.2), 0.7);
        assert!((text_start(1, 0.5, 0.2) - 0.6).abs() < 1e-6);
        assert!((text_start(2, 0.3, 0.2) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn vertical_rules() {
        // "Willkommen!" (TextTitle1 0.06, valign 1, anchor 0.7109): baseline measured at 56 px of
        // 1367 on the reference shot, i.e. 0.6885.
        let b = baseline(1, 0.7109, 0.06, &M);
        assert!((b - 0.6885).abs() < 0.0005, "{b}");
        assert!((baseline(4, 0.5, 0.1, &M) - (0.5 - 0.023)).abs() < 1e-6);
        assert!((baseline(0, 0.5, 0.2, &M) - 0.35).abs() < 1e-6);
        assert!((baseline(2, 0.5, 0.2, &M) - 0.55).abs() < 1e-6);
    }

    #[test]
    fn viewport_stretches_each_axis() {
        let vp = Viewport::new(1920, 1080);
        assert_eq!(vp.px(1.0, 0.75), [0.0, 0.0]);
        assert_eq!(vp.px(-1.0, -0.75), [1920.0, 1080.0]);
        let m = vp.menu(480.0, 270.0);
        assert!((m[0] - 0.5).abs() < 1e-6 && (m[1] - 0.375).abs() < 1e-6);
    }

    #[test]
    fn font_lookup_table_maps_aliases_but_skips_missing_box() {
        let g0 = Glyph { uv: [0.0; 4], width: 1.0, xoff: 0.0, advance: 1.0, yoff: 0.0, height: 1.0, page: 0 };
        let ga = Glyph { uv: [0.1; 4], width: 2.0, xoff: 0.0, advance: 2.0, yoff: 0.0, height: 1.0, page: 0 };
        let letters = vec![g0, ga];
        let mut glyphs = HashMap::new();
        glyphs.insert('A' as u32, ga);
        let mut ranges = Vec::new();
        for w in [0x60u32, 0x62u32, 0u32, 0u32] {
            ranges.extend_from_slice(&w.to_le_bytes());
        }
        // 0x60 -> 0 (missing box, ignored), 0x61 ('a') -> 1 ('A'), 0x62 -> 0 (ignored).
        let mut table = Vec::new();
        for idx in [0u16, 1u16, 0u16] {
            table.extend_from_slice(&idx.to_le_bytes());
        }
        let node = crate::archive::Node {
            index: 0,
            class: classes::CPLUG_FONT_BITMAP,
            fields: vec![("font_colors", Value::Bytes(ranges)), ("0904e_004_1", Value::Bytes(table))],
            chunks: Vec::new(),
        };
        add_glyph_aliases(&node, &letters, &mut glyphs);
        assert!(glyphs.contains_key(&('a' as u32)));
        assert!(!glyphs.contains_key(&('b' as u32)));
    }
}
