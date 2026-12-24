//! Own pages in the middle of the main menu, where the original shows its ManiaZones to a connected player: the frame,
//! head and title bar of `FrameManialink`, the arrows of the buddy list and the card "Share!", all hidden offline.

use super::Screen;
use crate::archive::Value;
use crate::draw::Rgba;
use crate::model::Item;
use crate::scene::{self, Viewport};
use crate::set::MenuSet;

/// Ids of the page's controls that react.
pub const FRONT_CARD: &str = "CardFront";
pub const FRONT_PREV: &str = "ButtonFrontPrev";
pub const FRONT_NEXT: &str = "ButtonFrontNext";

const HOST: &str = "FrameManialinkPageContainer";
const HEAD: &str = "LabelFrontHead";
/// Middle and half width of the frame's inner side; menu x runs from right to left.
const MIDDLE: f32 = 0.086;
const HALF: f32 = 0.335;
/// Middle of the title row under the head.
const ROW: f32 = 0.578;
const TOP: f32 = 0.53;
const BOTTOM: f32 = -0.53;
/// Centre and half height of the card.
const CARD: [f32; 2] = [-0.455, 0.0703125];
const GAP: f32 = 0.02;
const PICTURE_MAX: f32 = 0.27;
/// Second colour of `TextTips`.
const HEADS: [f32; 4] = [0.682, 0.867, 1.0, 1.0];

/// All texts are shown as they are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrontPage {
    pub title: String,
    /// 16:9, index of the texture.
    pub picture: Option<usize>,
    pub text: String,
    /// Headings between the lines of the text, which are empty there ([`front_pages`]).
    pub heads: String,
    /// Both lines of the card. With a card the whole page is one button.
    pub card: Option<[String; 2]>,
}

const STYLE: &str = "TextStaticSmall";

fn centre(it: &mut Item, x: f32, y: f32) {
    if let Some(e) = it.extent() {
        it.translate(x - (e[0] + e[2]) * 0.5, y - (e[1] + e[3]) * 0.5);
    }
}

fn boxed(it: &mut Item, x: f32, y: f32, half: [f32; 2]) {
    it.translate(x - it.pos[0], y - it.pos[1]);
    it.set_field("box", Value::Floats(vec![0.0, 0.0, 0.0, half[0], half[1], 0.0]));
}

/// Half size of the picture in a window of this shape (width / height): the menu stretches with it, a picture does not.
fn picture(aspect: f32) -> [f32; 2] {
    let h = HALF * 0.75 * aspect * 9.0 / 16.0;
    let k = (PICTURE_MAX / h).min(1.0);
    [HALF * k, h * k]
}

/// Upper and lower edge of the text.
fn text_area(page: &FrontPage, aspect: f32) -> [f32; 2] {
    let top = if page.picture.is_some() { TOP - 2.0 * picture(aspect)[1] - GAP } else { TOP };
    [top, if page.card.is_some() { CARD[0] + CARD[1] + GAP } else { BOTTOM }]
}

impl Screen {
    /// Shows `page` in the middle of the main menu, in place of the one shown before.
    pub fn front(&mut self, page: &FrontPage, aspect: f32) -> Option<()> {
        // Dialogs over the page have a `LabelTitle` too.
        if let Some(l) = self.root.find_mut("FrameHeader").and_then(|h| h.find_mut("LabelTitle")) {
            l.id = Some(HEAD.into());
        }
        let part = |id: &str| self.root.find(id).cloned();
        let (title, bar) = (part(HEAD)?, part("QuadBg_ Title")?);
        let (prev, next) = (part("ButtonPrevPage")?, part("ButtonNextPage")?);
        let mut parts = Vec::new();
        for (mut it, id, side) in [(prev, FRONT_PREV, 1.0), (next, FRONT_NEXT, -1.0)] {
            it.id = Some(id.into());
            centre(&mut it, MIDDLE + side * (HALF - 0.03), ROW);
            parts.push(it);
        }
        let mut b = bar.clone();
        b.id = Some("QuadFrontTitle".into());
        boxed(&mut b, MIDDLE, ROW, [HALF - 0.07, 0.03]);
        parts.push(b);
        let mut t = title.clone();
        t.id = Some("LabelFrontTitle".into());
        boxed(&mut t, MIDDLE, ROW, [HALF - 0.08, 0.0234375]);
        t.set_field("valign", Value::U32(1));
        t.set_field("text_max_width", Value::F32(2.0 * (HALF - 0.08)));
        parts.push(t);
        self.runtime.set_literal("/LabelFrontTitle", &page.title);

        if let Some(i) = page.picture {
            let mut p = bar;
            p.id = Some("QuadFrontPicture".into());
            let half = picture(aspect);
            boxed(&mut p, MIDDLE, TOP - half[1], half);
            parts.push(p);
            self.runtime.images.insert("/QuadFrontPicture".into(), i);
        }
        let [top, bottom] = text_area(page, aspect);
        let mut l = title;
        l.translate(MIDDLE + HALF - l.pos[0], top - l.pos[1]);
        l.set_field("box", Value::Floats(vec![-HALF, (bottom - top) * 0.5, 0.0, HALF, (top - bottom) * 0.5, 0.0]));
        l.set_field("halign", Value::U32(0));
        l.set_field("valign", Value::U32(0));
        l.set_field("text_max_width", Value::F32(2.0 * HALF));
        l.set_field("text_128", Value::U32(64));
        for (id, text) in [("LabelFrontText", &page.text), ("LabelFrontHeads", &page.heads)] {
            let mut l = l.clone();
            l.id = Some(id.into());
            parts.push(l);
            self.runtime.styles.insert(format!("/{id}"), STYLE.into());
            self.runtime.set_literal(&format!("/{id}"), text);
        }
        self.runtime.colors.insert("/LabelFrontHeads".into(), HEADS);

        if let Some([name, hint]) = &page.card {
            let mut c = self.root.find("CardShare")?.clone();
            c.id = Some(FRONT_CARD.into());
            centre(&mut c, MIDDLE, CARD[0]);
            if let Some(b) = c.find_mut("ButtonSelection") {
                let low = CARD[0] - CARD[1];
                boxed(b, MIDDLE, (TOP + low) * 0.5, [HALF, (TOP - low) * 0.5]);
                b.set_field("halign", Value::U32(1));
                b.set_field("valign", Value::U32(1));
            }
            parts.push(c);
            self.runtime.set_literal(&format!("{FRONT_CARD}/EntryStrInt1"), name);
            self.runtime.set_literal(&format!("{FRONT_CARD}/EntryStrInt2"), hint);
            self.runtime.set(&format!("{FRONT_CARD}/EnumNat1"), "Puzzle");
        }
        self.root.find_mut(HOST)?.children = parts;
        self.runtime.set_literal(&format!("/{HEAD}"), "OpenTMF");
        self.runtime.hidden.remove("FrameManialink");
        Some(())
    }
}

/// Whether a menu point lies on the frame.
pub fn front_contains(p: [f32; 2]) -> bool {
    (-0.281..=0.453).contains(&p[0]) && (-0.547..=0.688).contains(&p[1])
}

/// The lines of a text on a page, `None` without the style.
fn lines(set: &MenuSet, text: &str, [w, h]: [u32; 2]) -> Option<Vec<String>> {
    let st = set.assets.styles.get(STYLE)?;
    let font = set.assets.font_or_main(st.font.as_deref())?;
    let bold = st.normal_text().is_some_and(|t| t.bold());
    let text = scene::wrap_text(font, Viewport::new(w, h), text, st.text_size.unwrap_or(0.04), bold, 2.0 * HALF, 1000);
    Some(text.split('\n').map(String::from).collect())
}

fn room(set: &MenuSet, page: &FrontPage, [w, h]: [u32; 2]) -> usize {
    let [top, bottom] = text_area(page, w as f32 / h as f32);
    let size = set.assets.styles.get(STYLE).and_then(|s| s.text_size).unwrap_or(0.04);
    ((top - bottom) / size).max(0.0) as usize
}

/// Whether the text fits its place on the page.
pub fn front_fits(set: &MenuSet, page: &FrontPage, size: [u32; 2]) -> bool {
    [&page.text, &page.heads].iter().all(|t| lines(set, t, size).is_some_and(|l| l.len() <= room(set, page, size)))
}

/// Spreads points (heading and text) over as many pages like `page` as they need; one too long for a page loses its end.
pub fn front_pages(set: &MenuSet, page: &FrontPage, points: &[(String, String)], size: [u32; 2]) -> Vec<FrontPage> {
    let room = room(set, page, size);
    let mut out: Vec<Vec<(bool, String)>> = Vec::new();
    for (head, text) in points {
        let (Some(h), Some(t)) = (lines(set, head, size), lines(set, text, size)) else { continue };
        let point = h.into_iter().map(|l| (true, l)).chain(t.into_iter().map(|l| (false, l))).take(room);
        let point: Vec<_> = point.collect();
        match out.last_mut() {
            Some(last) if last.len() + 1 + point.len() <= room => {
                last.push((false, String::new()));
                last.extend(point);
            }
            _ => out.push(point),
        }
    }
    let only = |p: &[(bool, String)], heads: bool| p.iter().map(|(h, l)| if *h == heads { l.as_str() } else { "" }).collect::<Vec<_>>().join("\n");
    out.iter().map(|p| FrontPage { text: only(p, false), heads: only(p, true), ..page.clone() }).collect()
}

/// A picture for a page, no larger than it is ever shown.
pub fn front_picture(file: &[u8], max: [u32; 2]) -> Option<Rgba> {
    let img = image::load_from_memory_with_format(file, image::ImageFormat::Jpeg).ok()?;
    let img = if img.width() > max[0] || img.height() > max[1] { img.thumbnail(max[0], max[1]) } else { img };
    let img = img.to_rgba8();
    Some(Rgba { width: img.width(), height: img.height(), pixels: img.into_raw() })
}
