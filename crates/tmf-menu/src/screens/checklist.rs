//! The windows in which a player picks the add-ons of a race and sets them, not in the original. Window, rows, check lamps
//! and values are those of `FrameDialogShootVideo` ("Shoot the video"), at its row pitch.

use super::Screen;
use crate::archive::Value;
use crate::model::Item;
use crate::set::MenuSet;

const FRAME: &str = "FrameDialogShootVideo";
/// Row pitch of the frame and its rows.
const ROW: f32 = 0.046875;
const ROWS: f32 = 8.0;
/// Middle of the frame's window.
const MIDDLE: f32 = 0.07;
/// Half the width of the frame's window, and of the one with two sides.
const HALF: f32 = 0.53125;
const WIDE: f32 = 0.72;

/// Left edges on the window with two sides; menu x runs from right to left.
const LAMP: f32 = 0.68;
const NAME: f32 = 0.625;
const RIGHT: f32 = 0.2;
const VALUE: f32 = -0.18;
const END: f32 = -0.68;
const GAP: f32 = 0.02;
/// Rows of the sides.
const SIDE_ROWS: f32 = 6.5;
/// Text size of the labels, which is also the pitch of the lines of one text.
const LINE: f32 = 0.04;
const ABOUT_LINES: u32 = 4;

pub enum CheckValue {
    Lamp(bool),
    /// Shown as it is.
    Text(String),
}

pub struct CheckRow {
    /// Shown as it is.
    pub text: String,
    pub value: CheckValue,
}

pub struct Checklist {
    pub title: &'static str,
    pub rows: Vec<CheckRow>,
    /// Texts of `ButtonOk` and `ButtonCancel`.
    pub buttons: [&'static str; 2],
}

/// Something to tick on the left. All texts are shown as they are.
pub struct Pick {
    pub text: String,
    pub on: bool,
    /// The right side is about it.
    pub chosen: bool,
    /// It cannot be ticked: greyed, with the reason under it.
    pub why: Option<String>,
}

/// On top the quick choice, on the left what can be ticked, on the right what the chosen one does and its settings.
pub struct Picks {
    pub title: &'static str,
    pub quick: Option<CheckRow>,
    pub picks: Vec<Pick>,
    pub about: String,
    pub settings: Vec<CheckRow>,
    pub buttons: [&'static str; 2],
}

struct Builder {
    s: Screen,
    label: Item,
    lamp: Item,
    value: Item,
    top: f32,
    rows: Vec<Item>,
}

fn middle(it: &Item) -> f32 {
    it.extent().map_or(0.0, |e| (e[1] + e[3]) * 0.5)
}

/// Row `n` is `CheckRow#n` with its lamp or value and `LabelRow#n` with its text; a click on either means the same.
impl Builder {
    fn new(set: &MenuSet, title: &str, buttons: [&str; 2]) -> Option<Builder> {
        let mut s = Screen::new(set, FRAME)?;
        s.runtime.modal = Some(FRAME.into());
        s.retitle(FRAME, title);
        s.texts(&[("ButtonOk/EntryStrInt1", buttons[0]), ("ButtonCancel/EntryStrInt1", buttons[1])]);
        let part = |id: &str| s.root.find(id).cloned();
        let (label, lamp, value) = (part("LabelResX")?, part("ButtonVideoHqMB")?, part("EnumVideoHqAA")?);
        let top = middle(&label);
        Some(Builder { s, label, lamp, value, top, rows: Vec::new() })
    }

    fn add(&mut self, mut it: Item, id: &str, y: f32) {
        it.translate(0.0, y - middle(&it));
        it.id = Some(id.into());
        self.rows.push(it);
    }

    /// Text that starts at `left` and has room up to `right`, over the `lines` from `y` down.
    fn text(&mut self, mut it: Item, id: &str, text: &str, [left, right]: [f32; 2], y: f32, lines: u32) {
        let w = left - right;
        let h = if lines > 1 { LINE * lines as f32 } else { ROW };
        it.translate(left - it.pos[0], 0.0);
        it.set_field("box", Value::Floats(vec![-w * 0.5, 0.0, 0.0, w * 0.5, h * 0.5, 0.0]));
        it.set_field("halign", Value::U32(0));
        it.set_field("text_max_width", Value::F32(w));
        if lines > 1 {
            it.set_field("valign", Value::U32(0));
            it.set_field("text_128", Value::U32(lines));
        }
        self.add(it, id, y + (LINE - if lines > 1 { h } else { LINE }) * 0.5);
        self.s.runtime.set_literal(&format!("/{id}"), text);
    }

    fn lamp(&mut self, id: &str, on: bool, left: Option<f32>, y: f32) {
        let mut it = self.lamp.clone();
        if let Some(l) = left {
            it.translate(l - it.pos[0], 0.0);
        }
        self.add(it, id, y);
        if on {
            self.s.runtime.selected.insert(id.into());
        }
    }

    fn clickable(&mut self, id: &str) {
        self.s.runtime.clickable.insert(format!("/{id}"));
    }

    fn line(&mut self, n: usize, r: &CheckRow, y: f32, [label, value]: [f32; 2]) {
        let (name, id) = (format!("LabelRow#{n}"), format!("CheckRow#{n}"));
        self.text(self.label.clone(), &name, &r.text, [label, value + GAP], y, 1);
        self.clickable(&name);
        match &r.value {
            CheckValue::Lamp(on) => self.lamp(&id, *on, Some(value), y),
            CheckValue::Text(t) => {
                self.text(self.value.clone(), &id, t, [value, END], y, 1);
                self.clickable(&id);
            }
        }
    }

    /// The window ends under row `count` and stands in the middle of the screen.
    fn finish(mut self, count: f32) -> Option<Screen> {
        let extra = ROW * (count - ROWS);
        self.s.root.find_mut("FrameParameters")?.children = self.rows;
        for b in ["ButtonOk", "ButtonCancel"] {
            self.s.shift(b, -extra);
        }
        self.s.runtime.grow.insert(format!("{FRAME}>QuadBg"), extra);
        self.s.root.translate(0.0, extra * 0.5 - MIDDLE);
        Some(self.s)
    }
}

/// A list with a picture (a texture) and a sentence to a row; a row without them is the head of those below it.
pub fn checklist(set: &MenuSet, v: &Checklist, details: &[Option<(usize, String)>]) -> Option<Screen> {
    const PICTURE: f32 = 0.6;
    const SENTENCE: f32 = 0.24;
    let picture = set.frame("FramePlayChallenge2").and_then(|f| f.find("LabelThumbnail"))?;
    let mut b = Builder::new(set, v.title, v.buttons)?;
    for (n, r) in v.rows.iter().enumerate() {
        let y = b.top - ROW * n as f32;
        let (name, id) = (format!("LabelRow#{n}"), format!("CheckRow#{n}"));
        if let CheckValue::Lamp(on) = r.value {
            b.lamp(&id, on, Some(LAMP), y);
        }
        let detail = details.get(n).and_then(Option::as_ref);
        let left = if detail.is_some() { PICTURE - 0.04 } else { NAME };
        b.text(b.label.clone(), &name, &r.text, [left, SENTENCE + GAP], y, 1);
        b.clickable(&name);
        if let Some((texture, about)) = detail {
            let (label, shown) = (format!("LabelAbout#{n}"), format!("LabelPicture#{n}"));
            b.text(b.label.clone(), &label, about, [SENTENCE, END], y, 1);
            b.s.runtime.styles.insert(format!("/{label}"), "TextInfoSmall".into());
            let mut it = picture.clone();
            it.pos = [PICTURE, y, b.label.pos[2]];
            it.set_field("box", Value::Floats(vec![0.0, 0.0, 0.0, 0.023, 0.023, 0.0]));
            b.s.runtime.images.insert(format!("/{shown}"), *texture);
            it.id = Some(shown);
            b.rows.push(it);
        }
    }
    let wider = (WIDE - HALF) * 2.0;
    b.s.runtime.widen.insert(format!("{FRAME}>QuadBg"), wider);
    b.s.runtime.widen.insert("FrameContent>QuadBgTitle".into(), wider);
    b.finish(v.rows.len() as f32)
}

/// Rows are counted through: the quick choice, the left side, the settings. The reason under row `n` is `LabelWhy#n`; a
/// greyed row does not react. The window keeps its size whatever is chosen.
pub fn picks(set: &MenuSet, v: &Picks) -> Option<Screen> {
    let mut b = Builder::new(set, v.title, v.buttons)?;
    let (mut n, first) = (0, b.top);
    let mut top = first;
    if let Some(q) = &v.quick {
        b.line(n, q, top, [LAMP, RIGHT]);
        n += 1;
        top -= ROW * 1.5;
    }
    let mut y = top;
    for p in &v.picks {
        let (name, id) = (format!("LabelRow#{n}"), format!("CheckRow#{n}"));
        b.lamp(&id, p.on, Some(LAMP), y);
        b.text(b.label.clone(), &name, &p.text, [NAME, RIGHT + GAP], y, 1);
        b.clickable(&name);
        if p.chosen {
            b.s.runtime.selected.insert(name.clone());
        }
        if let Some(why) = &p.why {
            y -= LINE;
            let reason = format!("LabelWhy#{n}");
            b.text(b.label.clone(), &reason, why, [NAME, RIGHT + GAP], y, 1);
            b.s.runtime.disabled.extend([name, id, reason]);
        }
        y -= ROW;
        n += 1;
    }
    b.text(b.label.clone(), "LabelAbout", &v.about, [RIGHT, END], top, ABOUT_LINES);
    b.s.runtime.styles.insert("/LabelAbout".into(), "TextInfoSmall".into());
    let settings = top - LINE * ABOUT_LINES as f32;
    for (k, r) in v.settings.iter().enumerate() {
        b.line(n + k, r, settings - ROW * k as f32, [RIGHT, VALUE]);
    }
    let wider = (WIDE - HALF) * 2.0;
    b.s.runtime.widen.insert(format!("{FRAME}>QuadBg"), wider);
    b.s.runtime.widen.insert("FrameContent>QuadBgTitle".into(), wider);
    b.finish(SIDE_ROWS + (first - top) / ROW)
}
