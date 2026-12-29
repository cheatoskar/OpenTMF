//! The tools of the editor "OpenTMF" in one panel at the top left: four groups, below them what the next click does and
//! only what belongs to the tool in use. Draft: the original has nothing like it.

use std::sync::atomic::{AtomicBool, Ordering};

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Ui, vec2};
use tmf_place::{Text, Tool};
use winit::keyboard::KeyCode;

use crate::keys::Key;
use crate::panel::{self, Kit};
use crate::pieces::OwnBlocks;
use crate::placing::{Act, Placing};
use crate::region_run::{Act as Area, Mark};
use crate::state::EditorState;
use crate::symbols::{Sym, draw};
use crate::ui::{HudInfo, UiAction, ViewFlags};
use crate::{pieces_ui, placing_ui, region_ui};

/// The groups; the open one takes the clicks into the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Blocks,
    /// A box of cells.
    Area,
    /// Things of the added game modes.
    Objects,
    /// Own blocks, which know no cells.
    Free,
}

/// In the order of [`Tab`].
const NAMES: [&str; 4] = ["|Tools|Blocks", "|Tools|Area", "|Tools|Objects", "|Tools|Free"];

/// Only the head of the panel is shown. Holds for every track until the program ends.
static FOLDED: AtomicBool = AtomicBool::new(false);

/// `Some` in the editor with our additions.
pub struct Shown {
    pub tab: Tab,
    /// Which groups there are, in the order of [`Tab`].
    pub offered: [bool; 4],
    /// The next click takes the block under the pointer into the hand.
    pub taking: bool,
}

pub fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    if lang == "de" { GERMAN } else { &[] }
}

const GERMAN: &[(&str, &str)] = &[
    ("|Tools|OpenTMF", "OpenTMF"),
    ("|Tools|Blocks", "Blöcke"),
    ("|Tools|Area", "Bereich"),
    ("|Tools|Objects", "Objekte"),
    ("|Tools|Free", "Frei"),
    ("Build with the blocks of the game", "Mit den Blöcken des Spiels bauen"),
    ("Mark many cells at once: fill, copy, move, turn, mirror", "Viele Felder auf einmal: füllen, kopieren, verschieben, drehen, spiegeln"),
    ("Item boxes, gates, platforms, portals and other things of the add-ons", "Item-Boxen, Tore, Plattformen, Portale und was die Erweiterungen sonst haben"),
    ("3D models and blocks of the game anywhere, turned, tilted, in any size", "3D-Modelle und Blöcke des Spiels an jeder Stelle, gedreht, geneigt, in jeder Größe"),
    ("|Tools|Turn", "Drehen"),
    ("Turns the block by a quarter. The right mouse button does the same", "Dreht den Block um eine Vierteldrehung. Die rechte Maustaste tut dasselbe"),
    ("|Tools|Take", "Aufnehmen"),
    ("Click a block on the track to build with the same one", "Klick einen Block auf der Strecke an, um mit dem gleichen weiterzubauen"),
    ("|Tools|Overlap", "Ineinander"),
    ("Blocks may stand in each other. Off again for every track", "Blöcke dürfen ineinander stehen. Bei jeder Strecke zuerst aus"),
    ("|Tools|Test", "Testfahrt"),
    ("Drives the track from its start", "Fährt die Strecke vom Start aus"),
    ("|Tools|Grid", "Raster"),
    ("Shows the cells on the ground", "Zeigt die Felder auf dem Boden"),
    ("|Tools|Camera", "Kamera"),
    ("Arrows to turn and tilt the view", "Pfeile zum Drehen und Neigen der Sicht"),
    ("Ground of the whole track", "Boden der ganzen Strecke"),
    ("|Ground|Grass", "Gras"),
    ("|Ground|Asphalt", "Asphalt"),
    ("|Ground|Sand", "Sand"),
    ("|Ground|Moon", "Mond"),
    ("The lawn of the stadium", "Der Rasen des Stadions"),
    ("Grips like the road", "Greift wie die Straße"),
    ("Slow like grass, but the brakes bite", "Langsam wie Gras, aber die Bremsen packen zu"),
    ("Loose dust: the car slides and takes long to stop", "Loser Staub: Das Auto rutscht und braucht lange zum Anhalten"),
    ("Choose a block below.", "Wähle unten einen Block."),
    ("Click: place the block. Right click: turn it. Wheel: height.", "Klick: Block setzen. Rechtsklick: drehen. Mausrad: Höhe."),
    ("Hold and drag: a whole row. Right click: turn. Wheel: height.", "Halten und ziehen: ganze Reihe. Rechtsklick: drehen. Mausrad: Höhe."),
    ("Hold and drag: change the ground.", "Halten und ziehen: Boden ändern."),
    ("Click: remove the block. Esc: done.", "Klick: Block entfernen. Esc: fertig."),
    ("Click a block to change its picture. Esc: done.", "Klick einen Block an, um sein Bild zu ändern. Esc: fertig."),
    ("Click a block to take the same one. Esc: cancel.", "Klick einen Block an, um den gleichen zu nehmen. Esc: abbrechen."),
    ("Click: the test drive starts. Esc: cancel.", "Klick: Die Testfahrt beginnt. Esc: abbrechen."),
    ("Drag: move the view. Right button: turn it. Esc: done.", "Ziehen: Sicht verschieben. Rechte Taste: drehen. Esc: fertig."),
    ("Move to the other corner, then press the key again.", "Geh zur anderen Ecke und drück die Taste noch einmal."),
    ("Click: first corner. Wheel: height.", "Klick: erste Ecke. Mausrad: Höhe."),
    ("Click: opposite corner. Wheel: height.", "Klick: gegenüberliegende Ecke. Mausrad: Höhe."),
    ("Click: set it here. Right click: turn. Esc: done.", "Klick: hier absetzen. Rechtsklick: drehen. Esc: fertig."),
    ("Choose what happens to the area. Esc: mark another one.", "Wähle, was mit dem Bereich geschieht. Esc: anderen markieren."),
    ("Choose an object below, or click a placed one.", "Wähle unten ein Objekt oder klick ein gesetztes an."),
    ("Drag it to move it. Right click: turn. Esc: let go.", "Ziehen verschiebt es. Rechtsklick: drehen. Esc: loslassen."),
    ("Drag it to move it. Right click: turn. Wheel: height. Esc: let go.", "Ziehen verschiebt es. Rechtsklick: drehen. Mausrad: Höhe. Esc: loslassen."),
    ("Choose a block below, or click a placed one.", "Wähle unten einen Block oder klick einen gesetzten an."),
    ("Click the block that gets an opening. Esc: cancel.", "Klick den Block an, der eine Öffnung bekommt. Esc: abbrechen."),
    ("Hold and drag: move the opening. Enter: cut it out. Esc: cancel.", "Halten und ziehen: Öffnung verschieben. Eingabe: ausschneiden. Esc: abbrechen."),
    ("Click: place it. Right click: turn. Wheel: height. Esc: put it away.", "Klick: absetzen. Rechtsklick: drehen. Mausrad: Höhe. Esc: weglegen."),
];

/// A button with a symbol, its name below and its key in the corner.
pub struct Cell {
    pub sym: Sym,
    pub name: &'static str,
    pub key: Option<Key>,
    pub what: &'static str,
    pub enabled: bool,
    pub on: bool,
}

pub fn cell(sym: Sym, name: &'static str, key: impl Into<Option<Key>>, what: &'static str) -> Cell {
    Cell { sym, name, key: key.into(), what, enabled: true, on: false }
}

impl Cell {
    #[must_use]
    pub fn on(mut self, on: bool) -> Cell {
        self.on = on;
        self
    }

    #[must_use]
    pub fn enabled(mut self, yes: bool) -> Cell {
        self.enabled = yes;
        self
    }
}

const HIGH: f32 = 50.0;
const NAME: f32 = 13.0;
const KEY: f32 = 11.0;

/// Cells side by side over the whole width, `columns` in a row; the number of the clicked one.
pub fn cells(ui: &mut Ui, kit: &Kit, columns: usize, all: &[Cell]) -> Option<usize> {
    let gap = 4.0;
    let width = (ui.available_width() - gap * (columns as f32 - 1.0)) / columns as f32;
    let mut hit = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        for (r, row) in all.chunks(columns).enumerate() {
            ui.horizontal(|ui| {
                for (c, cell) in row.iter().enumerate() {
                    if show(ui, kit, width, cell) {
                        hit = Some(r * columns + c);
                    }
                }
            });
        }
    });
    hit
}

fn show(ui: &mut Ui, kit: &Kit, width: f32, c: &Cell) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(width, HIGH), if c.enabled { Sense::click() } else { Sense::hover() });
    kit.note_spot(ui, c.name, r);
    let (name, key) = (kit.t(c.name), c.key.map(|k| k.shown(kit)));
    let ink = panel::button_back(ui, r, c.on, c.enabled, resp.hovered());
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let wide = |text: &str, size: f32| p.layout_no_wrap(text.to_string(), FontId::proportional(size), ink).size().x;
    let fit = |text: &str, size: f32, room: f32| size * (room / wide(text, size).max(1.0)).min(1.0);
    // The symbol gives way to a long name of a key.
    let room = key.as_ref().map_or(0.0, |k| wide(k, KEY) + 8.0);
    let at = r.center().x.min(r.right() - room - 11.0).max(r.left() + 14.0);
    draw(&p, c.sym, Rect::from_center_size(Pos2::new(at, r.top() + 17.0), vec2(22.0, 22.0)), ink);
    p.text(r.center_bottom() - vec2(0.0, 2.0), Align2::CENTER_BOTTOM, &name, FontId::proportional(fit(&name, NAME, width - 6.0)), ink);
    if let Some(k) = &key {
        let faint = if c.on || resp.hovered() { ink } else { Color32::from_gray(190) };
        let size = fit(k, KEY, r.right() - at - 17.0);
        p.text(r.right_top() + vec2(-4.0, 2.0), Align2::RIGHT_TOP, k, FontId::proportional(size), faint);
    }
    let resp = resp.on_hover_ui(|ui| {
        ui.strong(key.map_or(name.clone(), |k| format!("{name} [{k}]")));
        ui.label(kit.t(c.what));
    });
    resp.clicked() && c.enabled
}

/// What the next click into the picture does.
fn next_click(st: &EditorState, hud: &HudInfo, own: &Shown, placing: Option<&Placing>, pieces: Option<&OwnBlocks>) -> Text {
    if hud.freelook {
        return Text::new("Drag: move the view. Right button: turn it. Esc: done.");
    }
    match own.tab {
        Tab::Blocks if own.taking => Text::new("Click a block to take the same one. Esc: cancel."),
        Tab::Blocks if hud.test_mode => Text::new("Click: the test drive starts. Esc: cancel."),
        Tab::Blocks if st.erase => Text::new("Click: remove the block. Esc: done."),
        Tab::Blocks if st.skin_tool => Text::new("Click a block to change its picture. Esc: done."),
        Tab::Blocks if st.copy_anchor.is_some() => Text::new("Move to the other corner, then press the key again."),
        Tab::Blocks if st.toolbar.selected().is_none() => Text::new("Choose a block below."),
        Tab::Blocks if st.terrain_selected().is_some() => Text::new("Hold and drag: change the ground."),
        Tab::Blocks if st.drag_kind().is_some() => Text::new("Hold and drag: a whole row. Right click: turn. Wheel: height."),
        Tab::Blocks => Text::new("Click: place the block. Right click: turn it. Wheel: height."),
        Tab::Area => match hud.region.as_ref().map(|r| (r.pasting, r.mark)) {
            Some((true, _)) => Text::new("Click: set it here. Right click: turn. Esc: done."),
            Some((_, Mark::Done(_))) => Text::new("Choose what happens to the area. Esc: mark another one."),
            Some((_, Mark::Second(_))) => Text::new("Click: opposite corner. Wheel: height."),
            _ => Text::new("Click: first corner. Wheel: height."),
        },
        Tab::Objects => match placing.map(|p| (p.placer.tool(), p.placer.selected)) {
            Some((Tool::Select, None)) | None => Text::new("Choose an object below, or click a placed one."),
            Some((Tool::Select, _)) => Text::new("Drag it to move it. Right click: turn. Esc: let go."),
            Some((tool, _)) => placing.and_then(|p| p.placer.refused()).map_or_else(|| tool.hint(), |r| r.1),
        },
        Tab::Free if pieces.is_some_and(|o| o.tunnel().is_some()) => pieces.and_then(OwnBlocks::tunnel).map_or(Text::new(""), |t| t.hint()),
        Tab::Free if pieces.is_some_and(OwnBlocks::choosing) => Text::new("Click the block that gets an opening. Esc: cancel."),
        Tab::Free if pieces.is_some_and(|o| o.work().is_some()) => Text::new("Hold and drag: move the opening. Enter: cut it out. Esc: cancel."),
        Tab::Free => match pieces.map(|o| (o.held.is_some(), o.selected.is_some())) {
            Some((true, _)) => Text::new("Click: place it. Right click: turn. Wheel: height. Esc: put it away."),
            Some((_, true)) => Text::new("Drag it to move it. Right click: turn. Wheel: height. Esc: let go."),
            _ => Text::new("Choose a block below, or click a placed one."),
        },
    }
}

/// `pill`: the editor's small bar with leave, save and help; the panel ends above it. `labels`: window points.
#[allow(clippy::too_many_arguments)]
pub fn ui(
    ui: &mut Ui,
    st: &EditorState,
    hud: &HudInfo,
    own: &Shown,
    view: &mut ViewFlags,
    mut placing: Option<&mut Placing>,
    mut pieces: Option<&mut OwnBlocks>,
    kit: &mut Kit,
    pill: Rect,
    labels: &[(Pos2, Text)],
    out: &mut Vec<UiAction>,
    panels: &mut Vec<Rect>,
) {
    let screen = ui.max_rect();
    match own.tab {
        Tab::Objects => {
            let shown: Vec<_> = labels.iter().map(|(at, t)| (*at, kit.say(t))).collect();
            panel::labels(ui, &shown);
        }
        Tab::Area => {
            if let Some(r) = &hud.region {
                region_ui::lengths(ui, r);
            }
        }
        _ => {}
    }
    let line = next_click(st, hud, own, placing.as_deref(), pieces.as_deref());
    let height = pill.top() - screen.top() - 60.0;
    panels.push(panel::sheet(ui.ctx(), "toolbox", screen.min + vec2(8.0, 30.0), height, |ui| {
        // A question or a list the player has to answer opens the panel.
        let waits = own.tab == Tab::Area && hud.region.as_ref().is_some_and(|r| r.fill.1 || r.kinds.is_some());
        let open = waits || !FOLDED.load(Ordering::Relaxed);
        let now = if open { String::new() } else { kit.t(NAMES[own.tab as usize]) };
        if kit.fold_line(ui, "|Tools|OpenTMF", &now, open) {
            FOLDED.store(open, Ordering::Relaxed);
        }
        if !open {
            return;
        }
        tabs(ui, kit, own, out);
        let line = kit.say(&line);
        kit.band(ui, &line);
        match own.tab {
            Tab::Blocks => blocks(ui, st, hud, own, view, kit, out),
            Tab::Area => {
                if let Some(r) = &hud.region {
                    region_ui::ui(ui, r, placing.as_deref().and_then(Placing::ground), kit, out);
                }
            }
            Tab::Objects => {
                if let Some(p) = placing.as_deref_mut() {
                    let mut acts: Vec<Act> = Vec::new();
                    placing_ui::tools(ui, p, kit, &mut acts);
                    out.extend(acts.into_iter().map(UiAction::Objects));
                }
            }
            Tab::Free => {
                if let Some(o) = pieces.as_deref_mut() {
                    let mut acts = Vec::new();
                    pieces_ui::tools(ui, o, kit, &mut acts);
                    out.extend(acts.into_iter().map(UiAction::Own));
                }
            }
        }
    }));
}

fn tabs(ui: &mut Ui, kit: &Kit, own: &Shown, out: &mut Vec<UiAction>) {
    let all = [
        (Tab::Blocks, cell(Sym::Blocks, "|Tools|Blocks", None, "Build with the blocks of the game")),
        (Tab::Area, cell(Sym::Area(Area::Select), "|Tools|Area", Key::of(KeyCode::KeyB), "Mark many cells at once: fill, copy, move, turn, mirror")),
        (Tab::Objects, cell(Sym::Objects, "|Tools|Objects", Key::of(KeyCode::KeyP), "Item boxes, gates, platforms, portals and other things of the add-ons")),
        (Tab::Free, cell(Sym::Area(Area::Own), "|Tools|Free", Key::of(KeyCode::KeyO), "3D models and blocks of the game anywhere, turned, tilted, in any size")),
    ];
    let (names, shown): (Vec<Tab>, Vec<Cell>) = all.into_iter().filter(|(t, _)| own.offered[*t as usize]).map(|(t, c)| (t, c.on(t == own.tab))).unzip();
    if let Some(i) = cells(ui, kit, shown.len(), &shown) {
        out.push(UiAction::Tab(names[i]));
    }
}

fn blocks(ui: &mut Ui, st: &EditorState, hud: &HudInfo, own: &Shown, view: &mut ViewFlags, kit: &Kit, out: &mut Vec<UiAction>) {
    let all = [
        cell(Sym::Area(Area::Turn), "|Tools|Turn", Key::of(KeyCode::ControlRight), "Turns the block by a quarter. The right mouse button does the same"),
        cell(Sym::Take, "|Tools|Take", Key::of(KeyCode::KeyI), "Click a block on the track to build with the same one").on(own.taking),
        overlap(st.free_build),
        cell(Sym::Flag, "|Tools|Test", Key::of(KeyCode::F5), "Drives the track from its start"),
        cell(Sym::Grid, "|Tools|Grid", Key::of(KeyCode::KeyG), "Shows the cells on the ground").on(hud.helpers),
        cell(Sym::Camera, "|Tools|Camera", Key::of(KeyCode::F2), "Arrows to turn and tilt the view").on(view.camera_pad),
    ];
    match cells(ui, kit, 3, &all) {
        Some(0) => out.push(UiAction::Rotate),
        Some(1) => out.push(UiAction::Take),
        Some(2) => out.push(UiAction::Region(Area::Free)),
        Some(3) => out.push(UiAction::TestDrive),
        Some(4) => out.push(UiAction::ToggleHelpers),
        Some(_) => view.camera_pad = !view.camera_pad,
        None => {}
    }
}

pub fn overlap(on: bool) -> Cell {
    cell(Sym::Area(Area::Free), "|Tools|Overlap", Key::of(KeyCode::KeyF), "Blocks may stand in each other. Off again for every track").on(on)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything in the sources of the panel that looks like a sentence or carries a context is translated.
    #[test]
    fn every_text_has_a_translation() {
        let mut c = tmf_menu::scene::Catalog::default();
        panel::add_texts(&mut c, "de");
        let mut found = 0;
        for source in [include_str!("toolbox.rs"), include_str!("placing_ui.rs"), include_str!("pieces_ui.rs"), include_str!("region_ui.rs"), include_str!("keys.rs")] {
            let code = source.split("#[cfg(test)]").next().unwrap_or("");
            let code: String = code.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
            for id in code.split('"').skip(1).step_by(2) {
                let words = id.starts_with(|c: char| c.is_ascii_uppercase()) && id.contains(' ') && id.is_ascii();
                if id.starts_with('|') || words {
                    found += 1;
                    assert!(c.knows(id) || GERMAN.iter().chain(crate::keys::GERMAN).chain(pieces_ui::texts("de")).any(|g| g.1 == id), "{id}");
                }
            }
        }
        assert!(found > 100, "{found}");
    }
}
