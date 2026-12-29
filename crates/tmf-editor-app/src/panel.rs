//! Widgets of the added panels (placing objects here, the 3D track workshop of the client): flat like the editor's bar
//! without its textures, words in the menus' font where the game's files are there. An own addition, a draft: the
//! original has no such panels to compare with.
//!
//! Buttons, rows, titles and hints take the English text and translate it; headings and raw buttons take what is shown.

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Ui, vec2};
use tmf_menu::scene::Catalog;
use tmf_modes::football::arena::Size;
use tmf_modes::items::{Item, ItemSet};
use tmf_modes::machines::Lift;
use tmf_modes::doorway::{ANY_CAR, MOST_ROOM, Opens};
use tmf_modes::objects::{Call, GATE_SIZES, GateKind, JUMP_SPEEDS, LIFT_SPEEDS, MAX_CARS, MAX_CHANNEL, MAX_WAY, Object, Press, Spot};
use tmf_modes::rule::{Condition, MAX_CHECKPOINT, MAX_CONDITIONS, MAX_KMH, MAX_TICKS, MIN_BEAT, Rule, Stay, What};
use tmf_place::{Placer, Problem, Sizes, Text, Tool};

use crate::orig::OrigUi;

pub const WIDTH: f32 = 300.0;
pub const BAD: Color32 = Color32::from_rgb(255, 150, 120);
const BAR: Color32 = Color32::from_rgb(88, 90, 92);
/// Darker than the sheet, so that the buttons stand out.
const BUTTON: Color32 = Color32::from_rgb(62, 64, 66);
const EDGE: Color32 = Color32::from_rgb(150, 152, 154);
const INSET: Color32 = Color32::from_rgb(184, 186, 186);
const INK: Color32 = Color32::from_rgb(18, 18, 18);
pub(crate) const CHOSEN: Color32 = Color32::from_rgb(250, 228, 0);

/// Translations of the texts the panels share, and of everything `tmf-place` says.
pub fn add_texts(catalog: &mut Catalog, lang: &str) {
    catalog.add_missing(tmf_place::text::texts(lang));
    catalog.add_missing(texts(lang));
    catalog.add_missing(crate::pieces_ui::texts(lang));
    catalog.add_missing(crate::cutting_ui::texts(lang));
    catalog.add_missing(crate::tunneling_ui::texts(lang));
    catalog.add_missing(crate::cubes::texts(lang));
    catalog.add_missing(crate::device_panel::texts(lang));
    catalog.add_missing(crate::toolbox::texts(lang));
    if lang == "de" {
        catalog.add_missing(crate::keys::GERMAN);
    }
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

/// Told when a track on open ground is saved.
pub const OPEN_GROUND_NOTE: &str = "Saved. This track is only for OpenTMF:\nthe original game and TMX cannot use it.";

const GERMAN: &[(&str, &str)] = &[
    (OPEN_GROUND_NOTE, "Gespeichert. Diese Strecke geht nur in OpenTMF:\nDas Originalspiel und TMX können sie nicht nutzen."),
    ("|Place|Objects", "OpenTMF"),
    ("|Place|Kart", "Kart"),
    ("|Place|Gates and switches", "Tore, Schalter"),
    ("|Place|Moving parts", "Bewegliches"),
    ("|Place|Portals", "Portale"),
    ("|Place|Turn left", "Links"),
    ("|Place|Turn right", "Rechts"),
    ("Turns by 5 degrees, with Shift by 45", "Dreht um 5 Grad, mit Umschalt um 45"),
    ("|Place|Narrower", "Schmaler"),
    ("|Place|Wider", "Breiter"),
    ("Changes the width by one metre", "Ändert die Breite um einen Meter"),
    ("|Place|Earlier", "Früher"),
    ("|Place|Later", "Später"),
    ("Changes the place in the start order", "Ändert den Platz in der Startreihenfolge"),
    ("|Place|Delete", "Löschen"),
    ("Takes the object off the track", "Nimmt das Objekt von der Strecke"),
    ("|Place|Whole track", "Ganze Strecke"),
    ("The objects of this track stay as they are. Add their add-on in the launcher to change them.", "Die Objekte dieser Strecke bleiben, wie sie sind. Zum Ändern im Launcher die Erweiterung dazu hinzufügen."),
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
    ("|Place|Width", "Breite"),
    ("|Place|Bars", "Gitter"),
    ("|Place|Sliding gate", "Schiebetor"),
    ("|Place|Rolling gate", "Rolltor"),
    ("|Place|Round gate", "Rundes Tor"),
    ("|Place|Conditions", "Bedingungen"),
    ("|Place|Opens", "Öffnet"),
    ("|Place|For a car near it", "Auto davor"),
    ("|Place|By conditions", "Bedingungen"),
    ("|Place|Stays open", "Bleibt offen"),
    ("|Place|Area wide", "Bereich breit"),
    ("|Place|In front", "Davor"),
    ("|Place|Behind", "Dahinter"),
    ("Speed and cars count in the marked area.", "Tempo und Autos zählen im markierten Bereich."),
    ("It opens when a plate, switch or meeting point turns this channel on.", "Es öffnet, wenn eine Platte, ein Schalter oder ein Treffpunkt diesen Kanal einschaltet."),
    ("|Place|All must hold", "Alle erfüllt"),
    ("|Place|One is enough", "Eine genügt"),
    ("|Place|Then on", "Danach an"),
    ("|Place|Only while true", "Nur solange"),
    ("|Place|For a time", "Eine Zeit"),
    ("|Place|For good", "Dauerhaft"),
    ("|Place|not", "nicht"),
    ("|Place|Add", "Hinzufügen"),
    ("|Place|Channel on", "Kanal an"),
    ("|Place|Speed", "Tempo"),
    ("|Place|Cars here", "Autos hier"),
    ("|Place|From time", "Ab Zeit"),
    ("|Place|Until time", "Bis Zeit"),
    ("|Place|Rhythm", "Im Takt"),
    ("Speed and cars count on the area of the switch.", "Tempo und Autos zählen auf der Fläche des Schalters."),
    ("|Place|Way", "Weg"),
    ("|Place|Push", "Stoß (m/s)"),
    ("|Place|Up", "Hoch"),
    ("|Place|Ahead", "Vor"),
    ("|Place|Left", "Links"),
    ("|Place|By channel", "Über Kanal"),
    ("Seconds at the far end", "Sekunden am anderen Ende"),
    ("Seconds at home", "Sekunden zu Hause"),
    ("The way takes %1 s, that is part of these times.", "Der Weg dauert %1 s, das gehört zu diesen Zeiten."),
    ("The way takes %1 s.", "Der Weg dauert %1 s."),
    ("Open while held", "Offen, solange belegt"),
    ("Stays open", "Bleibt offen"),
    ("12 start places behind the start", "12 Startplätze hinter dem Start"),
    ("Items in the boxes", "Items in den Boxen"),
    ("Without any the boxes stay empty.", "Ohne eines bleiben die Boxen leer."),
    ("Cars hit each other", "Autos stoßen zusammen"),
    ("Drivers place portals", "Fahrer setzen Portale"),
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
    ("This track can only be validated in the editor of the game window.", "Diese Strecke lässt sich nur im Editor des Spielfensters validieren."),
    ("|Region|Paste", "Einfügen"),
    ("|Region|Fill", "Füllen"),
    ("|Region|Replace", "Ersetzen"),
    ("|Region|Mirror", "Spiegeln"),
    ("Hangs what you copied at the cursor; a click sets it", "Hängt das Kopierte an den Cursor; ein Klick setzt es"),
    ("|Region|Taller", "Höher"),
    ("|Region|Lower", "Flacher"),
    ("Takes one more level into the area", "Nimmt eine Ebene mehr in den Bereich"),
    ("Leaves the top level out of the area", "Lässt die oberste Ebene weg"),
    ("Puts the chosen block into every free cell of the area", "Setzt den gewählten Block in jedes freie Feld des Bereichs"),
    ("Swaps all blocks of one kind for the chosen block", "Tauscht alle Blöcke einer Sorte gegen den gewählten Block"),
    ("Takes all blocks out of the area", "Nimmt alle Blöcke aus dem Bereich"),
    ("Remembers the blocks of the area", "Merkt sich die Blöcke des Bereichs"),
    ("Remembers the blocks and takes them away", "Merkt sich die Blöcke und nimmt sie weg"),
    ("Takes the blocks to another place", "Bringt die Blöcke an eine andere Stelle"),
    ("Turns the area by a quarter", "Dreht den Bereich um eine Vierteldrehung"),
    ("Swaps left and right as you see it", "Tauscht links und rechts, so wie du es siehst"),
    ("Fill with: %1 (up to %2)", "Füllen mit: %1 (bis zu %2)"),
    ("Green: %1 are set", "Grün: %1 werden gesetzt"),
    ("Yellow: %1 take the place of others", "Gelb: %1 ersetzen, was dort steht"),
    ("Red: %1 are left out", "Rot: %1 werden weggelassen"),
    ("Set: %1, replaced: %2, left out: %3", "Gesetzt: %1, ersetzt: %2, weggelassen: %3"),
    ("%1 blocks do not fit, moving is all or none", "%1 Blöcke passen nicht, verschoben wird alles oder nichts"),
    ("Choose a block below to fill with", "Zum Füllen unten einen Block auswählen"),
    ("Place up to %1 blocks?", "Bis zu %1 Blöcke setzen?"),
    ("|Region|Yes, fill", "Ja, füllen"),
    ("|Region|No", "Nein"),
    ("No mirror image, left as they are: %1", "Ohne Spiegelbild, unverändert: %1"),
    ("the same block is there already", "dort steht dieser Block schon"),
    ("no block selected", "kein Block gewählt"),
    ("this block cannot stand for another", "dieser Block kann keinen anderen ersetzen"),
    ("the block fits nowhere in the area", "der Block passt nirgends in den Bereich"),
    ("the models are still loading", "die Modelle werden noch geladen"),
    ("|Region|Empty", "Leeren"),
    ("|Region|Copy", "Kopieren"),
    ("|Region|Cut", "Ausschneiden"),
    ("|Region|Move", "Verschieben"),
    ("|Region|Turn", "Drehen"),
    ("%1 x %2 x %3 cells", "%1 x %2 x %3 Felder"),
    ("%1 x %2 x %3 cells, %4 blocks", "%1 x %2 x %3 Felder, %4 Blöcke"),
    ("%1 objects and free pieces go with them", "%1 Objekte und freie Teile gehen mit"),
    ("%1 blocks reach out and stay", "%1 Blöcke ragen heraus und bleiben"),
    ("Replace which block?", "Welchen Block ersetzen?"),
    ("%1 blocks done, %2 left out", "%1 Blöcke erledigt, %2 ausgelassen"),
    ("Not possible: %1", "Geht nicht: %1"),
];

/// Msgids of the race display (`tmf_menu::screens::own_texts`).
pub fn item_name(i: Item) -> &'static str {
    i.name()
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

    /// One line; a path too long for it loses its first folders, the whole one shows under the pointer.
    pub fn path(&mut self, ui: &mut Ui, shown: &str, colour: Color32) {
        let (mut rest, mut line) = (shown, shown.to_string());
        while self.width(ui, &line, 12.0) > ui.available_width() {
            let Some((_, r)) = rest.split_once(std::path::MAIN_SEPARATOR) else { break };
            (rest, line) = (r, format!("...{}{r}", std::path::MAIN_SEPARATOR));
        }
        self.label(ui, &line, colour).on_hover_text(shown);
    }

    fn width(&mut self, ui: &Ui, text: &str, size: f32) -> f32 {
        let unseen = ui.painter().with_clip_rect(Rect::NOTHING);
        let drawn = self.orig.as_deref_mut().and_then(|o| o.text(&unseen, text, Pos2::ZERO, size, 0.85, Color32::TRANSPARENT, false));
        drawn.unwrap_or_else(|| ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(size), Color32::WHITE).size().x)
    }

    /// For the script commands: where a button is, by its English name.
    pub(crate) fn note_spot(&self, ui: &Ui, name: &str, r: Rect) {
        if crate::script::watched() {
            crate::script::note_spot(name, r.intersect(ui.clip_rect()), ui.ctx().pixels_per_point());
        }
    }

    /// What the next click does, on a band of its own.
    pub fn band(&mut self, ui: &mut Ui, shown: &str) {
        egui::Frame::new().fill(BUTTON).corner_radius(3.0).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.label(ui, shown, CHOSEN);
        });
    }

    /// A line that opens and closes what stands below it; `now`: what is chosen there.
    pub fn fold(&mut self, ui: &mut Ui, msgid: &str, now: &str) -> bool {
        let id = ui.scope_id().with(("fold", msgid));
        let mut open = ui.data(|d| d.get_temp(id).unwrap_or(false));
        if self.fold_line(ui, msgid, now, open) {
            open = !open;
            ui.data_mut(|d| d.insert_temp(id, open));
        }
        open
    }

    /// The line alone; `true`: clicked.
    pub fn fold_line(&mut self, ui: &mut Ui, msgid: &str, now: &str, open: bool) -> bool {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
        self.note_spot(ui, msgid, r);
        let ink = button_back(ui, r, false, true, resp.hovered());
        let inside = ui.painter().with_clip_rect(r.shrink(2.0).intersect(ui.clip_rect()));
        let name = self.t(msgid);
        self.write(&inside, &name, r.left_center() + vec2(8.0, 0.0), 14.0, ink);
        let wide = self.width(ui, now, 14.0);
        self.write(&inside, now, r.right_center() - vec2(24.0 + wide, 0.0), 14.0, if resp.hovered() { INK } else { CHOSEN });
        let c = r.right_center() - vec2(12.0, 0.0);
        let d = if open { -4.0 } else { 4.0 };
        let tip = vec![c + vec2(-5.0, -d * 0.5), c + vec2(5.0, -d * 0.5), c + vec2(0.0, d)];
        inside.add(egui::Shape::convex_polygon(tip, ink, egui::Stroke::NONE));
        resp.clicked()
    }

    /// `on`: drawn as chosen.
    pub fn button(&mut self, ui: &mut Ui, msgid: &str, on: bool, width: f32) -> bool {
        let shown = self.t(msgid);
        let at = ui.cursor().min;
        self.note_spot(ui, msgid, Rect::from_min_size(at, vec2(width, 24.0)));
        self.raw_button(ui, &shown, on, width)
    }

    pub fn raw_button(&mut self, ui: &mut Ui, shown: &str, on: bool, width: f32) -> bool {
        let (r, resp) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
        let ink = button_back(ui, r, on, true, resp.hovered());
        let inside = ui.painter().with_clip_rect(r.shrink(2.0).intersect(ui.clip_rect()));
        let wide = self.width(ui, shown, 14.0);
        let size = (14.0 * (width - 12.0) / wide.max(1.0)).clamp(10.0, 14.0);
        self.write(&inside, shown, r.left_center() + vec2(if size < 14.0 { 6.0 } else { 8.0 }, 0.0), size, ink);
        if wide * size > 14.0 * (width - 8.0) { resp.on_hover_text(shown).clicked() } else { resp.clicked() }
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

    /// Settings of the tool in the hand or of the selected thing ([`Placer::edited`]); `true`: places behind the start
    /// are wanted.
    pub fn options(&mut self, ui: &mut Ui, placer: &mut Placer) -> bool {
        let picked = placer.picked().filter(|_| placer.tool() == Tool::Select);
        let (tool, mut sizes) = picked.unwrap_or((placer.tool(), placer.sizes));
        let s = &mut sizes;
        let mut metres = |ui: &mut Ui, msgid: &str, v: &mut f32, most: f32| {
            ui.horizontal(|ui| {
                self.hint(ui, msgid);
                number(ui, v, 0.5, 1.0..=most, |d| d.speed(0.2).max_decimals(1));
            });
        };
        match tool {
            Tool::Finish | Tool::Checkpoint | Tool::Gate => {
                let most = if tool == Tool::Gate && s.kind.moves() { [*GATE_SIZES.end(); 2] } else { [200.0, 50.0] };
                metres(ui, if picked.is_some() { "|Place|Width" } else { "Width without road edges" }, &mut s.width, most[0]);
                metres(ui, "|Place|Height", &mut s.height, most[1]);
            }
            Tool::BoxRow => {
                ui.horizontal(|ui| {
                    self.hint(ui, "|Place|Boxes");
                    number(ui, &mut s.boxes, 1.0, 1..=16, |d| d);
                });
            }
            _ => {}
        }
        if tool == Tool::Gate && (placer.moving_gates || s.kind.moves()) {
            for (names, first) in [(["|Place|Bars", "|Place|Sliding gate"], 0), (["|Place|Rolling gate", "|Place|Round gate"], 2)] {
                if let Some(i) = self.row(ui, &names, |i| GateKind::ALL[first + i] == s.kind) {
                    s.kind = GateKind::ALL[first + i];
                }
            }
        }
        if tool == Tool::Pitch
            && let Some(i) = self.row(ui, &["|Place|Small", "|Place|Large"], |i| Size::ALL[i] == s.arena)
        {
            s.arena = Size::ALL[i];
        }
        if tool == Tool::Lift {
            self.lift(ui, s);
        }
        if tool == Tool::Jump {
            self.title(ui, "|Place|Push");
            let most = *JUMP_SPEEDS.end();
            self.three(ui, &mut s.push, most);
        }
        crate::device_panel::options(self, ui, tool, s, picked.is_some());
        let own = tool == Tool::Gate && (placer.moving_gates || s.opens.is_some());
        if own {
            self.opens(ui, &mut s.opens, &mut s.channel, s.width);
        }
        if !own && matches!(tool, Tool::Plate | Tool::Gate | Tool::Join | Tool::Switch) || tool == Tool::Tower && s.stops || tool == Tool::Lift && matches!(s.call, Call::Channel(_)) {
            ui.horizontal(|ui| {
                self.hint(ui, "|Place|Channel");
                number(ui, &mut s.channel, 1.0, 0..=MAX_CHANNEL, |d| d);
            });
        }
        if tool == Tool::Plate {
            ui.horizontal(|ui| {
                self.hint(ui, "Cars needed");
                number(ui, &mut s.cars, 1.0, 1..=MAX_CARS, |d| d);
            });
            match self.row(ui, &["Open while held", "Stays open"], |i| (s.press == Press::Latch) == (i == 1)) {
                Some(0) => s.press = Press::Hold,
                Some(_) => s.press = Press::Latch,
                None => {}
            }
        }
        if tool == Tool::Switch {
            self.conditions(ui, &mut s.rule, "Speed and cars count on the area of the switch.");
            self.stays(ui, &mut s.rule, "|Place|Then on");
        }
        if picked.is_none() {
            placer.sizes = sizes;
        } else if picked.is_some_and(|(_, old)| old != sizes) {
            placer.adjust(&sizes);
        }
        matches!(tool, Tool::Grid | Tool::Start) && self.button(ui, "12 start places behind the start", false, WIDTH)
    }

    /// To the left, up and ahead.
    fn three(&mut self, ui: &mut Ui, v: &mut [f32; 3], most: f32) {
        ui.horizontal(|ui| {
            for (name, i) in [("|Place|Up", 1), ("|Place|Ahead", 2), ("|Place|Left", 0)] {
                self.hint(ui, name);
                number(ui, &mut v[i], 0.5, -most..=most, |d| d.speed(0.1).max_decimals(1));
            }
        });
    }

    fn lift(&mut self, ui: &mut Ui, s: &mut Sizes) {
        self.title(ui, "|Place|Way");
        self.three(ui, &mut s.way, MAX_WAY);
        ui.horizontal(|ui| {
            self.hint(ui, "|Place|Speed");
            number(ui, &mut s.speed, 0.5, LIFT_SPEEDS, |d| d.speed(0.1).max_decimals(1).suffix(" m/s"));
        });
        let beat = matches!(s.call, Call::Beat { .. });
        match self.row(ui, &["|Place|By channel", "|Place|Rhythm"], |i| beat == (i == 1)) {
            Some(0) => s.call = Call::Channel(s.channel),
            Some(_) if !beat => s.call = Call::Beat { on: 500, off: 500 },
            _ => {}
        }
        let of = Object::Lift { spot: Spot::default(), width: 8.0, depth: 8.0, way: s.way, speed: s.speed, call: s.call };
        let takes = Lift::of(&of).map(|l| format!("{:.1}", l.ticks() as f32 / 100.0));
        if let Call::Beat { on, off } = &mut s.call {
            ui.horizontal(|ui| {
                self.hint(ui, "Seconds at the far end");
                seconds(ui, on, MIN_BEAT);
            });
            ui.horizontal(|ui| {
                self.hint(ui, "Seconds at home");
                seconds(ui, off, MIN_BEAT);
            });
        }
        if let Some(t) = takes.filter(|_| of.check().is_ok()) {
            let text = if beat { Text::new("The way takes %1 s, that is part of these times.") } else { Text::new("The way takes %1 s.") };
            let shown = self.say(&text.with(t));
            self.label(ui, &shown, Color32::WHITE);
        }
    }

    /// What opens a gate: a car near it, conditions of its own, or its channel. `width`: of the gate.
    pub fn opens(&mut self, ui: &mut Ui, opens: &mut Option<Opens>, channel: &mut u8, width: f32) {
        self.title(ui, "|Place|Opens");
        let now = match opens {
            Some(o) if o.for_cars() => 0,
            Some(_) => 1,
            None => 2,
        };
        let names = ["|Place|For a car near it", "|Place|By conditions", "|Place|By channel"];
        if let Some(i) = self.row(ui, &names, |i| i == now).filter(|i| *i != now) {
            let area = opens.map_or([Opens::AREA[0].max((1.5 * width).round()), Opens::AREA[1], Opens::AREA[2]], |o| o.area);
            let stay = opens.map_or(Stay::For(0), |o| o.rule.stay);
            // Its first condition is another one than that of the button beside it.
            let first = [ANY_CAR, Condition::is(What::Speed { least: 100, most: MAX_KMH })];
            *opens = first.get(i).and_then(|c| Rule::new(false, stay, &[*c]).ok()).map(|rule| Opens { area, rule });
        }
        let Some(o) = opens else {
            ui.horizontal(|ui| {
                self.hint(ui, "|Place|Channel");
                number(ui, channel, 1.0, 0..=MAX_CHANNEL, |d| d);
            });
            return self.hint(ui, "It opens when a plate, switch or meeting point turns this channel on.");
        };
        if !o.for_cars() {
            self.conditions(ui, &mut o.rule, "Speed and cars count in the marked area.");
        }
        self.stays(ui, &mut o.rule, "|Place|Stays open");
        if o.rule.uses_area() {
            for (name, i, least) in [("|Place|Area wide", 0, 1.0), ("|Place|In front", 1, 1.0), ("|Place|Behind", 2, 0.0)] {
                ui.horizontal(|ui| {
                    self.hint(ui, name);
                    number(ui, &mut o.area[i], 0.5, least..=MOST_ROOM, |d| d.speed(0.2).max_decimals(1).suffix(" m"));
                });
            }
        }
    }

    /// Each on a line of its own; `where_counted` is shown where cars on an area count.
    fn conditions(&mut self, ui: &mut Ui, rule: &mut Rule, where_counted: &str) {
        let (mut any, mut list) = (rule.any, rule.conditions().to_vec());
        self.title(ui, "|Place|Conditions");
        if list.len() > 1
            && let Some(i) = self.row(ui, &["|Place|All must hold", "|Place|One is enough"], |i| any == (i == 1))
        {
            any = i == 1;
        }
        let (mut gone, several) = (None, list.len() > 1);
        for (i, c) in list.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    if self.button(ui, "|Place|not", c.not, 46.0) {
                        c.not = !c.not;
                    }
                    self.hint(ui, KINDS[kind_of(c.what)].0);
                    condition(ui, &mut c.what);
                    if several && self.raw_button(ui, "x", false, 24.0) {
                        gone = Some(i);
                    }
                });
            });
        }
        if let Some(i) = gone {
            list.remove(i);
        }
        if list.len() < MAX_CONDITIONS {
            self.title(ui, "|Place|Add");
            for (row, kinds) in KINDS.chunks(4).enumerate() {
                let names: Vec<_> = kinds.iter().map(|k| k.0).collect();
                if let Some(i) = self.row(ui, &names, |_| false) {
                    list.push(Condition::is(KINDS[row * 4 + i].1));
                }
            }
        }
        if list.iter().any(|c| matches!(c.what, What::Speed { .. } | What::Cars { .. })) {
            self.hint(ui, where_counted);
        }
        if let Ok(new) = Rule::new(any, rule.stay, &list) {
            *rule = new;
        }
    }

    /// For how long after the conditions held.
    fn stays(&mut self, ui: &mut Ui, rule: &mut Rule, title: &str) {
        let mut stay = rule.stay;
        self.title(ui, title);
        let now = match stay {
            Stay::For(0) => 0,
            Stay::For(_) => 1,
            Stay::Always => 2,
        };
        if let Some(i) = self.row(ui, &["|Place|Only while true", "|Place|For a time", "|Place|For good"], |i| i == now).filter(|i| *i != now) {
            stay = [Stay::For(0), Stay::For(300), Stay::Always][i];
        }
        if let Stay::For(t @ 1..) = &mut stay {
            seconds(ui, t, 1);
        }
        rule.stay = stay;
    }

    /// Which items come out of the boxes; `Some` with another choice.
    pub fn items(&mut self, ui: &mut Ui, now: ItemSet) -> Option<ItemSet> {
        let mut new = now;
        self.title(ui, "Items in the boxes");
        // What is left over shares its row with the two buttons for all: the sheet has no room for another one.
        let (rows, rest) = Item::ALL.split_at(Item::ALL.len() / 3 * 3);
        for group in rows.chunks(3) {
            let names: Vec<&str> = group.iter().map(|i| item_name(*i)).collect();
            if let Some(i) = self.row(ui, &names, |i| now.has(group[i])) {
                new = without(now, group[i]);
                if new == now {
                    new = now.with(group[i]);
                }
            }
        }
        let names: Vec<&str> = rest.iter().map(|i| item_name(*i)).chain(["|Place|All", "|Place|None"]).collect();
        match self.row(ui, &names, |i| rest.get(i).is_some_and(|r| now.has(*r))) {
            Some(i) if i < rest.len() => new = if now.has(rest[i]) { without(now, rest[i]) } else { now.with(rest[i]) },
            Some(i) if i == rest.len() => new = ItemSet::ALL,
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

/// The face of a button; the colour of what stands on it.
pub(crate) fn button_back(ui: &Ui, r: Rect, on: bool, enabled: bool, hovered: bool) -> Color32 {
    let hovered = hovered && enabled;
    let fill = if on { CHOSEN } else if hovered { INSET } else { BUTTON };
    ui.painter().rect_filled(r, 2.0, if enabled { EDGE } else { Color32::from_gray(105) });
    ui.painter().rect_filled(r.shrink(1.0), 2.0, fill);
    if on || hovered { INK } else if enabled { Color32::WHITE } else { Color32::from_gray(125) }
}

/// The conditions of a switch, with what they start as.
const KINDS: [(&str, What); 7] = [
    ("|Place|Channel on", What::On(2)),
    ("|Place|Speed", What::Speed { least: 200, most: MAX_KMH }),
    ("|Place|Cars here", What::Cars { least: 1, most: MAX_CARS }),
    ("|Place|Checkpoint", What::Checkpoint(1)),
    ("|Place|From time", What::After(3000)),
    ("|Place|Until time", What::Before(3000)),
    ("|Place|Rhythm", What::Beat { on: 500, off: 500 }),
];

fn kind_of(w: What) -> usize {
    KINDS.iter().position(|k| std::mem::discriminant(&k.1) == std::mem::discriminant(&w)).unwrap_or_default()
}

/// A field for a number. Once clicked, the arrow keys up and down and the wheel over it change it by `step`.
pub fn number<T: egui::emath::Numeric>(ui: &mut Ui, v: &mut T, step: f64, range: std::ops::RangeInclusive<T>, set: impl for<'a> FnOnce(egui::DragValue<'a>) -> egui::DragValue<'a>) -> egui::Response {
    let id = ui.next_auto_id();
    let (least, most) = (*range.start(), *range.end());
    let field = set(egui::DragValue::new(v).range(range));
    if !ui.memory(|m| m.has_focus(id)) {
        return ui.add(field);
    }
    if ui.ctx().read_response(id).is_some_and(|r| r.hovered()) {
        ui.input_mut(|i| {
            let mut lines = 0.0;
            i.events.retain(|e| match e {
                egui::Event::MouseWheel { delta, .. } => {
                    lines += delta.y;
                    false
                }
                _ => true,
            });
            i.smooth_scroll_delta = egui::Vec2::ZERO;
            let key = if lines > 0.0 { egui::Key::ArrowUp } else { egui::Key::ArrowDown };
            for _ in 0..(lines.abs().ceil() as usize).min(20) {
                i.events.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
            }
        });
    }
    let r = ui.add(field.speed(step));
    // The field itself keeps to its range only in the next frame.
    if *v < least {
        *v = least;
    } else if *v > most {
        *v = most;
    }
    r
}

fn condition(ui: &mut Ui, w: &mut What) {
    // The upper number never falls below the lower one, whichever is moved.
    fn range<T: egui::emath::Numeric + Ord>(ui: &mut Ui, least: &mut T, most: &mut T, top: T, unit: &str) {
        if number(ui, least, 1.0, T::from_f64(0.0)..=top, |d| d).changed() {
            *most = (*most).max(*least);
        }
        ui.label("-");
        if number(ui, most, 1.0, T::from_f64(0.0)..=top, |d| d.suffix(unit)).changed() {
            *least = (*least).min(*most);
        }
    }
    match w {
        What::On(c) => _ = number(ui, c, 1.0, 0..=MAX_CHANNEL, |d| d),
        What::Speed { least, most } => range(ui, least, most, MAX_KMH, " km/h"),
        What::Cars { least, most } => range(ui, least, most, MAX_CARS, ""),
        What::After(t) | What::Before(t) => seconds(ui, t, 0),
        What::Beat { on, off } => {
            seconds(ui, on, MIN_BEAT);
            ui.label("/");
            seconds(ui, off, MIN_BEAT);
        }
        What::Checkpoint(n) => _ = number(ui, n, 1.0, 1..=MAX_CHECKPOINT, |d| d),
    }
}

/// Ticks, shown as seconds.
fn seconds(ui: &mut Ui, ticks: &mut u32, least: u32) {
    let mut s = f64::from(*ticks) / 100.0;
    if number(ui, &mut s, 0.1, f64::from(least) / 100.0..=f64::from(MAX_TICKS) / 100.0, |d| d.speed(0.05).max_decimals(2).suffix(" s")).changed() {
        *ticks = (s * 100.0).round() as u32;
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
    framed(ctx, id, at, [WIDTH, height], egui::Frame::new().fill(BAR).stroke(egui::Stroke::new(2.0, EDGE)).corner_radius(8.0).inner_margin(egui::Margin { right: 0, ..egui::Margin::same(10) }), content)
}

/// Room for the scroll bar, which shows only when something is out of sight.
const SCROLL: f32 = 10.0;

fn framed(ctx: &egui::Context, id: &str, at: Pos2, [width, height]: [f32; 2], frame: egui::Frame, content: impl FnOnce(&mut Ui)) -> Rect {
    let area = egui::Area::new(egui::Id::unique(id)).fade_in(false).fixed_pos(at);
    let shown = area.show(ctx, |ui| {
        frame.show(ui, |ui| {
            // The bar has its place beside the content, so nothing moves or is covered when it appears.
            ui.set_width(width + SCROLL);
            ui.spacing_mut().scroll = egui::style::ScrollStyle { bar_width: 6.0, bar_inner_margin: 2.0, bar_outer_margin: 2.0, foreground_color: true, ..egui::style::ScrollStyle::solid() };
            // An area offers its content only the size of the frame before: without this a sheet that was short once,
            // or for a short text, never grows again.
            ui.set_max_height(height);
            egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                ui.set_max_width(width);
                content(ui);
            });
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
    #[test]
    fn a_number_that_was_clicked_follows_the_arrow_keys() {
        let ctx = egui::Context::default();
        let (mut metres, mut cars, mut id) = (2.0f32, 3u8, None);
        let mut frame = |events: Vec<egui::Event>, focus: Option<usize>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                let a = super::number(ui, &mut metres, 0.5, 0.0..=3.0, |d| d.speed(0.05));
                let b = super::number(ui, &mut cars, 1.0, 1..=4, |d| d);
                id = Some([a.id, b.id]);
            });
            out.textures_delta.clear();
            if let (Some(n), Some(ids)) = (focus, id) {
                ctx.memory_mut(|m| m.request_focus(ids[n]));
            }
            (metres, cars)
        };
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(vec![], Some(0));
        assert_eq!(frame(vec![key(egui::Key::ArrowUp)], None), (2.5, 3));
        assert_eq!(frame(vec![key(egui::Key::ArrowUp), key(egui::Key::ArrowUp)], None), (3.0, 3), "not past the end");
        assert_eq!(frame(vec![key(egui::Key::ArrowDown)], Some(1)), (2.5, 3));
        assert_eq!(frame(vec![key(egui::Key::ArrowUp)], None), (2.5, 4), "whole numbers too");
    }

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
        for source in [include_str!("panel.rs"), include_str!("placing.rs"), include_str!("placing_ui.rs"), include_str!("region_run.rs"), include_str!("region_ui.rs"), include_str!("lib.rs")] {
            let code = source.split("#[cfg(test)]").next().unwrap_or("");
            for id in code.split("\"|Place|").skip(1).filter_map(|s| s.split('"').next()).map(|s| format!("|Place|{s}")) {
                assert!(c.knows(&id), "{id}");
            }
            for id in code.split("\"|Region|").skip(1).filter_map(|s| s.split('"').next()).map(|s| format!("|Region|{s}")) {
                assert!(c.knows(&id), "{id}");
            }
            for id in code.split("Text::new(\"").skip(1).filter_map(|s| s.split('"').next()) {
                assert!(c.knows(id), "{id}");
            }
        }
        assert!(Item::ALL.into_iter().all(|i| c.knows(item_name(i))) && c.knows(OPEN_GROUND_NOTE));
        assert!(GERMAN.iter().all(|(k, v)| k.matches("%1").count() == v.matches("%1").count()));
    }

    #[test]
    fn a_sheet_that_goes_on_below_shows_its_bar_and_keeps_its_width() {
        let ctx = egui::Context::default();
        let frame = |rows: usize| {
            let (mut wide, mut inner) = (0.0, 0.0);
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 700.0))), ..Default::default() };
            let mut full = ctx.run_ui(raw, |ui| {
                let r = sheet(ui.ctx(), "sheet", Pos2::new(8.0, 8.0), 300.0, |ui| {
                    inner = ui.available_width();
                    (0..rows).for_each(|_| _ = ui.allocate_exact_size(vec2(WIDTH, 20.0), Sense::hover()));
                });
                wide = r.right();
            });
            full.textures_delta.clear();
            let beside = |s: &egui::epaint::ClippedShape| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.left() > 8.0 + 10.0 + WIDTH && r.rect.width() < SCROLL);
            (inner, wide, full.shapes.iter().any(beside))
        };
        frame(2);
        let short = frame(2);
        frame(60);
        let long = frame(60);
        assert_eq!((short.0, short.2, long.2), (WIDTH, false, true));
        assert_eq!((short.0, short.1), (long.0, long.1));
    }

    /// Every line of the panel is shown once, without a click changing anything, and its texts are translated.
    #[test]
    fn the_settings_of_a_switch_show_and_change_nothing_by_themselves() {
        let ctx = egui::Context::default();
        let tr = catalog(None, "de");
        let all: Vec<_> = KINDS[..6].iter().map(|k| Condition { not: true, what: k.1 }).collect();
        for tool in [Tool::Switch, Tool::Lift, Tool::Gate, Tool::Jump] {
            let mut p = Placer::new(Default::default(), Default::default());
            p.set_tool(tool);
            p.sizes.rule = Rule::new(true, Stay::For(250), &all).unwrap();
            p.sizes.call = Call::Beat { on: 200, off: 300 };
            p.sizes.kind = GateKind::Roll;
            let before = p.sizes;
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 900.0))), ..Default::default() };
            let mut full = ctx.run_ui(raw, |ui| {
                let mut kit = Kit { orig: None, tr: &tr };
                assert!(!kit.options(ui, &mut p));
            });
            full.textures_delta.clear();
            assert_eq!(p.sizes, before, "{tool:?}");
        }
        for id in KINDS.map(|k| k.0).into_iter().chain(["Speed and cars count on the area of the switch.", "Seconds at the far end", "Seconds at home"]) {
            assert!(tr.knows(id), "{id}");
        }
    }

    #[test]
    fn items_go_in_and_out_of_the_set() {
        let set = without(ItemSet::ALL, Item::Oil);
        assert!(!set.has(Item::Oil) && set.has(Item::Boost) && set.with(Item::Oil) == ItemSet::ALL);
        assert_eq!(without(set, Item::Oil), set);
    }
}
