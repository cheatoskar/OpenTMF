//! Control styles (`CControlStyle`), their icon atlases (`CFuncEnum` + `CControlIconIndex`) and
//! the style sheet that names them (`CControlStyleSheet` -> `CMwRefBuffer` of styles).
//!
//! Atlas cells are numbered row by row from the bottom of the image (texture v points up), see
//! NOTIZEN.md.

use std::collections::HashMap;
use std::sync::Arc;

use crate::archive::{Archive, Library, Node, Value};
use crate::classes;
use crate::effect::Master;
use crate::model::{self, NodeRef};
use crate::texture::Textures;

/// `STextSettings_ColorAndChars`: flags, colour and the format codes applied to the text.
#[derive(Debug, Clone, Default)]
pub struct TextState {
    pub flags: u32,
    pub color: [f32; 4],
    /// Format codes such as `$o$i$s` (bold, italic, shadow).
    pub format: String,
}

impl TextState {
    pub fn bold(&self) -> bool {
        has_code(&self.format, 'o')
    }
    pub fn italic(&self) -> bool {
        has_code(&self.format, 'i')
    }
    pub fn shadow(&self) -> bool {
        has_code(&self.format, 's')
    }
}

fn has_code(f: &str, c: char) -> bool {
    let mut it = f.chars();
    while let Some(x) = it.next() {
        if x == '$' && it.next().is_some_and(|y| y.eq_ignore_ascii_case(&c)) {
            return true;
        }
    }
    false
}

/// One named icon of an atlas: a cell per control state (`u32::MAX` = none) and the 9-slice
/// border (x, y) in menu units.
#[derive(Debug, Clone)]
pub struct Icon {
    pub cells: [u32; 6],
    pub border: [f32; 2],
}

impl Icon {
    /// Cell for `state` (0 = normal), falling back to the normal cell.
    pub fn cell(&self, state: usize) -> Option<u32> {
        [self.cells[state.min(5)], self.cells[0]].into_iter().find(|c| *c != u32::MAX)
    }
}

/// How the original shades an atlas quad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shading {
    /// Texture times colour, alpha blended.
    Plain,
    /// `BackgroundLayerBlur`: material model of the window backgrounds (Bgs1).
    BackgroundLayer,
}

/// `CFuncEnum` used as an icon atlas.
#[derive(Debug, Clone)]
pub struct Atlas {
    pub name: String,
    pub texture: Option<usize>,
    pub columns: u32,
    pub rows: u32,
    pub uv0: [f32; 2],
    pub uv1: [f32; 2],
    pub icons: HashMap<String, Icon>,
    /// Icon names in index order (`CControlEnum` values index this list).
    pub order: Vec<String>,
    pub shading: Shading,
    /// Size of one texel in uv (1/width, 1/height); cell rects are inset by half of it so linear
    /// filtering does not pull in the neighbouring cell.
    pub texel: [f32; 2],
    /// Texture per control state when the enum lists one surface per state (the painter's system
    /// buttons: Off, On, FocusedOff, FocusedOn, Off, Off), indexed by state flags:
    /// selected + 2 focused + 4 disabled. Empty when every state uses [`Atlas::texture`].
    pub states: Vec<Option<usize>>,
    /// Colour per control state when the states' shaders share one texture and differ only in their colour
    /// (`TrackerIcons`, `TrackerIconsFocused`, `TrackerIconsGrayed`). Empty otherwise.
    pub tints: Vec<[f32; 3]>,
}

impl Atlas {
    /// uv rect (u0, v0, u1, v1; v down as in the image) of `cell`.
    pub fn cell_uv(&self, cell: u32) -> [f32; 4] {
        let (cw, ch) = (1.0 / self.columns.max(1) as f32, 1.0 / self.rows.max(1) as f32);
        let col = cell % self.columns.max(1);
        let row_from_bottom = cell / self.columns.max(1);
        let u0 = col as f32 * cw;
        let v0 = 1.0 - (row_from_bottom + 1) as f32 * ch;
        [u0, v0, u0 + cw, v0 + ch]
    }

    /// [`Self::cell_uv`] inset by half a texel on every side.
    pub fn cell_uv_inset(&self, cell: u32) -> [f32; 4] {
        let [u0, v0, u1, v1] = self.cell_uv(cell);
        let (hu, hv) = (self.texel[0] * 0.5, self.texel[1] * 0.5);
        [u0 + hu, v0 + hv, u1 - hu, v1 - hv]
    }

    /// Texture for the state index (see [`Atlas::states`]); a missing state falls back as in the
    /// original: 5 to 1, 4 to 0, 3 to 1, 2 to 0, 1 to 0.
    pub fn texture_for(&self, state: usize) -> Option<usize> {
        if self.states.is_empty() {
            return self.texture;
        }
        let mut s = state.min(5);
        loop {
            if let Some(t) = self.states.get(s).copied().flatten() {
                return Some(t);
            }
            s = match s {
                5 | 3 => 1,
                4 | 2 | 1 => 0,
                _ => return self.texture,
            };
        }
    }

    /// Colour of the state index (see [`Atlas::tints`]).
    pub fn tint_for(&self, state: usize) -> [f32; 3] {
        self.tints.get(state).or(self.tints.first()).copied().unwrap_or([1.0; 3])
    }
}

#[derive(Debug, Clone, Default)]
pub struct Style {
    pub name: String,
    pub text_size: Option<f32>,
    pub text_width: Option<f32>,
    /// Text settings per state; index 2 is the normal state (checked on the reference shots).
    pub text: Vec<TextState>,
    pub atlas: Option<Arc<Atlas>>,
    /// Slider styles: the atlas of the bar (`SliderBar`); the cursor is in [`Style::atlas`].
    pub bar_atlas: Option<Arc<Atlas>>,
    /// Font file of the style (`Interface\Media\Font\Led.Font.Gbx`); `None` = the menu font.
    pub font: Option<String>,
    /// Effects of the style's texts and quads.
    pub effect: Option<Arc<Master>>,
}

impl Style {
    pub fn normal_text(&self) -> Option<&TextState> {
        self.text.get(2).or_else(|| self.text.first())
    }

    pub fn letters(&self) -> TextSize {
        let own = self.font.as_deref().is_some_and(|f| !f.starts_with("resource:"));
        let width = self.text_width.unwrap_or(1.0) * if own { 1.0 } else { MASTER_TEXT_WIDTH };
        TextSize { height: self.text_size.unwrap_or(0.04), width }
    }
}

/// Height of a text in menu units and the width of its letters relative to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextSize {
    pub height: f32,
    pub width: f32,
}

/// `text_width` of `Menu\Media\ControlStyle\United\MasterStyle.ControlStyle.Gbx`: a style without a font file of its own takes
/// the master's font and multiplies its sizes by the master's (analysis of the original executable; the
/// master's `text_size` is 1).
const MASTER_TEXT_WIDTH: f32 = 0.8;

#[derive(Default)]
pub struct StyleSheet {
    pub styles: HashMap<String, Arc<Style>>,
}

impl StyleSheet {
    /// Loads the style sheet of the menus: the `CControlStyleSheet` in `Menu\` (found by class),
    /// whose second node is the `CMwRefBuffer` listing every style.
    pub fn load(lib: &mut Library, tex: &mut Textures) -> StyleSheet {
        let mut sheet = StyleSheet::default();
        let paths: Vec<String> = lib
            .packs
            .list()
            .iter()
            .filter(|e| e.class_id == classes::CCONTROL_STYLE_SHEET && e.path.to_ascii_lowercase().starts_with("menu\\"))
            .map(|e| e.path.to_string())
            .collect();
        for p in paths {
            let Ok(a) = lib.load(&p) else { continue };
            let Some(root) = a.root() else { continue };
            for k in ["07027_002_0", "07027_003_0"] {
                let Some(idx) = root.node(k) else { continue };
                let Some(r) = model::resolve(lib, &a, idx) else { continue };
                sheet.add_node(lib, tex, &r);
            }
        }
        sheet
    }

    fn add_node(&mut self, lib: &mut Library, tex: &mut Textures, r: &NodeRef) {
        let Some(n) = r.node() else { return };
        if n.class == classes::CCONTROL_STYLE {
            let st = load_style(lib, tex, r);
            if !st.name.is_empty() {
                self.styles.insert(st.name.clone(), Arc::new(st));
            }
            return;
        }
        let items: Vec<u32> = n
            .fields
            .iter()
            .filter_map(|(_, v)| v.as_list())
            .flatten()
            .filter_map(Value::as_node)
            .collect();
        for i in items {
            if let Some(c) = model::resolve(lib, &r.archive, i) {
                self.add_node(lib, tex, &c);
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<&Arc<Style>> {
        self.styles.get(name)
    }
}

/// Reads one `CControlStyle` node.
pub fn load_style(lib: &mut Library, tex: &mut Textures, r: &NodeRef) -> Style {
    let mut st = Style::default();
    let Some(n) = r.node() else { return st };
    st.name = n.str("style_name").unwrap_or_default().to_string();
    st.text_size = n.f32("text_size");
    st.text_width = n.f32("text_width");
    for (k, v) in &n.fields {
        if *k != "text_state" {
            continue;
        }
        let Some(l) = v.as_list() else { continue };
        let color = l.get(2).and_then(Value::as_floats).unwrap_or(&[1.0; 4]);
        st.text.push(TextState {
            flags: l.get(1).and_then(Value::as_u32).unwrap_or(0),
            color: [color[0], color[1], color[2], color[3]],
            format: l.get(3).and_then(Value::as_str).unwrap_or_default().to_string(),
        });
    }
    if let Some(fi) = n.node("font").filter(|i| *i != u32::MAX)
        && let Some(fr) = model::resolve(lib, &r.archive, fi)
    {
        st.font = Some(fr.archive.path.clone());
    }
    if let Some(i) = n.node("effect").filter(|i| *i != u32::MAX)
        && let Some(er) = model::resolve(lib, &r.archive, i)
    {
        st.effect = Master::load(lib, &er).map(Arc::new);
    }
    // Icon styles keep their atlas in 0701_7010; the enum of 0701_700e is then a check box.
    for k in ["icon_enum", "func_enum"] {
        if let Some(fe) = n.node(k).filter(|i| *i != u32::MAX)
            && let Some(fr) = model::resolve(lib, &r.archive, fe)
            && let Some(a) = load_atlas(lib, tex, &fr)
        {
            st.atlas = Some(Arc::new(a));
            break;
        }
    }
    if let Some(i) = n.node("07017_01c_5").filter(|i| *i != u32::MAX)
        && let Some(fr) = model::resolve(lib, &r.archive, i)
        && let Some(a) = load_atlas(lib, tex, &fr)
    {
        st.bar_atlas = Some(Arc::new(a));
    }
    // Race HUD backgrounds (`UiDriving_Bg*`) have an empty enum and draw the style's quad
    // material: one texture over the whole quad, reached as the icon "".
    if st.atlas.as_ref().is_none_or(|a| a.texture.is_none())
        && let Some(m) = n.node("07017_01d_1").filter(|i| *i != u32::MAX)
        && let Some(mr) = model::resolve(lib, &r.archive, m)
        && let Some(t) = material_texture(tex, &mr.archive)
    {
        let mut icons = HashMap::new();
        icons.insert(String::new(), Icon { cells: [0, u32::MAX, u32::MAX, u32::MAX, u32::MAX, u32::MAX], border: [0.0; 2] });
        st.atlas = Some(Arc::new(Atlas {
            name: st.name.clone(),
            texture: Some(t),
            columns: 1,
            rows: 1,
            uv0: [0.0, 0.0],
            uv1: [1.0, 1.0],
            icons,
            order: vec![String::new()],
            shading: Shading::Plain,
            texel: [0.0; 2],
            states: Vec::new(),
            tints: Vec::new(),
        }));
    }
    st
}

/// Texture of a `CPlugMaterialCustom` over `BlendTexture` whose bitmap list is not read: the
/// one bitmap among the material file's external references.
fn material_texture(tex: &mut Textures, a: &Archive) -> Option<usize> {
    let mut paths: Vec<&str> = a
        .external
        .values()
        .map(|p| crate::engine_res::resolve_or_self(p))
        .filter(|p| p.to_ascii_lowercase().ends_with(".texture.gbx"))
        .collect();
    paths.sort();
    paths.first().and_then(|p| tex.get(p))
}

/// Reads a `CFuncEnum` icon atlas: texture or material, grid and icon index.
pub fn load_atlas(lib: &mut Library, tex: &mut Textures, r: &NodeRef) -> Option<Atlas> {
    let n = r.node()?;
    if n.class != classes::CFUNC_ENUM {
        return None;
    }
    let mut atlas = Atlas {
        name: n.str("enum_name").unwrap_or_default().to_string(),
        texture: None,
        columns: n.u32("columns").unwrap_or(1).max(1),
        rows: n.u32("rows").unwrap_or(1).max(1),
        uv0: floats2(n, "uv0").unwrap_or([0.0, 0.0]),
        uv1: floats2(n, "uv1").unwrap_or([1.0, 1.0]),
        icons: HashMap::new(),
        order: Vec::new(),
        shading: Shading::Plain,
        texel: [0.0; 2],
        states: Vec::new(),
        tints: Vec::new(),
    };
    let nodes: Vec<u32> = n.get("enum_nodes").and_then(Value::as_list).map(|l| l.iter().filter_map(Value::as_node).collect()).unwrap_or_default();
    if nodes.len() > 1 && nodes.iter().any(|i| *i != nodes[0]) {
        atlas.states = nodes.iter().map(|i| surface_texture(lib, tex, &r.archive, *i).0).collect();
        if atlas.states[0].is_some() && atlas.states.iter().flatten().all(|t| Some(*t) == atlas.states[0]) {
            // A state without a shader falls back like its texture ([`Atlas::texture_for`]).
            let own = |i: usize| if nodes[i] != u32::MAX { nodes[i] } else if i > 1 && i % 2 == 1 && nodes[1] != u32::MAX { nodes[1] } else { nodes[0] };
            atlas.tints = (0..nodes.len()).map(|i| shader_colour(lib, &r.archive, own(i))).collect::<Option<_>>().unwrap_or_default();
        }
    }
    if let Some(&i) = nodes.first() {
        let (t, sh) = surface_texture(lib, tex, &r.archive, i);
        atlas.texture = t;
        atlas.shading = sh;
        if let Some(img) = t.and_then(|i| tex.images.get(i)) {
            atlas.texel = [1.0 / img.width.max(1) as f32, 1.0 / img.height.max(1) as f32];
        }
    }
    if let Some(i) = n.node("icon_index")
        && let Some(b) = model::resolve(lib, &r.archive, i)
    {
        read_icon_index(&b.archive, &mut atlas);
    }
    Some(atlas)
}

fn floats2(n: &Node, k: &str) -> Option<[f32; 2]> {
    let f = n.floats(k)?;
    Some([*f.first()?, *f.get(1)?])
}

fn read_icon_index(a: &Archive, atlas: &mut Atlas) {
    for n in a.nodes.values() {
        if n.class != classes::CCONTROL_ICON_INDEX {
            continue;
        }
        let Some(id) = n.str("icon_id") else { continue };
        let cells: Vec<u32> = n.fields.iter().filter(|(k, _)| *k == "icon_cells").filter_map(|(_, v)| v.as_u32()).collect();
        let mut c = [u32::MAX; 6];
        for (d, s) in c.iter_mut().zip(&cells) {
            *d = *s;
        }
        atlas.icons.insert(id.to_string(), Icon { cells: c, border: ["icon_border", "icon_border_y"].map(|k| n.f32(k).unwrap_or(0.0)) });
        atlas.order.push(id.to_string());
    }
}

/// Colour an unlit interface shader multiplies its texture with (values 11 to 13 of its material block).
fn shader_colour(lib: &mut Library, a: &Arc<Archive>, index: u32) -> Option<[f32; 3]> {
    let r = model::resolve(lib, a, index)?;
    let n = r.node().filter(|n| classes::is_kind_of(n.class, 0x0900_2000))?;
    n.floats("material")?.get(11..14)?.try_into().ok()
}

/// Texture of a bitmap, material or shader node, and how it is shaded.
fn surface_texture(lib: &mut Library, tex: &mut Textures, a: &Arc<Archive>, index: u32) -> (Option<usize>, Shading) {
    if let Some(p) = a.external.get(&index) {
        let Some(r) = model::resolve(lib, a, index) else { return (None, Shading::Plain) };
        let class = r.node().map_or(0, |n| n.class);
        if class == classes::CPLUG_BITMAP {
            return (crate::engine_res::load_texture(tex, p), Shading::Plain);
        }
        return surface_texture_node(lib, tex, &r);
    }
    match model::resolve(lib, a, index) {
        Some(r) => surface_texture_node(lib, tex, &r),
        None => (None, Shading::Plain),
    }
}

fn surface_texture_node(lib: &mut Library, tex: &mut Textures, r: &NodeRef) -> (Option<usize>, Shading) {
    let Some(n) = r.node() else { return (None, Shading::Plain) };
    match n.class {
        // Field names of `tmf_gbx::archive` (plug nodes are read there).
        classes::CPLUG_MATERIAL => {
            if let Some(c) = n.node("custom_material")
                && let Some(cr) = model::resolve(lib, &r.archive, c)
                && let Some(cn) = cr.node()
            {
                // CPlugMaterialCustom: named bitmaps for a material model.
                let model_path = n.node("model").and_then(|m| r.archive.external.get(&m)).cloned().unwrap_or_default();
                let shading = if model_path.contains("BackgroundLayer") { Shading::BackgroundLayer } else { Shading::Plain };
                let last = cn
                    .get("bitmaps")
                    .and_then(Value::as_list)
                    .and_then(|l| l.iter().rev().find_map(|b| b.field("bitmap").and_then(Value::as_node)))
                    .filter(|b| *b != u32::MAX);
                if let Some(b) = last {
                    return (bitmap(lib, tex, &cr.archive, b), shading);
                }
            }
            let shaders: Vec<u32> = n
                .get("device_mats")
                .and_then(Value::as_list)
                .map(|l| l.iter().filter_map(|d| d.field("shader").and_then(Value::as_node)).collect())
                .unwrap_or_default();
            for s in shaders {
                if let Some(sr) = model::resolve(lib, &r.archive, s) {
                    let t = surface_texture_node(lib, tex, &sr);
                    if t.0.is_some() {
                        return t;
                    }
                }
            }
            (None, Shading::Plain)
        }
        c if classes::is_kind_of(c, 0x0900_2000) => {
            // CPlugShaderApply: first bitmap apply.
            let applies: Vec<u32> = n
                .get("bitmap_applies")
                .and_then(Value::as_list)
                .map(|l| l.iter().filter_map(Value::as_node).collect())
                .unwrap_or_default();
            for ap in applies {
                if let Some(an) = r.archive.node(ap)
                    && let Some(b) = an.node("bitmap")
                {
                    return (bitmap(lib, tex, &r.archive, b), Shading::Plain);
                }
            }
            (None, Shading::Plain)
        }
        _ => (None, Shading::Plain),
    }
}

pub(crate) fn bitmap(_lib: &mut Library, tex: &mut Textures, a: &Arc<Archive>, index: u32) -> Option<usize> {
    let p = a.external.get(&index)?;
    crate::engine_res::load_texture(tex, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_codes() {
        let t = TextState { format: "$o$i".into(), ..Default::default() };
        assert!(t.bold() && t.italic() && !t.shadow());
        assert!(!TextState { format: "$$o".into(), ..Default::default() }.bold());
    }

    #[test]
    fn cells_count_from_the_bottom_row() {
        let a = Atlas {
            name: String::new(),
            texture: None,
            columns: 8,
            rows: 4,
            uv0: [0.0; 2],
            uv1: [1.0; 2],
            icons: HashMap::new(),
            order: Vec::new(),
            shading: Shading::Plain,
            texel: [1.0 / 1024.0, 1.0 / 512.0],
            states: Vec::new(),
            tints: Vec::new(),
        };
        assert_eq!(a.cell_uv(0), [0.0, 0.75, 0.125, 1.0]);
        assert_eq!(a.cell_uv(9), [0.125, 0.5, 0.25, 0.75]);
        let i = a.cell_uv_inset(0);
        assert!((i[0] - 0.5 / 1024.0).abs() < 1e-7 && (i[3] - (1.0 - 0.5 / 512.0)).abs() < 1e-7);
    }

    #[test]
    fn state_textures_fall_back_like_the_exe() {
        let mut a = Atlas {
            name: String::new(),
            texture: Some(9),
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
        assert_eq!(a.texture_for(3), Some(9));
        a.states = vec![Some(0), Some(1), None, Some(3)];
        assert_eq!([0, 1, 2, 3, 4, 5].map(|s| a.texture_for(s)), [Some(0), Some(1), Some(0), Some(3), Some(0), Some(1)]);
    }
}
