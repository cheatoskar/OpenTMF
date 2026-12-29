//! The panel of the tunnels (`tunneling.rs`), in the place of the one of the own blocks, and the handles over the picture.

use egui::{Color32, Pos2, Stroke, Ui, vec2};
use tmf_modes::objects::GateKind;
use tmf_track3d::pieces::cut::{Form, SIZES};
use tmf_track3d::pieces::dig;
use tmf_track3d::pieces::tunnel::{MAX_NODES, ROUNDS};
use winit::keyboard::KeyCode;

use crate::cutting;
use crate::keys::Key;
use crate::panel::{Kit, WIDTH};
use crate::pieces::{Act as Own, Axis, OwnBlocks};
use crate::pieces_ui::{numbers, stepped};
use crate::symbols::Sym;
use crate::toolbox::{Cell, cell};
use crate::tunneling::{self, Act, Grip, Part, Stage, Work};

pub fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    if lang == "de" { GERMAN } else { &[] }
}

const GERMAN: &[(&str, &str)] = &[
    ("|Tunnel|Tunnel", "Tunnel"),
    ("Drives a tunnel through one or more blocks, straight or around bends", "Gräbt einen Tunnel durch einen oder mehrere Blöcke, gerade oder mit Kurven"),
    ("|Tunnel|Change", "Tunnel ändern"),
    ("Changes the tunnel through this block", "Ändert den Tunnel durch diesen Block"),
    ("|Tunnel|Close", "Verschließen"),
    ("Takes the tunnel away, the blocks are whole again", "Nimmt den Tunnel weg, die Blöcke sind wieder ganz"),
    ("|Tunnel|Straight through", "Gerade hindurch"),
    ("Straight on to where the blocks end", "Geradeaus bis dahin, wo die Blöcke enden"),
    ("|Tunnel|Cut it out", "Ausschneiden"),
    ("|Tunnel|Take over", "Übernehmen"),
    ("|Tunnel|Cancel", "Abbrechen"),
    ("|Tunnel|Size", "Maße"),
    ("|Tunnel|Width", "Breite"),
    ("|Tunnel|High", "Höhe"),
    ("|Tunnel|Rounding", "Rundung"),
    ("|Tunnel|Points", "Punkte"),
    ("|Tunnel|Point", "Punkt"),
    ("|Tunnel|Place", "Lage"),
    ("|Tunnel|Height", "Höhe"),
    ("|Tunnel|Turn", "Richtung"),
    ("|Tunnel|Rise", "Steigung"),
    ("|Tunnel|Roll", "Rollen"),
    ("|Tunnel|Add a point", "Punkt dazu"),
    ("|Tunnel|Take it away", "Punkt weg"),
    ("|Tunnel|Gates", "Türen"),
    ("|Tunnel|At the beginning", "Am Anfang"),
    ("|Tunnel|At the end", "Am Ende"),
    ("The tunnel is being cut ...", "Der Tunnel wird geschnitten ..."),
    ("%1 blocks, %2 m long", "%1 Blöcke, %2 m lang"),
    ("%1 things in the way stay whole: starts, checkpoints, finishes and models.", "%1 Dinge im Weg bleiben ganz: Starts, Checkpoints, Ziele und Modelle."),
    ("The blocks then stand freely, in the same place.", "Die Blöcke stehen danach frei, am selben Platz."),
    ("Click where the tunnel goes in. Esc: cancel.", "Klick dorthin, wo der Tunnel hineingeht. Esc: abbrechen."),
    ("Click where it comes out again, also around a corner or further up. Esc: cancel.", "Klick dorthin, wo er wieder herauskommt, auch um die Ecke oder weiter oben. Esc: abbrechen."),
    (
        "Drag a point: ball moves it, knob above lifts it, tip turns it. Enter: cut. Esc: cancel.",
        "Punkt ziehen: Kugel verschiebt, Knopf darüber hebt, Spitze dreht. Eingabe: ausschneiden. Esc: abbrechen.",
    ),
    (tunneling::NOTHING, "Der Tunnel trifft keinen Block."),
    (tunneling::FAILED, "Der Tunnel ließ sich nicht schneiden."),
    (tunneling::NO_GATE, "Eine Tür braucht einen Tunnel, der 3 bis 48 m breit und hoch ist."),
    (tunneling::NO_WALLS, "Für eine Tür ist der Tunnel in den Blöcken zu kurz."),
    (tunneling::PART_OF, "Das gehört zu einem Tunnel. Ändere erst den Tunnel oder verschließ ihn."),
    (tunneling::GOES_ON, "ein Tunnel geht außerhalb des Bereichs weiter"),
    (dig::TOO_TIGHT, "Die Kurve ist zu eng für einen so breiten Tunnel."),
    (dig::TOO_MANY_BLOCKS, "Ein Tunnel geht durch höchstens %1 Blöcke."),
    (dig::TOO_MANY_CROSSINGS, "Höchstens %1 Wege kreuzen einen Tunnel."),
    (dig::FULL, "Einer der Blöcke hat schon %1 Öffnungen."),
];

const FORMS: [&str; 3] = ["|Cut|Square", "|Cut|Arch", "|Cut|Round"];
const ENDS: [&str; 2] = ["|Tunnel|At the beginning", "|Tunnel|At the end"];

fn act(a: Act) -> Own {
    Own::Opening(cutting::Act::Tunnel(a))
}

/// The buttons beside those of the openings; `there`: the chosen piece belongs to a tunnel.
pub fn offered(there: bool) -> Vec<(Cell, Own)> {
    let mut out = vec![(cell(Sym::Tunnel, "|Tunnel|Tunnel", None, "Drives a tunnel through one or more blocks, straight or around bends"), act(Act::Tool))];
    if there {
        out.push((cell(Sym::Tunnel, "|Tunnel|Change", None, "Changes the tunnel through this block"), act(Act::Change)));
        out.push((cell(Sym::Remove, "|Tunnel|Close", None, "Takes the tunnel away, the blocks are whole again"), act(Act::Close)));
    }
    out
}

/// Wall by wall: `Straight through` is the short way for what most tunnels are.
pub fn ui(ui: &mut Ui, o: &mut OwnBlocks, kit: &mut Kit, acts: &mut Vec<Own>) {
    let Some(w) = o.tunnel_mut() else { return };
    paint(ui, w);
    let half = (WIDTH - ui.spacing().item_spacing.x) * 0.5;
    if w.stage == Stage::Edit {
        ui.horizontal(|ui| {
            if kit.button(ui, if w.change { "|Tunnel|Take over" } else { "|Tunnel|Cut it out" }, w.ready(), half) {
                acts.push(Own::Opening(cutting::Act::Done));
            }
            if kit.button(ui, "|Tunnel|Cancel", false, half) {
                acts.push(act(Act::Tool));
            }
        });
        state(ui, w, kit);
    } else {
        if w.stage == Stage::End && kit.button(ui, "|Tunnel|Straight through", true, WIDTH) {
            acts.push(act(Act::Straight));
        }
        if kit.button(ui, "|Tunnel|Cancel", false, WIDTH) {
            acts.push(act(Act::Tool));
        }
    }
    let now = w.plan.form;
    if let Some(i) = kit.row(ui, &FORMS, |i| Form::ALL[i] == now) {
        acts.push(act(Act::Form(Form::ALL[i])));
    }
    let size = format!("{:.1} x {:.1} m", w.plan.width, w.plan.height);
    if part(ui, kit, &mut w.part, Part::Size, "|Tunnel|Size", &size) {
        numbers(ui, kit, "|Tunnel|Width", std::slice::from_mut(&mut w.plan.width), 0.05, SIZES, " m");
        numbers(ui, kit, "|Tunnel|High", std::slice::from_mut(&mut w.plan.height), 0.05, SIZES, " m");
        numbers(ui, kit, "|Tunnel|Rounding", std::slice::from_mut(&mut w.plan.round), 0.01, ROUNDS, "");
    }
    if w.stage != Stage::Edit {
        return;
    }
    let mut step = [None; 4];
    let shown = format!("{} / {}", w.node + 1, w.plan.nodes.len());
    if part(ui, kit, &mut w.part, Part::Point, "|Tunnel|Points", &shown) {
        step = point(ui, w, kit, acts);
    }
    let gates = format!("{}", w.plan.gates.iter().flatten().count());
    if part(ui, kit, &mut w.part, Part::Gates, "|Tunnel|Gates", &gates) {
        gate(ui, w, kit, acts);
    }
    ui.add_space(4.0);
    if w.change && kit.button(ui, "|Tunnel|Close", false, WIDTH) {
        acts.push(act(Act::Close));
    }
    // As the keys do it, Shift for small steps.
    let fine = ui.input(|i| i.modifiers.shift);
    match step {
        [Some(s), ..] => o.raise(s * if fine { 0.05 } else { 0.5 }),
        [_, Some(s), ..] => o.turn(Axis::Turn, s, fine),
        [_, _, Some(s), _] => o.turn(Axis::Tilt, s, fine),
        [.., Some(s)] => o.turn(Axis::Roll, s, fine),
        _ => {}
    }
}

fn state(ui: &mut Ui, w: &Work, kit: &mut Kit) {
    if let Some((_, why)) = w.problem.as_ref().filter(|p| p.0 == w.plan) {
        let shown = kit.say(why);
        kit.label(ui, &shown, Color32::from_rgb(255, 130, 90));
        return;
    }
    let Some(d) = w.made.as_ref().filter(|_| w.ready()) else { return kit.hint(ui, "The tunnel is being cut ...") };
    let shown = kit.say(&tmf_place::Text::new("%1 blocks, %2 m long").with(d.blocks).with(format!("{:.0}", d.length)));
    kit.label(ui, &shown, Color32::WHITE);
    if d.in_the_way > 0 {
        let shown = kit.say(&tmf_place::Text::new("%1 things in the way stay whole: starts, checkpoints, finishes and models.").with(d.in_the_way));
        kit.label(ui, &shown, Color32::from_rgb(255, 210, 90));
    }
    if !d.track.is_empty() {
        kit.hint(ui, "The blocks then stand freely, in the same place.");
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

/// Clicked steps of height, turn, rise and roll.
fn point(ui: &mut Ui, w: &mut Work, kit: &mut Kit, acts: &mut Vec<Own>) -> [Option<f32>; 4] {
    let (now, count) = (w.node, w.plan.nodes.len());
    ui.horizontal(|ui| {
        kit.hint(ui, "|Tunnel|Point");
        for i in 0..count {
            if kit.raw_button(ui, &format!("{}", i + 1), i == now, 24.0) {
                acts.push(act(Act::Point(i)));
            }
        }
    });
    let half = (WIDTH - ui.spacing().item_spacing.x) * 0.5;
    ui.horizontal(|ui| {
        if count < MAX_NODES && kit.button(ui, "|Tunnel|Add a point", false, half) {
            acts.push(act(Act::More));
        }
        if now > 0 && now + 1 < count && kit.button(ui, "|Tunnel|Take it away", false, half) {
            acts.push(act(Act::Less));
        }
    });
    let Some(n) = w.plan.nodes.get_mut(now) else { return [None; 4] };
    let mut place = [n.at.x, n.at.z];
    if numbers(ui, kit, "|Tunnel|Place", &mut place, 0.05, -9000.0..=9000.0, " m").0 {
        (n.at.x, n.at.z) = (place[0], place[1]);
    }
    let mut rise = -n.tilt;
    let mut step = [None; 4];
    step[0] = stepped(ui, kit, "|Tunnel|Height", [Key::of(KeyCode::PageDown), Key::of(KeyCode::PageUp)], &mut n.at.y, 0.05, -500.0..=2000.0, " m").1;
    step[1] = stepped(ui, kit, "|Tunnel|Turn", [Key::of(KeyCode::KeyE), Key::of(KeyCode::KeyQ)], &mut n.turn, 0.5, -360.0..=360.0, "°").1;
    step[2] = stepped(ui, kit, "|Tunnel|Rise", [Key::of(KeyCode::KeyK), Key::of(KeyCode::KeyI)], &mut rise, 0.5, -90.0..=90.0, "°").1;
    step[3] = stepped(ui, kit, "|Tunnel|Roll", [Key::of(KeyCode::KeyL), Key::of(KeyCode::KeyJ)], &mut n.roll, 0.5, -180.0..=180.0, "°").1;
    n.tilt = -rise + 0.0;
    step
}

const KINDS: [(&str, Option<GateKind>); 4] =
    [("|Cut|No gate", None), ("|Place|Sliding gate", Some(GateKind::Slide)), ("|Place|Rolling gate", Some(GateKind::Roll)), ("|Place|Round gate", Some(GateKind::Iris))];

fn gate(ui: &mut Ui, w: &mut Work, kit: &mut Kit, acts: &mut Vec<Own>) {
    let end = w.end;
    if let Some(i) = kit.row(ui, &ENDS, |i| i == end) {
        w.end = i;
    }
    let now = w.plan.gates[end].map(|g| g.kind);
    for two in KINDS.chunks(2) {
        if let Some(i) = kit.row(ui, &[two[0].0, two[1].0], |i| two[i].1 == now) {
            acts.push(act(Act::Gate(end, two[i].1)));
        }
    }
    let width = w.plan.width;
    if let Some(g) = &mut w.plan.gates[end] {
        kit.opens(ui, &mut g.opens, &mut g.channel, width);
    }
}

/// Way and handles over the picture, below all panels.
fn paint(ui: &Ui, w: &Work) {
    let ppp = ui.ctx().pixels_per_point();
    let p = ui.ctx().layer_painter(egui::LayerId::background());
    let at = |[x, y]: [f32; 2]| Pos2::new(x / ppp, y / ppp);
    let (dark, bright) = (Color32::from_black_alpha(150), if w.problem.as_ref().is_some_and(|q| q.0 == w.plan) { Color32::from_rgb(255, 110, 70) } else { Color32::from_rgb(120, 230, 120) });
    for [a, b] in &w.lines {
        p.line_segment([at(*a), at(*b)], Stroke::new(1.5, bright.gamma_multiply(0.7)));
    }
    let middle = |node: usize| w.marks.iter().find(|m| m.node == node && m.grip == Grip::Middle).map(|m| at(m.at));
    for m in w.marks.iter().filter(|m| m.grip != Grip::Middle) {
        if let Some(c) = middle(m.node) {
            p.line_segment([c, at(m.at)], Stroke::new(4.0, dark));
            p.line_segment([c, at(m.at)], Stroke::new(2.0, Color32::WHITE));
        }
    }
    for m in &w.marks {
        let (c, ink) = (at(m.at), if m.node == w.node { Color32::from_rgb(255, 205, 40) } else { Color32::WHITE });
        match m.grip {
            Grip::Middle => {
                p.circle(c, 9.0, ink, Stroke::new(2.0, dark));
                p.text(c, egui::Align2::CENTER_CENTER, format!("{}", m.node + 1), egui::FontId::proportional(12.0), Color32::BLACK);
            }
            Grip::High => _ = p.rect(egui::Rect::from_center_size(c, vec2(13.0, 13.0)), 2.0, ink, Stroke::new(2.0, dark), egui::StrokeKind::Middle),
            Grip::Turn => _ = p.circle(c, 6.5, ink, Stroke::new(2.0, dark)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_has_a_translation() {
        let mut c = tmf_menu::scene::Catalog::default();
        crate::panel::add_texts(&mut c, "de");
        for source in [include_str!("tunneling.rs"), include_str!("tunneling_ui.rs"), include_str!("tunneling_run.rs"), include_str!("../../tmf-track3d/src/pieces/dig.rs")] {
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
