//! The menu set of the game: every frame of `TrackManiaUnited.Menu.Gbx` and of its dialogs file
//! resolved, with the style sheet, font, translations and the textures they use. Loaded once;
//! drawing needs no packs.

use std::collections::HashMap;
use std::path::Path;

use crate::archive::{self, Library, Value};
use crate::draw::Rgba;
use crate::model::{self, Item, NodeRef};
use crate::scene::{self, Assets, Catalog, Font};
use crate::style::StyleSheet;
use crate::texture::Textures;

pub const MENU: &str = r"Menu\Menu\TrackManiaUnited.Menu.Gbx";
pub const DIALOGS: &str = r"Menu\Menu\TrackManiaDialogsUnited.Menu.Gbx";
/// Generic engine dialogs (`FrameAskYesNo`, `FrameMessage`, ...).
pub const GAME_DIALOGS: &str = r"Menu\Menu\GameDialogsUnited.Menu.Gbx";
/// System dialogs (`FrameDialogGraphicSettings`, `FrameDialogMessenger`).
pub const SYSTEM_DIALOGS: &str = r"Menu\Menu\TrackManiaSystemDialogsUnited.Menu.Gbx";
/// In-race interface root of a solo race (race HUD, timers, downloads), stored as a frame named
/// after the file: the roots all have the id `InterfaceRoot`.
pub const RACE_ROOT: (&str, &str) = ("UiDriving2SingleRootCommon", r"Interface\Mobil\Control\UiDriving2SingleRootCommon.Frame.Gbx");
/// System overlay (`FrameToolBar`: volume sliders, display settings, clock, window mode), drawn over every page.
pub const SYSTEM_OVERLAY: (&str, &str) = ("FrameSystemOverlay", r"Interface\Mobil\Control\FrameSystemOverlay.Frame.Gbx");
/// Network part of the in-race interface: own rank and remaining time (`screens::race_hud`).
pub const NET_FRAME: (&str, &str) = ("FrameNet", r"Interface\Mobil\Control\Frame\FrameNet.Frame.Gbx");
/// Place of `FrameNet` in the network interface root (`UiDriving2RootCommon.Frame.Gbx`).
pub const NET_FRAME_POS: [f32; 2] = [1.265625, 0.75];
/// Chat of a network race and its place in the same root.
pub const CHAT_FRAME: (&str, &str) = ("FrameChat", r"Interface\Mobil\Control\Frame\FrameChat.Frame.Gbx");
pub const CHAT_FRAME_POS: [f32; 2] = [0.99679, 0.375];
/// A row of the ranking beside the clock (`CTrackManiaControlCheckPointList` of `FrameCheckPointList`).
pub const RANK_CARD: (&str, &str) = ("CardCheckPointListPlayer", r"Menu\Mobil\Control\Frame\United\CardCheckPointListPlayer.Frame.Gbx");
const FONT: &str = r"Menu\Media\Font\United.Font.Gbx";
const FONT_HASHED: &str = r"Menu\Media\412FAF354E18C71A5ECD918EF8634CE7E8";
const BACKGROUND: &str = r"MenuForever\Media\Texture\Image\BackGround.dds";
/// Tint of the still background standing in for the planet video.
const BACKGROUND_TINT: [f32; 4] = [0.62, 0.10, 0.09, 1.0];

pub struct MenuSet {
    /// Frames in file order (`FrameMain`, `FrameSolo`, ..., then the dialogs `FrameDialog*`).
    pub frames: Vec<Item>,
    pub assets: Assets,
    /// Textures the draw lists index ([`crate::draw::Quad::texture`]).
    pub textures: Vec<Rgba>,
    /// Picture that `LabelLogoNadeo` of the credits names; the original draws it over the label's box instead of the
    /// text "Music".
    pub credits_logo: Option<usize>,
    /// Bytes of the menu file read (the last cipher block of the file does not decode yet).
    pub read: (usize, usize),
    pub warnings: Vec<String>,
}

impl MenuSet {
    /// Loads all frames. `lang` selects `GameData\Translations\<lang>\<lang>.mo` next to the
    /// packs (`de`, `en`, `fr`, ...); a missing catalogue leaves the English msgids.
    pub fn load(packs: &tmf_pak::PackSet, game_dir: &Path, lang: &str) -> anyhow::Result<MenuSet> {
        let mut lib = Library::new(packs, archive::Options::default());
        let menu = lib.load(MENU).map_err(anyhow::Error::msg)?;
        let mut warnings = Vec::new();
        if let Some(s) = &menu.stop {
            warnings.push(format!("menu read {} of {} bytes: {}", menu.parsed, menu.size, s.message));
        }
        let mut frames = Vec::new();
        let mut files = vec![menu.clone()];
        for path in [DIALOGS, GAME_DIALOGS, SYSTEM_DIALOGS] {
            match lib.load(path) {
                Ok(f) => files.push(f),
                Err(e) => warnings.push(format!("{path}: {e}")),
            }
        }
        for file in files {
            let nodes: Vec<u32> = file
                .root()
                .and_then(|n| n.get("frames"))
                .and_then(Value::as_list)
                .map(|l| l.iter().filter_map(Value::as_node).collect())
                .unwrap_or_default();
            frames.extend(nodes.into_iter().filter_map(|f| model::build(&mut lib, NodeRef { archive: file.clone(), index: f })));
        }
        for (root_id, root_path) in [RACE_ROOT, NET_FRAME, CHAT_FRAME, RANK_CARD, SYSTEM_OVERLAY] {
            match lib.load(root_path) {
                Ok(a) => {
                    if let Some(s) = &a.stop {
                        warnings.push(format!("{root_path}: {s}"));
                    }
                    if let Some(mut f) = model::build(&mut lib, NodeRef { archive: a, index: 0 }) {
                        f.id = Some(root_id.to_string());
                        frames.push(f);
                    }
                }
                Err(e) => warnings.push(format!("{root_path}: {e}")),
            }
        }

        let mut tex = Textures::new(packs);
        let font_path = if packs.locate(FONT).is_some() { FONT } else { FONT_HASHED };
        let font = Font::load(&mut lib, &mut tex, font_path);
        if font.is_none() {
            warnings.push(format!("font {font_path} not loaded"));
        }
        let styles = StyleSheet::load(&mut lib, &mut tex);
        let mut inline_styles = HashMap::new();
        for f in &frames {
            scene::collect_inline_styles(f, &mut lib, &mut tex, &mut inline_styles);
        }
        // Grid card models live below their grid, not in the tree.
        let mut templates = Vec::new();
        for f in &frames {
            collect_templates(f, &mut templates);
        }
        for t in templates {
            scene::collect_inline_styles(&t, &mut lib, &mut tex, &mut inline_styles);
        }
        let background = tex.get_image(BACKGROUND);
        let logo = frames.iter().find(|f| f.id.as_deref() == Some("FrameCredits1")).and_then(|f| f.find("LabelLogoNadeo"));
        let credits_logo = logo.and_then(|l| crate::style::bitmap(&mut lib, &mut tex, &l.node.archive, l.field("label_node")?.as_node()?));
        let mut fonts = HashMap::new();
        let style_fonts: Vec<String> =
            styles.styles.values().chain(inline_styles.values()).filter_map(|s| s.font.clone()).collect();
        for p in style_fonts {
            // A `menu\` font is the main font itself (`United`): `Assets::font_of` maps it to `assets.font`.
            let key = p.to_ascii_lowercase();
            if fonts.contains_key(&key) || p.eq_ignore_ascii_case(font_path) || key.starts_with("menu\\") {
                continue;
            }
            match Font::load(&mut lib, &mut tex, &p) {
                Some(mut f) => {
                    f.stretched = true;
                    fonts.insert(key, f);
                }
                None => warnings.push(format!("font {p} not loaded")),
            }
        }
        let mo = tmf_paths::resolve_ci(game_dir, &format!("GameData/Translations/{lang}/{lang}.mo"));
        let mut catalog = mo
            .and_then(|p| Catalog::load(&p))
            .unwrap_or_default();
        catalog.add_missing(crate::screens::own_texts(lang));
        catalog.add_missing(crate::screens::network::texts(lang));
        catalog.add_missing(crate::screens::cup::texts(lang));
        catalog.add_missing(crate::screens::keys::texts(lang));
        catalog.add_missing(crate::screens::net_race_texts(lang));
        warnings.extend(tex.errors.iter().cloned());
        let read = (menu.parsed, menu.size);
        Ok(MenuSet {
            frames,
            assets: Assets { font, fonts, styles, inline_styles, background, background_tint: BACKGROUND_TINT, catalog },
            textures: std::mem::take(&mut tex.images),
            credits_logo,
            read,
            warnings,
        })
    }

    pub fn frame(&self, id: &str) -> Option<&Item> {
        self.frames.iter().find(|f| f.id.as_deref() == Some(id))
    }

    pub fn frame_ids(&self) -> impl Iterator<Item = &str> {
        self.frames.iter().filter_map(|f| f.id.as_deref())
    }

    /// Loads a CPlugBitmap of the packs (environment pictures) as a texture.
    pub fn add_pack_texture(&mut self, packs: &tmf_pak::PackSet, path: &str) -> Option<usize> {
        let mut t = Textures::new(packs);
        let i = t.get(path)?;
        let img = std::mem::take(&mut t.images).into_iter().nth(i)?;
        Some(self.add_texture(img))
    }

    /// Adds a texture (e.g. a track thumbnail) for [`crate::scene::Runtime::images`].
    pub fn add_texture(&mut self, img: Rgba) -> usize {
        self.textures.push(img);
        self.textures.len() - 1
    }
}

fn collect_templates(it: &Item, out: &mut Vec<Item>) {
    if let Some(t) = it.template.as_deref() {
        out.push(t.clone());
        collect_templates(t, out);
    }
    for c in &it.children {
        collect_templates(c, out);
    }
}
