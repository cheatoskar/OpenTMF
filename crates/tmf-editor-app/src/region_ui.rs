//! What the panel offers for a box of cells (`toolbox.rs`). Draft: the original has nothing like it.

use egui::{Color32, Pos2, Ui};
use tmf_place::Text;
use tmf_scene::Ground;
use winit::keyboard::KeyCode;

use crate::keys::Key;
use crate::placing::Act as Objects;
use crate::panel::{self, CHOSEN, Kit, WIDTH};
use crate::region_run::{Act, Mark, Shown};
use crate::symbols::Sym;
use crate::toolbox::{Cell, cell, cells, overlap};
use crate::ui::UiAction;

const TEXT: f32 = 14.0;

/// Edge lengths at the box in the picture.
pub fn lengths(ui: &Ui, s: &Shown) {
    let ppp = ui.ctx().pixels_per_point();
    let shown: Vec<_> = s.lengths.iter().map(|([x, y], t)| (Pos2::new(x / ppp, y / ppp), t.clone())).collect();
    panel::labels(ui, &shown);
}

/// `ground`: that of the whole track, where it can be chosen.
pub fn ui(ui: &mut Ui, s: &Shown, ground: Option<Ground>, kit: &mut Kit, out: &mut Vec<UiAction>) {
    let paste = || cell(Sym::Area(Act::Paste), "|Region|Paste", Key::ctrl(KeyCode::KeyV), "Hangs what you copied at the cursor; a click sets it").enabled(s.can_paste).on(s.pasting);
    if s.pasting {
        let turn = cell(Sym::Area(Act::Turn), "|Tools|Turn", Key::of(KeyCode::ControlRight), "Turns the block by a quarter. The right mouse button does the same");
        match cells(ui, kit, 3, &[turn, overlap(s.free)]) {
            Some(0) => out.push(UiAction::Rotate),
            Some(_) => out.push(UiAction::Region(Act::Free)),
            None => {}
        }
    } else if matches!(s.mark, Mark::Done(_)) {
        let of = |act: Act, name, key, what| (act, cell(Sym::Area(act), name, key, what).enabled(s.count.0 + s.things > 0));
        let fill = s.fill.0 > 0 && s.block.is_some();
        let kinds = s.count.0 > 0 && s.block.as_ref().is_some_and(|b| b.1);
        // What fills the area, the clipboard, what moves it, the area itself.
        let (acts, all): (Vec<Act>, Vec<Cell>) = [
            (Act::Fill, cell(Sym::Area(Act::Fill), "|Region|Fill", Key::of(KeyCode::KeyL), "Puts the chosen block into every free cell of the area").enabled(fill).on(s.fill.1)),
            (Act::Replace, cell(Sym::Area(Act::Replace), "|Region|Replace", Key::of(KeyCode::KeyH), "Swaps all blocks of one kind for the chosen block").enabled(kinds).on(s.kinds.is_some())),
            of(Act::Clear, "|Region|Empty", Key::of(KeyCode::Delete), "Takes all blocks out of the area"),
            of(Act::Copy, "|Region|Copy", Key::ctrl(KeyCode::KeyC), "Remembers the blocks of the area"),
            of(Act::Cut, "|Region|Cut", Key::ctrl(KeyCode::KeyX), "Remembers the blocks and takes them away"),
            (Act::Paste, paste()),
            of(Act::Move, "|Region|Move", Key::of(KeyCode::KeyM), "Takes the blocks to another place"),
            of(Act::Turn, "|Region|Turn", Key::of(KeyCode::KeyT), "Turns the area by a quarter"),
            of(Act::Mirror, "|Region|Mirror", Key::of(KeyCode::KeyN), "Swaps left and right as you see it"),
            (Act::Taller(true), cell(Sym::Up, "|Region|Taller", Key::shift(KeyCode::PageUp), "Takes one more level into the area")),
            (Act::Taller(false), cell(Sym::Down, "|Region|Lower", Key::shift(KeyCode::PageDown), "Leaves the top level out of the area")),
            (Act::Free, overlap(s.free)),
        ]
        .into_iter()
        .unzip();
        if let Some(i) = cells(ui, kit, 3, &all) {
            out.push(UiAction::Region(acts[i]));
        }
    } else if s.can_paste && cells(ui, kit, 3, &[paste()]).is_some() {
        out.push(UiAction::Region(Act::Paste));
    }
    lines(ui, s, kit, out);
    if let Some(now) = ground.filter(|_| !s.pasting && !matches!(s.mark, Mark::Done(_) | Mark::Second(_))) {
        kit.title(ui, "Ground of the whole track");
        let all = GROUNDS.map(|(g, name, what)| cell(Sym::Ground(g), name, None, what).on(g == now));
        if let Some(i) = cells(ui, kit, 4, &all) {
            out.push(UiAction::Objects(Objects::Ground(GROUNDS[i].0)));
        }
    }
}

const GROUNDS: [(Ground, &str, &str); 4] = [
    (Ground::Grass, "|Ground|Grass", "The lawn of the stadium"),
    (Ground::Asphalt, "|Ground|Asphalt", "Grips like the road"),
    (Ground::Sand, "|Ground|Sand", "Slow like grass, but the brakes bite"),
    (Ground::Moon, "|Ground|Moon", "Loose dust: the car slides and takes long to stop"),
];

fn lines(ui: &mut Ui, s: &Shown, kit: &mut Kit, out: &mut Vec<UiAction>) {
    let tr = kit.tr;
    // Not the menus' font: too thin to read at this size.
    let plain = |ui: &mut Ui, t: String, colour| _ = ui.label(egui::RichText::new(t).size(TEXT).color(colour));
    let say = |ui: &mut Ui, t: Text, colour| plain(ui, t.show(&|id| tr.tr(id).to_string()), colour);
    if s.pasting {
        match s.counts {
            ([_, _, 0], true) => {}
            ([_, _, out], true) => say(ui, Text::new("%1 blocks do not fit, moving is all or none").with(out), panel::BAD),
            ([set, over, out], false) => {
                say(ui, Text::new("Green: %1 are set").with(set - over), Color32::from_rgb(150, 230, 140));
                if over > 0 {
                    say(ui, Text::new("Yellow: %1 take the place of others").with(over), CHOSEN);
                }
                if out > 0 {
                    say(ui, Text::new("Red: %1 are left out").with(out), panel::BAD);
                }
            }
        }
    } else if let (Mark::Second(_), Some(n)) = (s.mark, s.size) {
        say(ui, Text::new("%1 x %2 x %3 cells").with(n[0]).with(n[1]).with(n[2]), Color32::WHITE);
    } else if let (Mark::Done(_), Some(n)) = (s.mark, s.size) {
        say(ui, Text::new("%1 x %2 x %3 cells, %4 blocks").with(n[0]).with(n[1]).with(n[2]).with(s.count.0), Color32::WHITE);
        if s.things > 0 {
            say(ui, Text::new("%1 objects and free pieces go with them").with(s.things), Color32::WHITE);
        }
        if s.count.1 > 0 {
            say(ui, Text::new("%1 blocks reach out and stay").with(s.count.1), panel::BAD);
        }
        if s.fill.1 {
            say(ui, Text::new("Place up to %1 blocks?").with(s.fill.0), CHOSEN);
            match kit.row(ui, &["|Region|Yes, fill", "|Region|No"], |i| i == 0) {
                Some(0) => out.push(UiAction::Region(Act::Fill)),
                Some(_) => out.push(UiAction::Region(Act::Leave)),
                None => {}
            }
        } else {
            match &s.block {
                Some((name, _)) => say(ui, Text::new("Fill with: %1 (up to %2)").with(name).with(s.fill.0), CHOSEN),
                None => say(ui, "Choose a block below to fill with".into(), CHOSEN),
            }
        }
    }
    if let Some(kinds) = &s.kinds {
        kit.title(ui, "Replace which block?");
        for (i, (name, n)) in kinds.iter().enumerate() {
            if kit.raw_button(ui, &format!("{n}  {name}"), false, WIDTH) {
                out.push(UiAction::Region(Act::ReplaceKind(i)));
            }
        }
    }
    if let Some(note) = &s.note {
        let t = kit.say(note).replace('\n', " ");
        plain(ui, t, panel::BAD);
    }
}
