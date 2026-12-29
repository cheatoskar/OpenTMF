//! The panel of the openings (`cutting.rs`), in the place of the one of the own blocks while a block is cut.

use egui::Ui;
use tmf_modes::objects::GateKind;
use tmf_track3d::pieces::cut::{Form, SIZES};
use tmf_track3d::pieces::doors::Seat;
use winit::keyboard::KeyCode;

use crate::cutting::{self, Cutting, Part, Wish};
use crate::keys::Key;
use crate::panel::{Kit, WIDTH};
use crate::pieces::{Act, OwnBlocks};
use crate::pieces_ui::{numbers, stepped};
use crate::symbols::Sym;
use crate::toolbox::{cell, cells};
use crate::tunneling_ui;

pub fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    if lang == "de" { GERMAN } else { &[] }
}

const GERMAN: &[(&str, &str)] = &[
    ("|Cut|Opening", "Öffnung"),
    ("Cuts a straight opening into a block of the game", "Schneidet eine gerade Öffnung in einen Block des Spiels"),
    ("|Cut|Close", "Verschließen"),
    ("|Cut|Change", "Ändern, Tür"),
    ("Changes an opening of this block or puts a gate into it", "Ändert eine Öffnung dieses Blocks oder setzt eine Tür ein"),
    ("|Cut|Gate", "Tür"),
    ("|Cut|No gate", "Keine"),
    ("|Cut|At the front", "Vorn"),
    ("|Cut|In the middle", "Mitte"),
    ("|Cut|At the back", "Hinten"),
    ("The round gate fits a round opening.", "Zu einer runden Öffnung passt das runde Tor."),
    ("|Cut|Take over", "Übernehmen"),
    (cutting::NO_GATE, "Eine Tür braucht eine Öffnung, die 3 bis 48 m breit und hoch ist."),
    ("Takes the last opening of this block back", "Nimmt die letzte Öffnung dieses Blocks zurück"),
    ("|Cut|Square", "Eckig"),
    ("|Cut|Arch", "Bogen"),
    ("|Cut|Round", "Rund"),
    ("|Cut|Size and place", "Maße und Lage"),
    ("|Cut|Width", "Breite"),
    ("|Cut|High", "Höhe"),
    ("|Cut|Sideways", "Seitlich"),
    ("|Cut|Above the floor", "Über dem Boden"),
    ("|Cut|Turn", "Drehung"),
    ("|Cut|Tilt", "Neigung"),
    ("|Cut|All the way through", "Ganz hindurch"),
    ("|Cut|Depth", "Tiefe"),
    ("|Cut|Cut it out", "Ausschneiden"),
    ("|Cut|Cancel", "Abbrechen"),
    ("The block then stands freely, in the same place.", "Der Block steht danach frei, am selben Platz."),
    ("The block is being cut ...", "Der Block wird geschnitten ..."),
    (cutting::FAILED, "Der Block ließ sich nicht schneiden."),
    (cutting::MISSED, "Die Öffnung berührt den Block nicht."),
    (cutting::ONLY_BLOCKS, "Öffnungen gehen nur in Blöcke des Spiels."),
    (cutting::NOT_THIS, "Start, Checkpoint, Ziel und Gelände lassen sich nicht schneiden."),
    (cutting::ENOUGH, "Mehr als %1 Öffnungen passen nicht in einen Block."),
    (tmf_track3d::pieces::TOO_MANY_OPENINGS, "Mehr als %1 Öffnungen passen nicht in die Blöcke einer Strecke."),
];

const FORMS: [&str; 3] = ["|Cut|Square", "|Cut|Arch", "|Cut|Round"];

/// The buttons for the tools; `openings`: of the chosen piece, `tunnel`: whether it belongs to one.
pub fn offer(ui: &mut Ui, openings: Option<usize>, tunnel: bool, kit: &mut Kit, acts: &mut Vec<Act>) {
    let mut shown = Vec::new();
    if let Some(n) = openings {
        shown.push((cell(Sym::Opening, "|Cut|Opening", Key::of(KeyCode::KeyT), "Cuts a straight opening into a block of the game"), Act::Opening(cutting::Act::Tool)));
        if n > 0 {
            shown.push((cell(Sym::Gate, "|Cut|Change", None, "Changes an opening of this block or puts a gate into it"), Act::Opening(cutting::Act::Change(n - 1))));
            shown.push((cell(Sym::Remove, "|Cut|Close", None, "Takes the last opening of this block back"), Act::Opening(cutting::Act::Close)));
        }
    }
    // Each tool begins a row of its own if there is more of it.
    let mut rows = vec![shown, tunneling_ui::offered(tunnel)];
    if rows.iter().map(Vec::len).sum::<usize>() < 4 && rows.iter().any(|r| r.len() < 2) {
        rows = vec![rows.into_iter().flatten().collect()];
    }
    for row in rows.into_iter().filter(|r| !r.is_empty()) {
        let (cells_of, all): (Vec<_>, Vec<_>) = row.into_iter().unzip();
        if let Some(i) = cells(ui, kit, all.len().max(2), &cells_of) {
            acts.push(all[i]);
        }
    }
}

pub fn ui(ui: &mut Ui, o: &mut OwnBlocks, kit: &mut Kit, acts: &mut Vec<Act>) {
    if o.tunnel().is_some() {
        return tunneling_ui::ui(ui, o, kit, acts);
    }
    let Cutting::Open(w) = &mut o.cutting else {
        if kit.button(ui, "|Cut|Cancel", false, WIDTH) {
            acts.push(Act::Opening(cutting::Act::Tool));
        }
        return;
    };
    if let Some(now) = w.change.filter(|_| w.openings() > 1) {
        ui.horizontal(|ui| {
            kit.hint(ui, "|Cut|Opening");
            for n in 0..w.openings() {
                if kit.raw_button(ui, &format!("{}", n + 1), n == now, 24.0) {
                    acts.push(Act::Opening(cutting::Act::Change(n)));
                }
            }
        });
    }
    let (ready, from_track, change) = (w.ready(), matches!(w.source, cutting::Source::Track(..)), w.change.is_some());
    // On top, as with a gate the panel is longer than the window.
    ui.horizontal(|ui| {
        let half = (WIDTH - ui.spacing().item_spacing.x) * 0.5;
        if kit.button(ui, if change { "|Cut|Take over" } else { "|Cut|Cut it out" }, ready, half) {
            acts.push(Act::Opening(cutting::Act::Done));
        }
        if kit.button(ui, "|Cut|Cancel", false, half) {
            acts.push(Act::Opening(cutting::Act::Tool));
        }
    });
    if from_track {
        kit.hint(ui, "The block then stands freely, in the same place.");
    }
    if w.shown().is_none() {
        kit.hint(ui, "The block is being cut ...");
    }
    let now = w.wish.form;
    if let Some(i) = kit.row(ui, &FORMS, |i| Form::ALL[i] == now) {
        acts.push(Act::Opening(cutting::Act::Form(Form::ALL[i])));
    }
    let v = &mut w.wish;
    let mut step = [None; 3];
    let size = format!("{:.1} x {:.1} m", v.width, v.height);
    if part(ui, kit, &mut w.part, Part::Size, "|Cut|Size and place", &size) {
        step = sizes(ui, v, kit, acts);
    }
    let kind = kit.t(KINDS.iter().find(|k| k.1 == v.gate.map(|g| g.kind)).map_or("", |k| k.0));
    if part(ui, kit, &mut w.part, Part::Gate, "|Cut|Gate", &kind) {
        gate(ui, v, kit, acts);
    }
    ui.add_space(4.0);
    if change && kit.button(ui, "|Cut|Close", false, WIDTH) {
        acts.push(Act::Opening(cutting::Act::Close));
    }
    // As the keys do it, Shift for small steps.
    let fine = ui.input(|i| i.modifiers.shift);
    use crate::pieces::Axis;
    match step {
        [Some(s), _, _] => o.raise(s * if fine { 0.05 } else { 0.5 }),
        [_, Some(s), _] => o.turn(Axis::Turn, s, fine),
        [_, _, Some(s)] => o.turn(Axis::Tilt, s, fine),
        _ => {}
    }
}

/// The line over a part of the panel; `true`: it is open.
fn part(ui: &mut Ui, kit: &mut Kit, open: &mut Option<Part>, of: Part, msgid: &str, now: &str) -> bool {
    ui.add_space(4.0);
    let is = *open == Some(of);
    if kit.fold_line(ui, msgid, now, is) {
        *open = if is { None } else { Some(of) };
    }
    *open == Some(of)
}

/// Clicked steps of height, turn and tilt.
fn sizes(ui: &mut Ui, v: &mut Wish, kit: &mut Kit, acts: &mut Vec<Act>) -> [Option<f32>; 3] {
    numbers(ui, kit, "|Cut|Width", std::slice::from_mut(&mut v.width), 0.05, SIZES, " m");
    numbers(ui, kit, "|Cut|High", std::slice::from_mut(&mut v.height), 0.05, SIZES, " m");
    numbers(ui, kit, "|Cut|Sideways", std::slice::from_mut(&mut v.side), 0.05, -500.0..=500.0, " m");
    let mut step = [None; 3];
    step[0] = stepped(ui, kit, "|Cut|Above the floor", [Key::of(KeyCode::PageDown), Key::of(KeyCode::PageUp)], &mut v.up, 0.05, -500.0..=500.0, " m").1;
    step[1] = stepped(ui, kit, "|Cut|Turn", [Key::of(KeyCode::KeyE), Key::of(KeyCode::KeyQ)], &mut v.turn, 0.5, -360.0..=360.0, "°").1;
    step[2] = stepped(ui, kit, "|Cut|Tilt", [Key::of(KeyCode::KeyK), Key::of(KeyCode::KeyI)], &mut v.tilt, 0.5, -90.0..=90.0, "°").1;
    if kit.button(ui, "|Cut|All the way through", v.depth.is_none(), WIDTH) {
        acts.push(Act::Opening(cutting::Act::Through));
    }
    if let Some(d) = &mut v.depth {
        numbers(ui, kit, "|Cut|Depth", std::slice::from_mut(d), 0.05, SIZES, " m");
    }
    step
}

const KINDS: [(&str, Option<GateKind>); 4] =
    [("|Cut|No gate", None), ("|Place|Sliding gate", Some(GateKind::Slide)), ("|Place|Rolling gate", Some(GateKind::Roll)), ("|Place|Round gate", Some(GateKind::Iris))];
const SEATS: [&str; 3] = ["|Cut|At the front", "|Cut|In the middle", "|Cut|At the back"];

/// The gate in the opening.
fn gate(ui: &mut Ui, w: &mut Wish, kit: &mut Kit, acts: &mut Vec<Act>) {
    let now = w.gate.map(|g| g.kind);
    for two in KINDS.chunks(2) {
        if let Some(i) = kit.row(ui, &[two[0].0, two[1].0], |i| two[i].1 == now) {
            acts.push(Act::Opening(cutting::Act::Gate(two[i].1)));
        }
    }
    let width = w.width;
    let Some(g) = &mut w.gate else {
        if w.form == Form::Round {
            kit.hint(ui, "The round gate fits a round opening.");
        }
        return;
    };
    if let Some(i) = kit.row(ui, &SEATS, |i| Seat::ALL[i] == g.seat) {
        g.seat = Seat::ALL[i];
    }
    kit.opens(ui, &mut g.opens, &mut g.channel, width);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_has_a_translation() {
        let mut c = tmf_menu::scene::Catalog::default();
        crate::panel::add_texts(&mut c, "de");
        for source in [include_str!("cutting.rs"), include_str!("cutting_ui.rs"), include_str!("cutting_run.rs")] {
            let code = source.split("#[cfg(test)]").next().unwrap_or("");
            for id in code.lines().filter(|l| !l.trim_start().starts_with("//")).flat_map(|l| l.split('"').skip(1).step_by(2)) {
                let words = id.starts_with(|c: char| c.is_ascii_uppercase()) && id.contains(' ') && id.is_ascii();
                if id.starts_with('|') || words {
                    assert!(c.knows(id) || GERMAN.iter().any(|g| g.1 == id), "{id}");
                }
            }
        }
    }
}
