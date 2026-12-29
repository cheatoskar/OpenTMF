//! The panel and the notices of [`Placing`]; the objects themselves are tiles of the bar (`ui.rs`). Draft, see `panel.rs`.

use egui::{Color32, Rect, Ui, vec2};
use tmf_modes::objects::Object;
use tmf_modes::portals::Places;
use tmf_place::{Item, Text, Tool};
use winit::keyboard::KeyCode;

use crate::keys::Key;
use crate::panel::{self, Kit, WIDTH};
use crate::placing::{Act, Notice, Pick, Placing};
use crate::symbols::Sym;
use crate::toolbox::{Cell, cell, cells};

/// Things named in a notice; the rest is counted.
const NAMED: usize = 6;

/// Also shown during a test drive.
pub fn notice(ui: &mut Ui, p: &Placing, kit: &mut Kit, acts: &mut Vec<Act>, panels: &mut Vec<Rect>) {
    let Some(notice) = &p.notice else { return };
    let at = ui.max_rect().center_top() + vec2(-0.5 * WIDTH - 10.0, 30.0);
    panels.push(panel::sheet(ui.ctx(), "objects-notice", at, 320.0, |ui| match notice {
        Notice::Say(t) => {
            let text = kit.say(t);
            kit.label(ui, &text, Color32::WHITE);
            ui.add_space(6.0);
            if kit.button(ui, "OK", false, WIDTH) {
                acts.push(Act::CloseNotice);
            }
        }
        Notice::Lost(names) => {
            let title = kit.t("No ground under these objects any more");
            kit.label(ui, &title, panel::BAD);
            for n in names.iter().take(NAMED) {
                let name = kit.say(n);
                kit.label(ui, &name, Color32::WHITE);
            }
            if names.len() > NAMED {
                let more = kit.say(&Text::new("and %1 more").with(names.len() - NAMED));
                kit.label(ui, &more, Color32::WHITE);
            }
            kit.hint(ui, "They stay where they are until you move or delete them. Undoing the change of the blocks brings the ground back.");
            ui.add_space(6.0);
            match kit.row(ui, &["|Place|Show", "|Place|Delete them", "OK"], |_| false) {
                Some(0) => acts.push(Act::ShowLost),
                Some(1) => acts.push(Act::DeleteLost),
                Some(_) => acts.push(Act::CloseNotice),
                None => {}
            }
        }
    }));
}

/// What belongs to the tool in the hand or the chosen thing; without one what counts for the whole track.
pub fn tools(ui: &mut Ui, p: &mut Placing, kit: &mut Kit, acts: &mut Vec<Act>) {
    let tool = p.placer.tool();
    let chosen = p.placer.selected.and_then(|i| p.placer.plan.items().get(i).map(|t| (i, *t)));
    let boxes = matches!(tool, Tool::ItemBox | Tool::BoxRow) || matches!(chosen, Some((_, Item::Object(Object::ItemBox { .. }))));
    if tool != Tool::Select || chosen.is_some() {
        handle(ui, p, kit, chosen, acts);
        if kit.options(ui, &mut p.placer) {
            acts.push(Act::Grid);
        }
    }
    if tool == Tool::Surface {
        if let Some(i) = kit.row(ui, &["|Place|Rectangle", "|Place|One block", "|Place|All of its kind"], |i| Pick::ALL[i] == p.pick) {
            acts.push(Act::Pick(Pick::ALL[i]));
        }
        if p.pick != Pick::Free {
            kit.hint(ui, "Click a block to allow portals on it, click it again to forbid them. Blocks that are built later are not included.");
        }
        places(ui, p, kit, acts);
    }
    // One step back for the whole drag of a number.
    if p.placer.edited && !ui.input(|i| i.pointer.any_down()) {
        p.placer.edited = false;
        p.commit();
    }
    if p.tools.items
        && boxes
        && let Some(set) = kit.items(ui, p.allowed)
    {
        acts.push(Act::Allow(set));
    }
    if tool == Tool::Select && chosen.is_none() {
        kit.title(ui, "|Place|Whole track");
        if p.tools.collision && kit.button(ui, "Cars hit each other", p.collides(), WIDTH) {
            acts.push(Act::Collide(!p.collides()));
        }
        if p.tools.portals && kit.button(ui, "Drivers place portals", p.portals_for_all(), WIDTH) {
            acts.push(Act::PortalsForAll(!p.portals_for_all()));
        }
        if p.tools.portals && p.portals_for_all() {
            places(ui, p, kit, acts);
        }
        if let Some(i) = kit.row(ui, &["|Place|Test drive", "|Place|Check"], |_| false) {
            acts.push(if i == 0 { Act::Drive } else { Act::Check });
        }
        ui.horizontal(|ui| {
            kit.hint(ui, "|Place|Players");
            if let Some(i) = kit.row(ui, &["1", "2", "3", "4"], |i| p.players == i + 1) {
                acts.push(Act::Players(i + 1));
            }
        });
    }
    if let Some(all) = &p.problems
        && let Some(i) = kit.problems(ui, all)
    {
        acts.push(Act::Show(i));
    }
    debug_assert!(tool != Tool::Start, "blocks bring the start");
}

/// Where the drivers may place portals.
fn places(ui: &mut Ui, p: &Placing, kit: &mut Kit, acts: &mut Vec<Act>) {
    kit.hint(ui, "|Place|Portals are allowed");
    let now = p.placer.plan.portal_places();
    if let Some(i) = kit.row(ui, &["|Place|Everywhere", "|Place|On blocks", "|Place|On portal surfaces"], |i| Places::ALL[i] == now) {
        acts.push(Act::PortalPlaces(Places::ALL[i]));
    }
}

/// Turning, width, order and removal, each only where the thing has it.
fn handle(ui: &mut Ui, p: &Placing, kit: &Kit, chosen: Option<(usize, Item)>, acts: &mut Vec<Act>) {
    let tool = p.placer.tool();
    let mut all = Vec::new();
    let mut add = |a: Act, c| all.push((a, c));
    if chosen.map_or(!matches!(tool, Tool::ItemBox | Tool::BoxRow | Tool::Portal), |(_, t)| t.heading().is_some()) {
        add(Act::Turn(5.0), cell(Sym::TurnLeft, "|Place|Turn left", Key::of(KeyCode::KeyQ), "Turns by 5 degrees, with Shift by 45"));
        add(Act::Turn(-5.0), cell(Sym::TurnRight, "|Place|Turn right", Key::of(KeyCode::KeyE), "Turns by 5 degrees, with Shift by 45"));
    }
    if let Some((i, t)) = chosen {
        add(Act::Delete, cell(Sym::Remove, "|Place|Delete", Key::of(KeyCode::Delete), "Takes the object off the track"));
        if t.width().is_some() {
            add(Act::Widen(-1.0), cell(Sym::Narrow, "|Place|Narrower", Key::of(KeyCode::NumpadSubtract), "Changes the width by one metre"));
            add(Act::Widen(1.0), cell(Sym::Wide, "|Place|Wider", Key::of(KeyCode::NumpadAdd), "Changes the width by one metre"));
        }
        if p.placer.plan.number(i).is_some() {
            add(Act::Order(false), cell(Sym::Up, "|Place|Earlier", Key::of(KeyCode::PageUp), "Changes the place in the start order"));
            add(Act::Order(true), cell(Sym::Down, "|Place|Later", Key::of(KeyCode::PageDown), "Changes the place in the start order"));
        }
    }
    let (what, shown): (Vec<Act>, Vec<Cell>) = all.into_iter().unzip();
    if let Some(i) = cells(ui, kit, 3, &shown) {
        let shift = ui.input(|i| i.modifiers.shift);
        acts.push(match what[i] {
            Act::Turn(d) if shift => Act::Turn(d * 9.0),
            a => a,
        });
    }
}
