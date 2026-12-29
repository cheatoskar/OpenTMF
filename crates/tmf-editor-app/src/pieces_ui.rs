//! The panel of the own blocks ([`OwnBlocks`]); the models themselves are tiles of the bar (`ui.rs`). Draft, see
//! `panel.rs`.

use egui::{Color32, Pos2, Rect, Ui, vec2};
use glam::Vec3;
use tmf_place::Text;
use tmf_track3d::pieces::{Pose, SCALES, angles, from_angles};
use winit::keyboard::KeyCode;

use crate::cutting_ui;
use crate::keys::Key;
use crate::panel::{self, Kit, WIDTH};
use crate::pieces::{Act, Axis, GROUNDS, OwnBlocks, TURNS, told};
use crate::region_run::Act as Area;
use crate::symbols::Sym;
use crate::toolbox::{cell, cells};

/// Files named that cannot be used.
const NAMED: usize = 5;

pub fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    if lang == "de" { GERMAN } else { &[] }
}

const GERMAN: &[(&str, &str)] = &[
    ("|Model|Own models", "Eigene Modelle"),
    ("Start, checkpoints, finish and ground only work in the cells. Choose Blocks above for them.", "Start, Checkpoints, Ziel und Boden gehen nur in den Feldern. Wähle dafür oben Blöcke."),
    ("|Model|As the model says", "Wie im Modell"),
    ("|Model|Asphalt", "Asphalt"),
    ("|Model|Concrete", "Beton"),
    ("|Model|Grass", "Rasen"),
    ("|Model|Dirt", "Dreck"),
    ("|Model|Sand", "Sand"),
    ("|Model|Ice", "Eis"),
    ("|Model|Metal", "Metall"),
    ("|Model|Wood", "Holz"),
    ("|Model|Rubber", "Gummi"),
    ("|Model|Turbo", "Turbo"),
    ("|Model|Only decoration", "Nur Deko"),
    ("|Model|Lean", "Anlegen"),
    ("|Model|Grid", "Raster"),
    ("|Model|Surface", "Untergrund"),
    ("|Model|Turn", "Drehung"),
    ("|Model|Tilt", "Neigung vorn"),
    ("|Model|Roll", "Neigung seitlich"),
    ("|Model|Height", "Höhe"),
    ("|Model|Size", "Größe"),
    ("|Model|Place", "Lage"),
    ("|Model|Copy", "Kopieren"),
    ("|Model|Delete", "Löschen"),
    ("|Model|Open folder", "Ordner öffnen"),
    ("|Model|Not usable", "Nicht nutzbar"),
    ("Drop .glb files onto the window or put them into this folder and they appear under Own models.", "Zieh .glb-Dateien ins Fenster oder lege sie in diesen Ordner, dann erscheinen sie unter Eigene Modelle."),
    ("|Model|Steps", "Schritte"),
    ("Another one like this into the hand", "Noch so eines in die Hand"),
    ("Takes the piece off the track", "Nimmt das Teil von der Strecke"),
    ("Pieces lean with the surface under them", "Teile legen sich an die Fläche unter ihnen an"),
    ("Pieces keep to steps of this size", "Teile rasten in Schritten dieser Größe ein"),
    ("%1 placed", "%1 gesetzt"),
    ("Author and licence of the model", "Autor und Lizenz des Modells"),
    ("|Model|Block of the game", "Block des Spiels"),
    ("|Model|Place freely", "Frei setzen"),
    ("The block is being read ...", "Der Block wird gelesen ..."),
    ("Every block chosen in the bar can be placed anywhere now.", "Jeder Block, den du in der Leiste wählst, lässt sich jetzt überall hinsetzen."),
    ("and %1 more", "und %1 weitere"),
    (tmf_track3d::pieces::TOO_LARGE_FILE, "Die Datei ist größer als %1 MB."),
    (tmf_track3d::pieces::NOT_GLB, "Hier gehen nur .glb-Dateien."),
    (tmf_track3d::pieces::TOO_MANY_TRIANGLES, "Das Modell hat mehr als %1 Dreiecke."),
    (tmf_track3d::pieces::TOO_MANY_MATERIALS, "Das Modell hat mehr als %1 Materialien."),
    (tmf_track3d::pieces::NOT_READABLE, "Nicht lesbar: %1"),
    (tmf_track3d::pieces::NO_SIZE, "Das Modell hat keine Ausdehnung."),
    (tmf_track3d::pieces::DAMAGED, "Die eigenen Bausteine dieser Strecke sind beschädigt (%1)."),
    (tmf_track3d::pieces::NEWER, "Die eigenen Bausteine dieser Strecke stammen aus einer neueren Version."),
    (tmf_track3d::pieces::TOO_MANY_PIECES, "Mehr als %1 eigene Bausteine passen nicht auf eine Strecke."),
    (tmf_track3d::pieces::TOO_MANY_MODELS, "Mehr als %1 verschiedene Modelle passen nicht auf eine Strecke."),
    (tmf_track3d::pieces::TOO_MANY_BYTES, "Die Modelle dieser Strecke sind zusammen größer als %1 MB."),
    (tmf_track3d::pieces::TOO_MANY_BLOCKS, "Die eigenen Bausteine einer Strecke bestehen aus höchstens %1 verschiedenen Blöcken des Spiels."),
    (tmf_track3d::pieces::NO_BLOCK, "Das Spiel hat keine Form für den Block %1."),
    (tmf_track3d::pieces::TOO_MUCH_TO_HIT, "Zu viele Dreiecke zum Befahren. Stelle große Modelle auf Nur Deko."),
    (tmf_track3d::pieces::TOO_MUCH_TO_DIG, "Die Tunnel dieser Strecke sind zusammen zu aufwendig. Nimm weniger oder kürzere."),
    (tmf_track3d::pieces::TOO_MUCH_TO_DRAW, "Zu viele Dreiecke zum Zeichnen. Nimm weniger oder einfachere Modelle."),
];

/// `above`: a notice that is already there.
pub fn notice(ui: &mut Ui, o: &OwnBlocks, kit: &mut Kit, above: Option<Rect>, acts: &mut Vec<Act>, panels: &mut Vec<Rect>) {
    let Some(t) = &o.notice else { return };
    let top = above.map_or(ui.max_rect().top() + 30.0, |r| r.bottom() + 6.0);
    let at = Pos2::new(ui.max_rect().center().x - 0.5 * WIDTH - 10.0, top);
    panels.push(panel::sheet(ui.ctx(), "own-blocks-notice", at, 320.0, |ui| {
        let text = kit.say(t);
        kit.label(ui, &text, Color32::WHITE);
        ui.add_space(6.0);
        if kit.button(ui, "OK", false, WIDTH) {
            acts.push(Act::CloseNotice);
        }
    }));
}

/// One line of numbers; `true`: changed, and whether the change is over.
pub(crate) fn numbers(ui: &mut Ui, kit: &mut Kit, msgid: &str, values: &mut [f32], speed: f32, range: std::ops::RangeInclusive<f32>, unit: &str) -> (bool, bool) {
    let mut out = (false, false);
    ui.horizontal(|ui| {
        let text = kit.t(msgid);
        kit.label(ui, &text, Color32::WHITE);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().interact_size.x = NUMBER;
            for v in values.iter_mut().rev() {
                let r = panel::number(ui, v, f64::from(speed) * 2.0, range.clone(), |d| d.speed(speed).max_decimals(2).suffix(unit));
                out.0 |= r.changed();
                out.1 |= r.drag_stopped() || r.lost_focus();
            }
        });
    });
    out
}

/// Wide enough for every number here, so that the buttons beside it keep their place.
const NUMBER: f32 = 62.0;

/// The same with a button on each side and their keys before it; `Some(-1.0)` or `Some(1.0)` for a click on one.
pub(crate) fn stepped(ui: &mut Ui, kit: &mut Kit, msgid: &str, keys: [Key; 2], v: &mut f32, speed: f32, range: std::ops::RangeInclusive<f32>, unit: &str) -> ((bool, bool), Option<f32>) {
    let (mut out, mut step) = ((false, false), None);
    ui.horizontal(|ui| {
        let text = kit.t(msgid);
        kit.label(ui, &text, Color32::WHITE);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.spacing_mut().interact_size.x = NUMBER;
            let mut button = |ui: &mut Ui, sign: &str, by: f32| {
                kit.note_spot(ui, &format!("{msgid}{sign}"), Rect::from_center_size(ui.cursor().right_center() - vec2(13.0, 0.0), vec2(26.0, 24.0)));
                if kit.raw_button(ui, sign, false, 26.0) {
                    step = Some(by);
                }
            };
            button(ui, "+", 1.0);
            let r = panel::number(ui, v, f64::from(speed) * 2.0, range, |d| d.speed(speed).max_decimals(2).suffix(unit));
            out = (r.changed(), r.drag_stopped() || r.lost_focus());
            button(ui, "-", -1.0);
            let shown = keys.map(|k| k.shown(kit)).join("  ");
            ui.label(egui::RichText::new(shown).size(12.0).color(Color32::from_gray(190)));
        });
    });
    (out, step)
}

pub fn tools(ui: &mut Ui, o: &mut OwnBlocks, kit: &mut Kit, acts: &mut Vec<Act>) {
    let chosen = o.selected_piece();
    let name = match (o.held.and_then(|h| o.entry(h)), chosen) {
        (Some(e), _) => Some(e.ready.file.clone()),
        (None, Some(p)) => o.pieces.models.get(p.model).cloned(),
        _ => None,
    };
    if !matches!(o.cutting, crate::cutting::Cutting::Off) {
        return cutting_ui::ui(ui, o, kit, acts);
    }
    if o.cubes.open {
        crate::cubes::ui(ui, o, kit);
    }
    let Some(f) = name else { return if o.cubes.open { () } else { empty(ui, o, kit, acts) } };
    kit.label(ui, &f.name, Color32::WHITE);
    if let Some(mut by) = o.credit_of(&f) {
        // Without it a server does not pass the track on.
        let hint = kit.t("Author and licence of the model");
        let r = ui.add(egui::TextEdit::singleline(&mut by).hint_text(hint).char_limit(200).desired_width(WIDTH - 8.0));
        if r.changed() || r.lost_focus() {
            o.set_credit(f.id, by, r.lost_focus());
        }
    } else if let Some(c) = &f.credit {
        kit.label(ui, c, Color32::from_gray(190));
    }
    let mut shown = vec![
        cell(Sym::Lean, "|Model|Lean", Key::of(KeyCode::KeyN), "Pieces lean with the surface under them").on(o.rules.align),
        cell(Sym::Grid, "|Model|Grid", Key::of(KeyCode::KeyH), "Pieces keep to steps of this size").on(o.rules.grid),
    ];
    if o.held.is_none() {
        shown.push(cell(Sym::Area(Area::Copy), "|Model|Copy", Key::ctrl(KeyCode::KeyC), "Another one like this into the hand"));
        shown.push(cell(Sym::Remove, "|Model|Delete", Key::of(KeyCode::Delete), "Takes the piece off the track"));
    }
    match cells(ui, kit, if shown.len() > 3 { 2 } else { shown.len() }, &shown) {
        Some(0) => o.rules.align = !o.rules.align,
        Some(1) => o.rules.grid = !o.rules.grid,
        Some(2) => acts.push(Act::Duplicate),
        Some(_) => acts.push(Act::Delete),
        None => {}
    }
    if o.held.is_none() && (f.block().is_some() || f.bore().is_some()) {
        cutting_ui::offer(ui, f.block().map(|_| o.chosen_openings()), o.chosen_tunnel().is_some(), kit, acts);
    } else if o.held.is_some() {
        // A block chosen in the bar is always in the hand; the tools put it away.
        cutting_ui::offer(ui, Some(0), false, kit, acts);
    }
    ui.add_space(4.0);
    fields(ui, o, kit);
    if o.rules.grid {
        numbers(ui, kit, "|Model|Grid", std::slice::from_mut(&mut o.rules.step), 0.05, 0.1..=32.0, " m");
    }
    ui.horizontal(|ui| {
        kit.hint(ui, "|Model|Steps");
        let width = (ui.available_width() - ui.spacing().item_spacing.x * 4.0) / 5.0;
        for t in TURNS {
            if kit.raw_button(ui, &format!("{t}°"), o.rules.turn == t, width) {
                o.rules.turn = t;
            }
        }
    });
    let now = if o.held.is_some() { Some(o.hand.ground) } else { chosen.map(|p| p.ground) };
    let called = GROUNDS.iter().find(|g| now == Some(g.1)).map_or(String::new(), |g| kit.t(g.0));
    if kit.fold(ui, "|Model|Surface", &called) {
        for row in GROUNDS.chunks(3) {
            let names: Vec<&str> = row.iter().map(|g| g.0).collect();
            if let Some(i) = kit.row(ui, &names, |i| now == Some(row[i].1)) {
                o.set_ground(row[i].1);
            }
        }
    }
}

/// With nothing in the hand: where the pieces come from.
fn empty(ui: &mut Ui, o: &OwnBlocks, kit: &mut Kit, acts: &mut Vec<Act>) {
    if o.is_reading() {
        kit.hint(ui, "The block is being read ...");
    } else if let Some(b) = o.block.clone() {
        kit.title(ui, "|Model|Block of the game");
        kit.label(ui, &b.name, Color32::WHITE);
        if kit.button(ui, "|Model|Place freely", false, WIDTH) {
            acts.push(Act::Block);
        }
    } else {
        kit.hint(ui, "Every block chosen in the bar can be placed anywhere now.");
    }
    cutting_ui::offer(ui, Some(0), false, kit, acts);
    ui.add_space(4.0);
    kit.hint(ui, "Drop .glb files onto the window or put them into this folder and they appear under Own models.");
    if let Some(f) = o.folder() {
        kit.path(ui, &crate::state::log_path(f), Color32::from_gray(190));
        if kit.button(ui, "|Model|Open folder", false, WIDTH) {
            acts.push(Act::Folder);
        }
    }
    if !o.pieces.is_empty() {
        let count = kit.say(&Text::new("%1 placed").with(o.pieces.list.len()));
        kit.label(ui, &count, Color32::WHITE);
    }
    if !o.bad.is_empty() {
        kit.title(ui, "|Model|Not usable");
        for (name, _, why) in o.bad.iter().take(NAMED) {
            let line = format!("{name}: {}", kit.say(&told(why)));
            kit.label(ui, &line, panel::BAD);
        }
        if o.bad.len() > NAMED {
            let more = kit.say(&Text::new("and %1 more").with(o.bad.len() - NAMED));
            kit.label(ui, &more, panel::BAD);
        }
    }
}

/// The exact numbers of the model in the hand or of the chosen piece.
fn fields(ui: &mut Ui, o: &mut OwnBlocks, kit: &mut Kit) {
    let held = o.held.is_some();
    let piece = o.selected_piece();
    let old = if held { Pose { position: Vec3::Y * o.hand.lift, rotation: o.hand.rotation, scale: o.hand.scale } } else { piece.map(|p| p.pose).unwrap_or_default() };
    let mut new = old;
    let mut done = false;
    let mut clicked = None;
    if !held {
        let mut at = new.position.to_array();
        done |= numbers(ui, kit, "|Model|Place", &mut at, 0.05, -7000.0..=7000.0, "").1;
        new.position = Vec3::from_array(at);
    }
    let was = angles(old.rotation);
    let mut now = was;
    let turns = [("|Model|Turn", KeyCode::KeyE, KeyCode::KeyQ, Axis::Turn), ("|Model|Tilt", KeyCode::KeyK, KeyCode::KeyI, Axis::Tilt), ("|Model|Roll", KeyCode::KeyL, KeyCode::KeyJ, Axis::Roll)];
    for (k, (id, less, more, axis)) in turns.into_iter().enumerate() {
        let (r, step) = stepped(ui, kit, id, [Key::of(less), Key::of(more)], &mut now[k], 0.5, -360.0..=360.0, "°");
        done |= r.1;
        clicked = clicked.or(step.map(|s| Step::Turn(axis, s)));
    }
    if now != was {
        new.rotation = from_angles(now);
    }
    let height = [Key::of(KeyCode::PageDown), Key::of(KeyCode::PageUp)];
    let (r, step) = stepped(ui, kit, "|Model|Height", height, &mut new.position.y, 0.05, -500.0..=500.0, " m");
    done |= r.1;
    clicked = clicked.or(step.map(Step::Raise));
    let speed = (new.scale * 0.01).max(0.001);
    let size = [Key::of(KeyCode::NumpadSubtract), Key::of(KeyCode::NumpadAdd)];
    let (r, step) = stepped(ui, kit, "|Model|Size", size, &mut new.scale, speed, SCALES, "x");
    done |= r.1;
    clicked = clicked.or(step.map(Step::Size));
    if held {
        (o.hand.lift, o.hand.rotation, o.hand.scale) = (new.position.y, new.rotation, new.scale);
    } else if let Some(p) = piece {
        if new != old {
            o.set_selected(tmf_track3d::pieces::Piece { pose: new, ..p });
        }
        if done {
            o.commit();
        }
    }
    // As the keys do it, Shift for small steps.
    let fine = ui.input(|i| i.modifiers.shift);
    match clicked {
        Some(Step::Turn(axis, s)) => o.turn(axis, s, fine),
        Some(Step::Raise(s)) => o.raise(s * if fine { 0.05 } else { 0.5 }),
        Some(Step::Size(s)) => o.resize(if fine { 1.01f32 } else { 1.1 }.powf(s)),
        None => {}
    }
}

/// A click on a button beside a number.
enum Step {
    Turn(Axis, f32),
    Raise(f32),
    Size(f32),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_has_a_translation() {
        let mut c = tmf_menu::scene::Catalog::default();
        panel::add_texts(&mut c, "de");
        for source in [include_str!("pieces.rs"), include_str!("pieces_ui.rs"), include_str!("pieces_run.rs")] {
            let code = source.split("#[cfg(test)]").next().unwrap_or("");
            for id in code.split("\"|Model|").skip(1).filter_map(|s| s.split('"').next()).map(|s| format!("|Model|{s}")) {
                assert!(c.knows(&id), "{id}");
            }
            for start in ["Text::new(\"", "hint(ui, \""] {
                for id in code.split(start).skip(1).filter_map(|s| s.split('"').next()) {
                    assert!(c.knows(id), "{id}");
                }
            }
        }
        assert!(GERMAN.iter().all(|(k, v)| k.matches("%1").count() == v.matches("%1").count()));
    }
}
