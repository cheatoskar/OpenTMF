//! The panel and the notices of [`Placing`]; the objects themselves are tiles of the bar (`ui.rs`). Draft, see `panel.rs`.

use egui::{Color32, Pos2, Rect, Ui, vec2};
use tmf_place::{Text, Tool};

use crate::panel::{self, Kit, WIDTH};
use crate::placing::{Act, Notice, Placing};

/// Things named in a notice; the rest is counted.
const NAMED: usize = 6;

/// `pill`: the editor's small bar with leave, save and help; the panel ends above it. `labels`: window points.
pub fn ui(ui: &mut Ui, p: &mut Placing, kit: &mut Kit, pill: Rect, labels: &[(Pos2, Text)], acts: &mut Vec<Act>, panels: &mut Vec<Rect>) {
    let screen = ui.max_rect();
    if p.open {
        let shown: Vec<_> = labels.iter().map(|(at, t)| (*at, kit.say(t))).collect();
        panel::labels(ui, &shown);
        let height = pill.top() - screen.top() - 60.0;
        panels.push(panel::sheet(ui.ctx(), "objects", screen.min + vec2(8.0, 30.0), height, |ui| tools(ui, p, kit, acts)));
    }
    notice(ui, p, kit, acts, panels);
}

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

fn tools(ui: &mut Ui, p: &mut Placing, kit: &mut Kit, acts: &mut Vec<Act>) {
    kit.title(ui, "|Place|Objects");
    let hint = kit.say(&p.placer.tool().hint());
    kit.label(ui, &hint, Color32::WHITE);
    if kit.options(ui, &mut p.placer) {
        acts.push(Act::Grid);
    }
    if p.tools.items
        && panel::has_boxes(&p.placer)
        && let Some(set) = kit.items(ui, p.allowed)
    {
        acts.push(Act::Allow(set));
    }
    if p.tools.collision {
        ui.add_space(6.0);
        if kit.button(ui, "Cars hit each other", p.collides(), WIDTH) {
            acts.push(Act::Collide(!p.collides()));
        }
    }
    kit.title(ui, "|Place|Players");
    if let Some(i) = kit.row(ui, &["1", "2", "3", "4"], |i| p.players == i + 1) {
        acts.push(Act::Players(i + 1));
    }
    match kit.row(ui, &["|Place|Test drive", "|Place|Check"], |_| false) {
        Some(0) => acts.push(Act::Drive),
        Some(_) => acts.push(Act::Check),
        None => {}
    }
    if let Some(all) = &p.problems
        && let Some(i) = kit.problems(ui, all)
    {
        acts.push(Act::Show(i));
    }
    debug_assert!(p.placer.tool() != Tool::Start, "blocks bring the start");
}
