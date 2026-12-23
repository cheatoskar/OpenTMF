//! Widgets of the added panels (placing objects here, the 3D track workshop of the client): flat like the editor's bar
//! without its textures, words in the menus' font where the game's files are there. An own addition, a draft: the
//! original has no such panels to compare with.
//!
//! Buttons, rows, titles and hints take the English text and translate it; headings and raw buttons take what is shown.

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Ui, vec2};
use tmf_menu::scene::Catalog;
use tmf_modes::items::{Item, ItemSet};
use tmf_modes::objects::{MAX_CARS, MAX_CHANNEL, Press};
use tmf_place::{Placer, Problem, Text, Tool};

use crate::orig::OrigUi;

pub const WIDTH: f32 = 300.0;
pub const BAD: Color32 = Color32::from_rgb(255, 150, 120);
const BAR: Color32 = Color32::from_rgb(88, 90, 92);
/// Darker than the sheet, so that the buttons stand out.
const BUTTON: Color32 = Color32::from_rgb(62, 64, 66);
const EDGE: Color32 = Color32::from_rgb(150, 152, 154);
const INSET: Color32 = Color32::from_rgb(184, 186, 186);
const INK: Color32 = Color32::from_rgb(18, 18, 18);
const CHOSEN: Color32 = Color32::from_rgb(250, 228, 0);

/// Translations of the texts the panels share, and of everything `tmf-place` says.
pub fn add_texts(catalog: &mut Catalog, lang: &str) {
    catalog.add_missing(tmf_place::text::texts(lang));
    catalog.add_missing(texts(lang));
    // Of the client's own menu texts only the names of the items: the others would reach texts of the editor.
    let own = tmf_menu::screens::own_texts(lang).iter().filter(|(id, _)| id.starts_with("|Modes|"));
    catalog.add_missing(&own.copied().collect::<Vec<_>>());
}

/// The game's catalogue with these texts, for a window of its own.
pub fn catalog(packs: Option<&std::path::Path>, lang: &str) -> Catalog {
    let mo = packs.and_then(|p| tmf_paths::resolve_ci(&tmf_paths::game_dir_of(p), &format!("GameData/Translations/{lang}/{lang}.mo")));
    let mut c = mo.and_then(|p| Catalog::load(&p)).unwrap_or_default();
    add_texts(&mut c, lang);
    c
}

fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    if lang == "de" { GERMAN } else { &[] }
}

const GERMAN: &[(&str, &str)] = &[
    ("|Place|Objects", "Objekte"),
    ("|Place|Undo", "Zurück"),
    ("|Place|Redo", "Vor"),
    ("|Place|Check", "Prüfen"),
    ("|Place|Done", "Fertig"),
    ("|Place|All", "Alle"),
    ("|Place|None", "Keine"),
    ("|Place|Show", "Zeigen"),
    ("|Place|Delete them", "Löschen"),
    ("|Place|Test drive", "Testfahrt"),
    ("|Place|Players", "Spieler"),
    ("|Place|Boxes", "Boxen"),
    ("|Place|Channel", "Kanal"),
    ("|Place|Height", "Höhe"),
    ("Width without road edges", "Breite ohne Straßenrand"),
    ("Cars needed", "Nötige Autos"),
    ("Open while held", "Offen, solange belegt"),
    ("Stays open", "Bleibt offen"),
    ("12 start places behind the start", "12 Startplätze hinter dem Start"),
    ("Items in the boxes", "Items in den Boxen"),
    ("Without any the boxes stay empty.", "Ohne eines bleiben die Boxen leer."),
    ("Cars hit each other", "Autos stoßen zusammen"),
    ("Nothing to complain about", "Nichts zu beanstanden"),
    ("No ground under these objects any more", "Diese Objekte haben keinen Boden mehr"),
    ("and %1 more", "und %1 weitere"),
    (
        "They stay where they are until you move or delete them. Undoing the change of the blocks brings the ground back.",
        "Sie bleiben, wo sie sind, bis du sie verschiebst oder löschst. Wird die Änderung an den Blöcken rückgängig gemacht, ist der Boden wieder da.",
    ),
    (
        "The objects of this track were written by another version and cannot be changed here. They stay in the track as they are.",
        "Die Objekte dieser Strecke stammen aus einer anderen Version und lassen sich hier nicht ändern. Sie bleiben unverändert in der Strecke.",
    ),
    ("Not saved. %1", "Nicht gespeichert. %1"),
    ("The track needs a start and a finish first.", "Die Strecke braucht zuerst Start und Ziel."),
    (
        "The track is still being prepared. Try again in a moment.",
        "Die Strecke wird noch vorbereitet. Versuch es gleich noch einmal.",
    ),
    ("The objects of this track are edited in the \"OpenTMF\" editor.", "Die Objekte dieser Strecke bearbeitet der Editor „OpenTMF“."),
    ("The author time is driven without the objects of the track.", "Die Autorenzeit wird ohne die Objekte der Strecke gefahren."),
];

/// Msgids of the race display (`tmf_menu::screens::own_texts`).
pub fn item_name(i: Item) -> &'static str {
    match i {
        Item::Boost => "|Modes|Boost",
        Item::Clamp => "|Modes|Brake trap",
        Item::Shield => "|Modes|Shield",
        Item::Tracer => "|Modes|Tracer",
        Item::Dart => "|Modes|Dart",
        Item::Comet => "|Modes|Comet",
        Item::Oil => "|Modes|Oil slick",
        Item::Surge => "|Modes|Surge",
        Item::Volley => "|Modes|Volley",
        Item::Recoil => "|Modes|Recoil",
        Item::Winch => "|Modes|Winch",
        Item::Fence => "|Modes|Fence",
    }
}

/// What the widgets draw with.
pub struct Kit<'a> {
    pub orig: Option<&'a mut OrigUi>,
    pub tr: &'a Catalog,
}

impl Kit<'_> {
    pub fn t(&self, msgid: &str) -> String {
        self.tr.tr(msgid).to_string()
    }

    pub fn say(&self, text: &Text) -> String {
        text.show(&|id| self.t(id))
    }

    fn write(&mut self, painter: &egui::Painter, text: &str, left_centre: Pos2, size: f32, colour: Color32) {
        let drawn = self.orig.as_deref_mut().and_then(|o| o.text(painter, text, left_centre, size, 0.85, colour, false));
        if drawn.is_none() {
            painter.text(left_centre, Align2::LEFT_CENTER, text, FontId::proportional(size), colour);
        }
    }

    pub fn heading(&mut self, ui: &mut Ui, shown: &str) {
        ui.add_space(6.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        let inside = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        self.write(&inside, shown, r.left_center(), 15.0, CHOSEN);
    }

    pub fn title(&mut self, ui: &mut Ui, msgid: &str) {
        let shown = self.t(msgid);
        self.heading(ui, &shown);
    }

    pub fn hint(&mut self, ui: &mut Ui, msgid: &str) {
        let shown = self.t(msgid);
        self.label(ui, &shown, Color32::WHITE);
    }

    /// Wrapped text in the menus' font.
    pub fn label(&mut self, ui: &mut Ui, shown: &str, colour: Color32) -> egui::Response {
        const SIZE: f32 = 12.0;
        let width = if ui.layout().is_horizontal() { f32::INFINITY } else { ui.available_width() };
        let (mut lines, mut widest) = (vec![String::new()], 0.0f32);
        for word in shown.split(' ') {
            let line = lines.last_mut().expect("starts with one");
            let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && self.width(ui, &longer, SIZE) > width {
                lines.push(word.to_string());
            } else {
                *line = longer;
            }
        }
        for l in &lines {
            widest = widest.max(self.width(ui, l, SIZE));
        }
        let step = SIZE + 2.0;
        let (r, response) = ui.allocate_exact_size(vec2(widest.min(width), step * lines.len() as f32), Sense::click());
        for (i, l) in lines.iter().enumerate() {
            self.write(ui.painter(), l, r.left_top() + vec2(0.0, step * (i as f32 + 0.5)), SIZE, colour);
        }
        response
    }

    fn width(&mut self, ui: &Ui, text: &str, size: f32) -> f32 {
        let unseen = ui.painter().with_clip_rect(Rect::NOTHING);
        let drawn = self.orig.as_deref_mut().and_then(|o| o.text(&unseen, text, Pos2::ZERO, size, 0.85, Color32::TRANSPARENT, false));
        drawn.unwrap_or_else(|| ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(size), Color32::WHITE).size().x)
    }

    /// `on`: drawn as chosen.
    pub fn button(&mut self, ui: &mut Ui, msgid: &str, on: bool, width: f32) -> bool {
        let shown = self.t(msgid);
        self.raw_button(ui, &shown, on, width)
    }

    pub fn raw_button(&mut self, ui: &mut Ui, shown: &str, on: bool, width: f32) -> bool {
        let (r, resp) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
        let fill = if on { CHOSEN } else if resp.hovered() { INSET } else { BUTTON };
        ui.painter().rect_filled(r, 2.0, EDGE);
        ui.painter().rect_filled(r.shrink(1.0), 2.0, fill);
        let inside = ui.painter().with_clip_rect(r.shrink(2.0).intersect(ui.clip_rect()));
        let ink = if on || resp.hovered() { INK } else { Color32::WHITE };
        self.write(&inside, shown, r.left_center() + vec2(8.0, 0.0), 14.0, ink);
        // Narrow buttons cut long words.
        let cut = shown.chars().count() as f32 * 7.0 > width;
        if cut { resp.on_hover_text(shown).clicked() } else { resp.clicked() }
    }

    /// Buttons side by side; the number of the clicked one.
    pub fn row(&mut self, ui: &mut Ui, msgids: &[&str], on: impl Fn(usize) -> bool) -> Option<usize> {
        let gap = ui.spacing().item_spacing.x;
        let width = (ui.available_width() - gap * (msgids.len() as f32 - 1.0)) / msgids.len().max(1) as f32;
        let mut hit = None;
        ui.horizontal(|ui| {
            for (i, n) in msgids.iter().enumerate() {
                if self.button(ui, n, on(i), width) {
                    hit = Some(i);
                }
            }
        });
        hit
    }

    /// Settings of the tool in the hand; `true`: places behind the start are wanted.
    pub fn options(&mut self, ui: &mut Ui, placer: &mut Placer) -> bool {
        let tool = placer.tool();
        let s = &mut placer.sizes;
        let mut number = |ui: &mut Ui, msgid: &str, v: &mut f32, most: f32| {
            ui.horizontal(|ui| {
                self.hint(ui, msgid);
                ui.add(egui::DragValue::new(v).speed(0.2).range(1.0..=most).max_decimals(1));
            });
        };
        match tool {
            Tool::Finish | Tool::Checkpoint | Tool::Gate => {
                number(ui, "Width without road edges", &mut s.width, 200.0);
                number(ui, "|Place|Height", &mut s.height, 50.0);
            }
            Tool::BoxRow => {
                ui.horizontal(|ui| {
                    self.hint(ui, "|Place|Boxes");
                    ui.add(egui::DragValue::new(&mut s.boxes).range(1..=16));
                });
            }
            _ => {}
        }
        if matches!(tool, Tool::Plate | Tool::Gate | Tool::Join) {
            ui.horizontal(|ui| {
                self.hint(ui, "|Place|Channel");
                ui.add(egui::DragValue::new(&mut s.channel).range(0..=MAX_CHANNEL));
            });
        }
        if tool == Tool::Plate {
            ui.horizontal(|ui| {
                self.hint(ui, "Cars needed");
                ui.add(egui::DragValue::new(&mut s.cars).range(1..=MAX_CARS));
            });
            match self.row(ui, &["Open while held", "Stays open"], |i| (s.press == Press::Latch) == (i == 1)) {
                Some(0) => s.press = Press::Hold,
                Some(_) => s.press = Press::Latch,
                None => {}
            }
        }
        matches!(tool, Tool::Grid | Tool::Start) && self.button(ui, "12 start places behind the start", false, WIDTH)
    }

    /// Which items come out of the boxes; `Some` with another choice.
    pub fn items(&mut self, ui: &mut Ui, now: ItemSet) -> Option<ItemSet> {
        let mut new = now;
        self.title(ui, "Items in the boxes");
        for group in Item::ALL.chunks(3) {
            let names: Vec<&str> = group.iter().map(|i| item_name(*i)).collect();
            if let Some(i) = self.row(ui, &names, |i| now.has(group[i])) {
                new = without(now, group[i]);
                if new == now {
                    new = now.with(group[i]);
                }
            }
        }
        match self.row(ui, &["|Place|All", "|Place|None"], |_| false) {
            Some(0) => new = ItemSet::ALL,
            Some(_) => new = ItemSet::NONE,
            None => {}
        }
        if now.is_empty() {
            self.hint(ui, "Without any the boxes stay empty.");
        }
        (new != now).then_some(new)
    }

    /// The findings; the number of the thing to look at.
    pub fn problems(&mut self, ui: &mut Ui, all: &[Problem]) -> Option<usize> {
        self.title(ui, if all.is_empty() { "Nothing to complain about" } else { "|Place|Check" });
        let mut hit = None;
        for p in all {
            let text = self.say(&p.text);
            if self.label(ui, &text, if p.stops { BAD } else { Color32::WHITE }).clicked() {
                hit = p.item;
            }
        }
        hit
    }
}

/// Whether the choice of the items matters: a box stands on the track or is about to.
pub fn has_boxes(placer: &Placer) -> bool {
    let boxed = |i: &tmf_place::Item| matches!(i, tmf_place::Item::Object(tmf_modes::objects::Object::ItemBox { .. }));
    matches!(placer.tool(), Tool::ItemBox | Tool::BoxRow) || placer.plan.items().iter().any(boxed)
}

fn without(set: ItemSet, item: Item) -> ItemSet {
    set.iter().filter(|i| *i != item).fold(ItemSet::NONE, ItemSet::with)
}

/// The sheet all of them lie on, in the colours of the bar; its rectangle belongs to the panel, not to the scene behind it.
pub fn sheet(ctx: &egui::Context, id: &str, at: Pos2, height: f32, content: impl FnOnce(&mut Ui)) -> Rect {
    let area = egui::Area::new(egui::Id::unique(id)).fade_in(false).fixed_pos(at);
    let shown = area.show(ctx, |ui| {
        egui::Frame::new().fill(BAR).stroke(egui::Stroke::new(2.0, EDGE)).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_width(WIDTH);
            // An area offers its content only the size of the frame before: without this a sheet that was short once,
            // or for a short text, never grows again.
            ui.set_max_height(height);
            egui::ScrollArea::vertical().max_height(height).show(ui, content);
        });
    });
    shown.response.rect
}

/// Numbers and names over the things, at window points.
pub fn labels(ui: &Ui, all: &[(Pos2, String)]) {
    for (p, text) in all {
        ui.painter().text(*p + vec2(1.0, 1.0), Align2::CENTER_CENTER, text, FontId::proportional(15.0), Color32::BLACK);
        ui.painter().text(*p, Align2::CENTER_CENTER, text, FontId::proportional(15.0), Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_grows_with_its_content() {
        let ctx = egui::Context::default();
        let frame = |rows: usize| {
            let mut r = Rect::NOTHING;
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 700.0))), ..Default::default() };
            let mut full = ctx.run_ui(raw, |ui| {
                r = sheet(ui.ctx(), "sheet", Pos2::new(8.0, 8.0), 600.0, |ui| (0..rows).for_each(|_| _ = ui.allocate_exact_size(vec2(100.0, 20.0), Sense::hover())));
            });
            full.textures_delta.clear();
            r.height()
        };
        let short = frame(1).min(frame(1));
        frame(20);
        let long = frame(20);
        assert!(short < 60.0 && long > 20.0 * 20.0, "{short} {long}");
        frame(100);
        assert!((600.0..=630.0).contains(&frame(100)), "no higher than asked for");
        frame(1);
        assert_eq!(frame(1), short);
    }

    #[test]
    fn every_shared_text_has_a_translation() {
        let mut c = Catalog::default();
        add_texts(&mut c, "de");
        for source in [include_str!("panel.rs"), include_str!("placing.rs"), include_str!("placing_ui.rs")] {
            let code = source.split("#[cfg(test)]").next().unwrap_or("");
            for id in code.split("\"|Place|").skip(1).filter_map(|s| s.split('"').next()).map(|s| format!("|Place|{s}")) {
                assert!(c.knows(&id), "{id}");
            }
            for id in code.split("Text::new(\"").skip(1).filter_map(|s| s.split('"').next()) {
                assert!(c.knows(id), "{id}");
            }
        }
        assert!(Item::ALL.into_iter().all(|i| c.knows(item_name(i))));
        assert!(GERMAN.iter().all(|(k, v)| k.matches("%1").count() == v.matches("%1").count()));
    }

    #[test]
    fn items_go_in_and_out_of_the_set() {
        let set = without(ItemSet::ALL, Item::Oil);
        assert!(!set.has(Item::Oil) && set.has(Item::Boost) && set.with(Item::Oil) == ItemSet::ALL);
        assert_eq!(without(set, Item::Oil), set);
    }
}
