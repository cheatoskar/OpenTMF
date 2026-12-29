//! Panels a server shows at the edge of the players' screens during a race (docs/SERVER-PANELS.md). Plain data: boxes,
//! text, bars, symbols from a fixed set, tables and buttons that send a number back. No scripts, pictures or addresses.
//!
//! The limits hold on both sides: [`Panel::check`] and [`fit`] before the server sends, and again in [`Board`], which is all
//! a player's program ever sees of them. They travel as [`crate::admin::Reply::Panels`], only to who has asked with
//! [`crate::admin::Request::Watch`]; the server says with a tag ([`crate::talk::Switches::panels`]) that there are any.

use crate::limit::Bucket;
use crate::talk;
use serde::de::{DeserializeOwned, Error};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

/// On one screen, of all sources together.
pub const MAX_PANELS: usize = 12;
/// As JSON, together.
pub const MAX_BYTES: usize = 24 * 1024;
/// Parts of the screen, together.
pub const MAX_AREA: f32 = 0.25;
/// A message with all of them.
pub const MAX_MESSAGE: usize = MAX_BYTES + 4096;

pub const MAX_ITEMS: usize = 24;
pub const MAX_ROWS: usize = 12;
pub const MAX_CELLS: usize = 4;
/// Characters, format codes included.
pub const MAX_TEXT: usize = 80;
/// Of the name of a panel or of a source.
pub const MAX_NAME: usize = 24;
/// Parts of the screen's width and height.
pub const MAX_WIDE: f32 = 0.22;
pub const MAX_HIGH: f32 = 0.45;
const LEAST: f32 = 0.01;

/// Messages per second and at once a player's program takes in; the server sends at most two.
const NEWS: (f64, f64) = (4.0, 12.0);

/// [`Panel::items`] of a table: the row belongs to nobody who is here.
pub const NOBODY: u8 = u8::MAX;

/// Words of the server's own panels; the player's program has them in the player's language.
pub const LIVE: &str = "Live ranking";
pub const RECORDS: &str = "Server records";
pub const TRACK: &str = "Track";
pub const NEXT: &str = "Next track";
pub const AUTHOR: &str = "Author time";
pub const VOTE: &str = "Vote for the next track";
pub const WORDS: [&str; 6] = [LIVE, RECORDS, TRACK, NEXT, AUTHOR, VOTE];

/// Where panels are stacked: always at the left or right edge, the middle of the picture is the road's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    LeftTop,
    Left,
    LeftBottom,
    #[default]
    RightTop,
    Right,
    RightBottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Drawn by the player's program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Icon {
    Clock,
    Flag,
    Cup,
    Star,
    Person,
    Next,
    Check,
    Cross,
}

impl Icon {
    pub const ALL: [Icon; 8] = [Icon::Clock, Icon::Flag, Icon::Cup, Icon::Star, Icon::Person, Icon::Next, Icon::Check, Icon::Cross];
}

/// "f80" or, with opacity, "f808": hexadecimal digits as in the game's format codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub fn parse(text: &str) -> Option<Color> {
        let d: Vec<u8> = text.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
        match d[..] {
            [r, g, b] => Some(Color([r, g, b, 15])),
            [r, g, b, a] => Some(Color([r, g, b, a])),
            _ => None,
        }
    }

    pub fn rgba(self) -> [f32; 4] {
        self.0.map(|v| f32::from(v) / 15.0)
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let [r, g, b, a] = self.0;
        s.serialize_str(&if a == 15 { format!("{r:x}{g:x}{b:x}") } else { format!("{r:x}{g:x}{b:x}{a:x}") })
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Color, D::Error> {
        let text = String::deserialize(d)?;
        Color::parse(&text).ok_or_else(|| D::Error::custom("a color has 3 or 4 hexadecimal digits, like \"f80\""))
    }
}

/// Left, top, width and height in parts of the panel.
pub type Area = [f32; 4];

fn left(a: &Align) -> bool {
    *a == Align::Left
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Item {
    Box {
        area: Area,
        color: Color,
    },
    /// One line, as high as its area and narrower where it does not fit. The game's format codes count.
    Text {
        area: Area,
        text: String,
        #[serde(default, skip_serializing_if = "left")]
        align: Align,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<Color>,
    },
    /// Filled from the left; 1 is full.
    Bar {
        area: Area,
        value: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<Color>,
    },
    Icon {
        area: Area,
        icon: Icon,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<Color>,
    },
    /// Lines of equal height; the last column stands at the right.
    Table {
        area: Area,
        rows: Vec<Vec<String>>,
        /// Numbers of the players the rows belong to, or [`NOBODY`]: everybody sees the own row marked.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        players: Vec<u8>,
    },
    /// Sends `action` to the server when it is clicked.
    Button {
        area: Area,
        text: String,
        action: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<Color>,
    },
}

fn yes() -> bool {
    true
}

fn on(v: &bool) -> bool {
    *v
}

fn zero(v: &i8) -> bool {
    *v == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    /// Small letters, digits, `-` and `_`. On its way to the players it is "source:name".
    pub id: String,
    #[serde(default)]
    pub at: Anchor,
    /// Width and height in parts of the screen.
    pub size: [f32; 2],
    /// Smaller ones stand nearer to their corner; the server's own have -50 to -10.
    #[serde(default, skip_serializing_if = "zero")]
    pub order: i8,
    /// The dark glass behind it.
    #[serde(default = "yes", skip_serializing_if = "on")]
    pub back: bool,
    pub items: Vec<Item>,
}

/// A button was clicked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Click {
    pub panel: String,
    pub action: u16,
    /// Number of the seat, key as text and name.
    pub player: u8,
    pub id: String,
    pub name: String,
}

pub fn is_name(s: &str) -> bool {
    (1..=MAX_NAME).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

impl Item {
    pub fn area(&self) -> &Area {
        match self {
            Item::Box { area, .. } | Item::Text { area, .. } | Item::Bar { area, .. } | Item::Icon { area, .. } | Item::Table { area, .. } | Item::Button { area, .. } => area,
        }
    }

    fn texts(&mut self) -> Vec<&mut String> {
        match self {
            Item::Text { text, .. } | Item::Button { text, .. } => vec![text],
            Item::Table { rows, .. } => rows.iter_mut().flatten().collect(),
            _ => Vec::new(),
        }
    }

    fn check(&self) -> Result<(), String> {
        let [x, y, w, h] = *self.area();
        // Written so that what is no number fails too.
        let inside = [x, y].iter().all(|v| (0.0..=1.0).contains(v)) && [w, h].iter().all(|v| (0.0..=1.0).contains(v)) && x + w <= 1.001 && y + h <= 1.001;
        if !inside {
            return Err("area: left, top, width and height between 0 and 1, inside the panel".into());
        }
        let line = |t: &String| if t.chars().count() <= MAX_TEXT { Ok(()) } else { Err(format!("a text has at most {MAX_TEXT} characters")) };
        match self {
            Item::Text { text, .. } | Item::Button { text, .. } => line(text),
            Item::Bar { value, .. } if !(0.0..=1.0).contains(value) => Err("value: between 0 and 1".into()),
            Item::Table { rows, players, .. } => {
                if rows.len() > MAX_ROWS || rows.iter().any(|r| r.is_empty() || r.len() > MAX_CELLS) || players.len() > rows.len() {
                    return Err(format!("a table has at most {MAX_ROWS} rows of 1 to {MAX_CELLS} texts, and no more players than rows"));
                }
                rows.iter().flatten().try_for_each(line)
            }
            _ => Ok(()),
        }
    }
}

impl Panel {
    /// Only visible characters stay in the texts.
    pub fn tidy(&mut self) {
        for t in self.items.iter_mut().flat_map(Item::texts) {
            *t = talk::clean(t);
        }
    }

    /// The first mistake; the name is checked by whoever knows its form.
    pub fn check(&self) -> Result<(), String> {
        let [w, h] = self.size;
        if !(LEAST..=MAX_WIDE).contains(&w) || !(LEAST..=MAX_HIGH).contains(&h) {
            return Err(format!("size: at most {MAX_WIDE} of the width and {MAX_HIGH} of the height of the screen"));
        }
        if self.items.is_empty() || self.items.len() > MAX_ITEMS {
            return Err(format!("items: 1 to {MAX_ITEMS}"));
        }
        self.items.iter().try_for_each(Item::check)
    }

    pub fn has_button(&self, of: u16) -> bool {
        self.items.iter().any(|i| matches!(i, Item::Button { action, .. } if *action == of))
    }

    fn bytes(&self) -> usize {
        serde_json::to_vec(self).map_or(usize::MAX, |v| v.len())
    }
}

/// How many of `panels`, from the first on, there is room for on one screen.
pub fn fit<'a>(panels: impl IntoIterator<Item = &'a Panel>) -> usize {
    let (mut area, mut bytes) = (0.0, 0usize);
    panels
        .into_iter()
        .take(MAX_PANELS)
        .take_while(|p| {
            area += p.size[0] * p.size[1];
            bytes = bytes.saturating_add(p.bytes());
            area <= MAX_AREA && bytes <= MAX_BYTES
        })
        .count()
}

/// Panels as somebody wrote them: a JSON list. The error says which one is wrong.
pub fn parse(bytes: &[u8]) -> Result<Vec<Panel>, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("more than {} kB", MAX_BYTES >> 10));
    }
    // An editor may put a mark in front.
    let mut all: Vec<Panel> = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).map_err(|e| e.to_string())?;
    check_all(&mut all)?;
    Ok(all)
}

/// Cleans the texts of one source's panels and checks them.
pub fn check_all(all: &mut [Panel]) -> Result<(), String> {
    for i in 0..all.len() {
        all[i].tidy();
        let (before, p) = (&all[..i], &all[i]);
        if !is_name(&p.id) {
            return Err(format!("panel {}: id: 1 to {MAX_NAME} small letters, digits, - and _", i + 1));
        }
        if before.iter().any(|o| o.id == p.id) {
            return Err(format!("panel {}: there is another one called {}", i + 1, p.id));
        }
        p.check().map_err(|e| format!("panel {}: {e}", p.id))?;
    }
    if fit(all.iter()) < all.len() {
        return Err(format!("together at most {MAX_PANELS} panels, {MAX_AREA} of the screen and {} kB", MAX_BYTES >> 10));
    }
    Ok(())
}

/// Whatever of a list can be read; the rest is from a newer server, or nonsense.
pub(crate) fn readable<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Panel>, D::Error> {
    fn each<T: DeserializeOwned>(all: Vec<serde_json::Value>, most: usize) -> Vec<T> {
        all.into_iter().take(most).filter_map(|v| serde_json::from_value(v).ok()).collect()
    }
    let mut all = Vec::<serde_json::Value>::deserialize(d)?;
    for p in &mut all {
        if let Some(items) = p.get_mut("items").and_then(serde_json::Value::as_array_mut) {
            items.retain(|i| Item::deserialize(i).is_ok());
        }
    }
    Ok(each(all, MAX_PANELS))
}

/// The panels of a server on the player's side. Nothing gets in that breaks a limit, whatever the server sends.
#[derive(Debug, Default)]
pub struct Board {
    all: BTreeMap<String, Panel>,
    news: Option<Bucket>,
}

impl Board {
    /// News of `bytes` length; `None`: nothing changed. `whole`: what was there before is gone.
    pub fn take(&mut self, whole: bool, set: Vec<Panel>, gone: &[String], bytes: usize, now_us: u64) -> Option<Vec<Panel>> {
        if bytes > MAX_MESSAGE || !self.news.get_or_insert(Bucket::full(NEWS.1, now_us)).take(NEWS.0, NEWS.1, now_us) {
            return None;
        }
        if whole {
            self.all.clear();
        }
        gone.iter().take(MAX_PANELS).for_each(|id| drop(self.all.remove(id)));
        for mut p in set.into_iter().take(MAX_PANELS) {
            p.tidy();
            p.items.retain(|i| i.check().is_ok());
            // An older one under this name is out of date either way.
            self.all.remove(&p.id);
            if p.id.split_once(':').is_some_and(|(a, b)| is_name(a) && is_name(b)) && p.check().is_ok() {
                self.all.insert(p.id.clone(), p);
            }
        }
        let mut list = self.list();
        list.truncate(fit(list.iter()));
        self.all.retain(|id, _| list.iter().any(|p| p.id == *id));
        Some(list)
    }

    fn list(&self) -> Vec<Panel> {
        let mut all: Vec<Panel> = self.all.values().cloned().collect();
        all.sort_by_key(|p| p.order);
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Item {
        Item::Text { area: [0.0, 0.0, 1.0, 0.5], text: t.into(), align: Align::Left, color: None }
    }

    fn panel(id: &str) -> Panel {
        Panel { id: id.into(), at: Anchor::Left, size: [0.1, 0.1], order: 0, back: true, items: vec![text("Hi")] }
    }

    const ALL_KINDS: &str = r#"[{"id":"club","at":"left","size":[0.2,0.2],"items":[
        {"kind":"box","area":[0,0,1,0.2],"color":"0008"},
        {"kind":"text","area":[0,0,1,0.2],"text":"$f80Club\nnight ","align":"center"},
        {"kind":"bar","area":[0,0.2,1,0.1],"value":0.5,"color":"0f0"},
        {"kind":"icon","area":[0,0.3,0.1,0.1],"icon":"cup"},
        {"kind":"table","area":[0,0.4,1,0.4],"rows":[["1.","Ada","0:45.12"]],"players":[3]},
        {"kind":"button","area":[0,0.8,1,0.2],"text":"Join","action":7}]}]"#;

    #[test]
    fn panels_read_as_somebody_writes_them() {
        let all = parse(ALL_KINDS.as_bytes()).unwrap();
        assert_eq!((all.len(), all[0].items.len(), all[0].back, all[0].at), (1, 6, true, Anchor::Left));
        assert!(matches!(&all[0].items[1], Item::Text { text, .. } if text == "$f80Club night"), "one line of visible characters");
        assert!(all[0].has_button(7) && !all[0].has_button(8));
        assert_eq!(parse(&serde_json::to_vec(&all).unwrap()).unwrap(), all);
        assert_eq!(parse(format!("\u{feff}{ALL_KINDS}").as_bytes()).unwrap(), all);
        assert_eq!(Color::parse("f808").unwrap().rgba(), [1.0, 8.0 / 15.0, 0.0, 8.0 / 15.0]);
    }

    #[test]
    fn mistakes_are_named() {
        let with = |from: &str, to: &str| parse(ALL_KINDS.replace(from, to).as_bytes()).unwrap_err();
        for (from, to, says) in [
            ("[0.2,0.2]", "[0.9,0.2]", "size"),
            ("[0.2,0.2]", "[0.2,1e39]", "size"),
            ("[0.2,0.2]", "[-0.2,0.2]", "size"),
            ("[0,0.8,1,0.2]", "[0,0.9,1,0.2]", "area"),
            ("\"value\":0.5", "\"value\":2", "value"),
            ("\"club\"", "\"The Club\"", "id"),
            ("\"icon\":\"cup\"", "\"icon\":\"https://a/b.png\"", "unknown variant"),
            ("\"kind\":\"box\"", "\"kind\":\"script\"", "unknown variant"),
            ("\"action\":7", "\"action\":7,\"open\":\"calc.exe\"", "unknown field"),
            ("\"action\":7", "\"action\":-1", "invalid value"),
            ("\"0f0\"", "\"green\"", "color"),
            ("Join", &"x".repeat(MAX_TEXT + 1), "characters"),
            ("\"players\":[3]", "\"players\":[3,4]", "players"),
        ] {
            let e = with(from, to);
            assert!(e.contains(says), "{to}: {e}");
        }
        for bad in [&b""[..], b"{}", b"[[[[[", b"[{}]", b"null", &[0xff; 40], &vec![b' '; MAX_BYTES + 1]] {
            assert!(parse(bad).is_err());
        }
        let twice = serde_json::to_vec(&[panel("a"), panel("a")]).unwrap();
        assert!(parse(&twice).unwrap_err().contains("another one"));
    }

    #[test]
    fn together_they_never_cover_the_picture() {
        let big = |n: usize| (0..n).map(|i| Panel { size: [MAX_WIDE, MAX_HIGH], ..panel(&format!("p{i}")) }).collect::<Vec<_>>();
        assert!(check_all(&mut big(2)).is_ok());
        assert!(check_all(&mut big(3)).unwrap_err().contains("together"));
        let mut many: Vec<Panel> = (0..=MAX_PANELS).map(|i| Panel { size: [0.02, 0.02], ..panel(&format!("p{i}")) }).collect();
        assert!(check_all(&mut many).is_err());
        many.pop();
        assert!(check_all(&mut many).is_ok());
        let long = Panel { items: vec![text(&"ü".repeat(MAX_TEXT)); MAX_ITEMS], ..panel("a") };
        let mut heavy: Vec<Panel> = (0..MAX_PANELS).map(|i| Panel { id: format!("p{i}"), size: [0.02, 0.02], ..long.clone() }).collect();
        assert!(check_all(&mut heavy).is_err(), "too many bytes");
    }

    /// A server nobody may trust: whatever it sends, what is shown keeps the limits.
    #[test]
    fn a_board_takes_nothing_out_of_its_limits() {
        let mut b = Board::default();
        let named = |id: &str| panel(&format!("x:{id}"));
        let huge = Panel { size: [1.0, 1.0], ..named("huge") };
        let nan = Panel { size: [f32::NAN, 0.1], ..named("nan") };
        let outside = Panel { items: vec![text("ok"), Item::Box { area: [-3.0, 0.0, 9.0, 9.0], color: Color([0; 4]) }, text(&"x".repeat(999))], ..named("outside") };
        let unseen = Panel { items: vec![text("a\u{202e}b\u{200b}\u{7}\nc")], ..named("unseen") };
        let empty = Panel { items: vec![text(&"x".repeat(999))], ..named("empty") };
        let shown = b.take(true, vec![huge, nan, outside, unseen, empty, panel("nosource"), named("../../x")], &[], 1000, 0).unwrap();
        assert_eq!(shown.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["x:outside", "x:unseen"]);
        assert_eq!(shown[0].items, [text("ok")]);
        assert_eq!(shown[1].items, [text("ab c")]);
        // Many small steps do not lead past them either.
        for i in 0..6u64 {
            let list = b.take(false, vec![Panel { size: [MAX_WIDE, MAX_HIGH], order: -1, ..named(&format!("w{i}")) }], &[], 1000, i * 1_000_000).unwrap();
            assert!(list.iter().map(|p| p.size[0] * p.size[1]).sum::<f32>() <= MAX_AREA && list.len() <= MAX_PANELS);
        }
    }

    #[test]
    fn a_board_is_not_flooded() {
        let mut b = Board::default();
        assert!(b.take(true, vec![panel("x:a")], &[], MAX_MESSAGE + 1, 0).is_none(), "too long");
        let taken = (0..1000).filter(|i| b.take(false, vec![panel("x:a")], &[], 100, i * 1000).is_some()).count();
        assert!((12..=16).contains(&taken), "{taken} in a second");
        assert!(b.take(false, Vec::new(), &["x:a".into()], 100, 5_000_000).unwrap().is_empty());
    }

    #[test]
    fn what_a_newer_server_adds_is_left_out() {
        #[derive(Deserialize)]
        struct News(#[serde(deserialize_with = "readable")] Vec<Panel>);
        let all = ALL_KINDS.replace("\"kind\":\"bar\"", "\"kind\":\"wheel\"").replace("{\"kind\":\"box\"", "{\"kind\":\"later\"},{\"kind\":\"box\"");
        let News(p) = serde_json::from_str(&all.replace("\"action\":7}]}]", "\"action\":7}]},{\"id\":5},7]")).unwrap();
        assert_eq!((p.len(), p[0].items.len()), (1, 5));
    }
}
