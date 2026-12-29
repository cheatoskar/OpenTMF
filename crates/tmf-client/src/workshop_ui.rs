//! The panels of the workshop, with the widgets of the track editor's added panel (`tmf_editor_app::panel`). Draft: the
//! original has no such screen to compare with. All words go through the catalogue, see `workshop_text.rs`.

use std::path::PathBuf;

use egui::{Color32, Pos2, Rect, Ui, vec2};
use tmf_editor_app::orig::OrigUi;
use tmf_editor_app::panel::{self, BAD, Kit, WIDTH};
use tmf_menu::scene::Catalog;
use tmf_place::{Problem, Text, Tool};
use tmf_track3d::author::{KINDS, Reach};

use crate::workshop::{Edit, Folder, Page, Question, Workshop};
use crate::workshop_text;

/// Draft: the credit of a 3D track on the original loading screen, as a line of its own under "Press any key".
pub fn credit(s: &mut tmf_menu::screens::Screen, text: &str) {
    let Some(mut label) = s.root.find("LabelPressKey").cloned() else { return };
    label.id = Some("LabelCredit".into());
    label.pos[1] -= 0.08;
    s.root.children.push(label);
    s.runtime.set("/LabelCredit", text);
    s.runtime.literal.insert("/LabelCredit".into());
    s.runtime.styles.insert("/LabelCredit".into(), "TextRaceMessage".into());
}

/// egui with the game's font, and what it leaves for the painter.
pub struct Face {
    ctx: egui::Context,
    orig: Option<OrigUi>,
    tr: Catalog,
    pub events: Vec<egui::Event>,
    pub jobs: Vec<egui::ClippedPrimitive>,
    pub textures: Vec<egui::TexturesDelta>,
    pub ppp: f32,
    /// A text field has the keyboard.
    pub typing: bool,
    size: [u32; 2],
    pub(crate) panels: Vec<Rect>,
}

impl Face {
    pub fn new(packs: Option<PathBuf>, lang: String) -> Face {
        let mut tr = panel::catalog(packs.as_deref(), &lang);
        tr.add_missing(workshop_text::texts(&lang));
        let orig = packs.and_then(|p| OrigUi::load(&p, &lang).inspect_err(|e| eprintln!("Workshop: game font not available: {e}")).ok());
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        // The hints are egui's small text, which is too small to read here.
        ctx.all_styles_mut(|s| {
            s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
            s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        });
        Face { ctx, orig, tr, events: Vec::new(), jobs: Vec::new(), textures: Vec::new(), ppp: 1.0, typing: false, size: [1, 1], panels: Vec::new() }
    }

    pub fn resize(&mut self, size: [u32; 2]) {
        self.size = size;
        // The longest panel needs some 800 points; a smaller window scrolls instead of getting unreadable.
        self.ppp = (size[1] as f32 / 900.0).clamp(1.0, 2.5);
    }

    pub fn point(&self, px: [f32; 2]) -> Pos2 {
        Pos2::new(px[0] / self.ppp, px[1] / self.ppp)
    }

    pub fn over(&self, px: Option<[f32; 2]>) -> bool {
        px.is_some_and(|p| self.panels.iter().any(|r| r.contains(self.point(p))))
    }

    fn kit(&mut self) -> Kit<'_> {
        Kit { orig: self.orig.as_mut(), tr: &self.tr }
    }
}

/// What a click asks for; done after the panels, which borrow the page.
enum Do {
    Files(PathBuf),
    Take(PathBuf),
    Store,
    Open(PathBuf),
    Drive(PathBuf),
    Share(PathBuf, String),
    Delete(PathBuf),
    Quit,
    Library,
    Leave,
    Save,
    Trial,
    Say(&'static str),
}

pub fn frame(w: &mut Workshop) {
    let labels = w.labels();
    let (size, ppp) = (w.face.size, w.face.ppp);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(size[0] as f32 / ppp, size[1] as f32 / ppp));
    let ctx = w.face.ctx.clone();
    ctx.set_pixels_per_point(ppp);
    let raw = egui::RawInput { screen_rect: Some(screen), max_texture_side: Some(8192), events: std::mem::take(&mut w.face.events), ..Default::default() };
    let mut todo = Vec::new();
    let mut panels = Vec::new();
    let full = ctx.run_ui(raw, |ui| {
        // Egui may lay out twice; only the last pass counts.
        todo.clear();
        panels.clear();
        let names: Vec<_> = labels.iter().map(|(px, text)| (w.face.point(*px), w.face.kit().say(text))).collect();
        panel::labels(ui, &names);
        panels.push(panel::sheet(ui.ctx(), "workshop", Pos2::new(8.0, 8.0), screen.height() - 36.0, |ui| panel(w, ui, &mut todo)));
    });
    w.face.typing = ctx.egui_wants_keyboard_input();
    w.face.panels = panels;
    w.face.textures.push(full.textures_delta);
    w.face.jobs = ctx.tessellate(full.shapes, full.pixels_per_point);
    for d in todo {
        w.note = None;
        match d {
            Do::Files(dir) => w.page = Page::Files(Folder::open(dir)),
            Do::Take(f) => w.take_file(f),
            Do::Store => w.store_import(),
            Do::Open(dir) => w.open(dir),
            Do::Drive(file) => w.drive(file),
            Do::Share(dir, name) => w.share(dir, &name),
            Do::Delete(dir) => w.delete(&dir),
            Do::Quit => w.quit(),
            Do::Library => w.to_library(),
            Do::Leave => w.leave(),
            Do::Say(text) => w.say(text),
            Do::Save => w.save(),
            Do::Trial => w.trial(),
        }
    }
}

fn panel(w: &mut Workshop, ui: &mut Ui, todo: &mut Vec<Do>) {
    let busy = w.busy();
    let Workshop { page, face, question, players, root, note, .. } = w;
    let mut kit = face.kit();
    if let Some(what) = busy {
        let what = format!("{} ...", kit.t(what));
        return kit.heading(ui, &what);
    }
    if question.is_some() {
        return ask(question, page, &mut kit, ui, todo);
    }
    match page {
        Page::Library(list) => {
            kit.title(ui, "|Modes|3D Tracks");
            if kit.button(ui, "Import a model or a shared track", false, WIDTH) {
                todo.push(Do::Files(std::env::home_dir().unwrap_or_else(|| root.clone())));
            }
            kit.hint(ui, "Or drop a .glb or .otm3d file on this window.");
            kit.title(ui, "|Place|Players");
            if let Some(i) = kit.row(ui, &["1", "2", "3", "4"], |i| *players == i + 1) {
                *players = i + 1;
            }
            for t in list.iter() {
                kit.heading(ui, &t.name);
                if let Some(c) = &t.credit {
                    ui.small(c);
                }
                let all = ["|Track3d|Edit", "|Track3d|Delete", "|Track3d|Race", "|Track3d|Share"];
                match kit.row(ui, if t.finished { &all } else { &all[..2] }, |_| false) {
                    Some(0) => todo.push(Do::Open(t.dir.clone())),
                    Some(1) => *question = Some(Question::Delete { dir: t.dir.clone(), name: t.name.clone() }),
                    Some(2) => todo.push(Do::Drive(t.file())),
                    Some(_) => todo.push(Do::Share(t.dir.clone(), t.name.clone())),
                    None => {}
                }
            }
            ui.add_space(8.0);
            if kit.button(ui, "|Track3d|Back", false, WIDTH) {
                todo.push(Do::Leave);
            }
        }
        Page::Files(f) => {
            kit.title(ui, "Choose a file");
            let line = ui.add(egui::TextEdit::singleline(&mut f.typed).desired_width(WIDTH - 10.0));
            if line.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let path = PathBuf::from(f.typed.trim().trim_matches('"'));
                todo.push(if path.is_file() { Do::Take(path) } else { Do::Files(path) });
            }
            if let Some(up) = f.dir.parent()
                && kit.raw_button(ui, "..", false, WIDTH)
            {
                todo.push(Do::Files(up.into()));
            }
            let name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            for file in &f.files {
                if kit.raw_button(ui, &name(file), true, WIDTH) {
                    todo.push(Do::Take(file.clone()));
                }
            }
            for dir in &f.dirs {
                if kit.raw_button(ui, &format!("{}/", name(dir)), false, WIDTH) {
                    todo.push(Do::Files(dir.clone()));
                }
            }
            ui.add_space(8.0);
            if kit.button(ui, "|Track3d|Cancel", false, WIDTH) {
                todo.push(Do::Library);
            }
        }
        Page::Import(i) => {
            kit.title(ui, "|Track3d|New track");
            let c = &mut i.credit;
            let fields = [
                ("|Track3d|Name", &mut i.name),
                ("|Track3d|Title of the model", &mut c.title),
                ("|Track3d|Author", &mut c.author),
                ("|Track3d|Licence", &mut c.licence),
                ("|Track3d|Link", &mut c.link),
            ];
            for (label, text) in fields {
                ui.label(kit.t(label));
                ui.add(egui::TextEdit::singleline(text).desired_width(WIDTH - 10.0).char_limit(120));
            }
            kit.hint(ui, "Author and licence are shown when the track is loaded and stay with it when you share it. Share only what its licence allows.");
            for t in i.model.warnings.iter().take(5) {
                ui.small(t);
            }
            ui.add_space(8.0);
            match kit.row(ui, &["|Track3d|Import", "|Track3d|Cancel"], |_| false) {
                Some(0) => todo.push(Do::Store),
                Some(_) => todo.push(Do::Library),
                None => {}
            }
        }
        Page::Edit(e) => edit(e, &mut kit, question, ui, todo),
    }
    if let Some((text, bad)) = note {
        ui.add_space(6.0);
        ui.colored_label(if *bad { BAD } else { Color32::WHITE }, kit.say(text));
    }
}

fn ask(question: &mut Option<Question>, page: &mut Page, kit: &mut Kit, ui: &mut Ui, todo: &mut Vec<Do>) {
    match question {
        Some(Question::Unsaved { quit }) => {
            let on = if *quit { Do::Quit } else { Do::Library };
            kit.title(ui, "This track has unsaved changes");
            match kit.row(ui, &["|Track3d|Save", "|Track3d|Do not save", "|Track3d|Cancel"], |_| false) {
                Some(0) => {
                    if let Page::Edit(e) = page
                        && e.save().is_err()
                    {
                        // Once more in the panel, which says why.
                        *question = None;
                        todo.push(Do::Save);
                    } else {
                        todo.push(on);
                    }
                }
                Some(1) => todo.push(on),
                Some(_) => *question = None,
                None => {}
            }
        }
        Some(Question::Delete { dir, name }) => {
            let title = kit.say(&Text::new("Delete %1?").with(&name));
            kit.heading(ui, &title);
            kit.hint(ui, "Model, surfaces and everything placed on the track are gone from this computer for good. Files you shared stay.");
            match kit.row(ui, &["|Track3d|Delete", "|Track3d|Cancel"], |_| false) {
                Some(0) => todo.push(Do::Delete(dir.clone())),
                Some(_) => *question = None,
                None => {}
            }
        }
        None => {}
    }
}

/// `None`: the surface tool, which is not the placer's.
const TOOLS: [Option<Tool>; 20] = [
    Some(Tool::Select),
    None,
    Some(Tool::Start),
    Some(Tool::Finish),
    Some(Tool::Checkpoint),
    Some(Tool::Grid),
    Some(Tool::ItemBox),
    Some(Tool::BoxRow),
    Some(Tool::Plate),
    Some(Tool::Gate),
    Some(Tool::Join),
    Some(Tool::Switch),
    Some(Tool::Lift),
    Some(Tool::Jump),
    Some(Tool::Cube),
    Some(Tool::Tower),
    Some(Tool::Gravity),
    Some(Tool::Portal),
    Some(Tool::Surface),
    Some(Tool::Pitch),
];

fn edit(e: &mut Edit, kit: &mut Kit, question: &mut Option<Question>, ui: &mut Ui, todo: &mut Vec<Do>) {
    let response = ui.add(egui::TextEdit::singleline(&mut e.settings.name).desired_width(WIDTH - 10.0).char_limit(60));
    let mut changed = response.lost_focus();
    match kit.row(ui, &["|Track3d|Save", "|Place|Test drive", "|Track3d|Close"], |_| false) {
        Some(0) => todo.push(Do::Save),
        Some(1) => todo.push(Do::Trial),
        Some(_) if e.unsaved() => *question = Some(Question::Unsaved { quit: false }),
        Some(_) => todo.push(Do::Library),
        None => {}
    }
    kit.hint(ui, "The test drive starts in the middle of the view.");
    if let Some(i) = kit.row(ui, &["|Place|Undo", "|Place|Redo", "|Place|Check"], |_| false) {
        match i {
            2 => {
                e.check();
            }
            i => e.undo(i == 0),
        }
        return;
    }

    kit.title(ui, "|Track3d|Model");
    ui.horizontal(|ui| {
        ui.label(kit.t("|Track3d|Scale"));
        let mut scale = e.settings.scale;
        // Applied at the end of the change: a large model takes a moment.
        let id = ui.scope_id().with("scale");
        scale = ui.data(|d| d.get_temp(id)).unwrap_or(scale);
        let speed = f64::from(scale) * 0.005;
        let r = ui.add(egui::DragValue::new(&mut scale).speed(speed).range(1e-6..=1e6).max_decimals(6));
        if r.drag_stopped() || r.lost_focus() {
            ui.data_mut(|d| d.remove::<f32>(id));
            if scale != e.settings.scale {
                e.resize(0.0, scale / e.settings.scale);
            }
        } else if r.dragged() || r.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, scale));
        }
        if let Some((lo, hi)) = e.placer.world.bounds() {
            ui.label(format!("{:.0} x {:.0} m", hi.x - lo.x, hi.z - lo.z));
        }
    });
    if let Some(m) = road_width(e) {
        ui.small(kit.say(&Text::new("Road in the middle of the view: %1 m wide. A car is 2 m wide.").with(format!("{m:.0}"))));
    }
    match kit.row(ui, &["|Track3d|Turn 15", "|Track3d|Turn 90", "|Track3d|Tip over"], |_| false) {
        Some(0) => e.resize(15.0, 1.0),
        Some(1) => e.resize(90.0, 1.0),
        Some(_) if e.placer.plan.items().is_empty() => e.tilt(90.0),
        Some(_) => todo.push(Do::Say("Tip over works only before anything is placed.")),
        None => {}
    }

    ui.add_space(6.0);
    kit.hint(ui, "Camera: the right mouse button turns, Alt and the left one drag the track, the wheel zooms. Esc goes back.");
    for some in TOOLS.chunks(4) {
        let names: Vec<Text> = some.iter().map(|t| t.map_or(Text::new("|Track3d|Surface"), Tool::name)).collect();
        let names: Vec<&str> = names.iter().map(Text::id).collect();
        let now = |i: usize| some[i].map_or(e.surfaces, |t| !e.surfaces && e.placer.tool() == t);
        if let Some(i) = kit.row(ui, &names, now) {
            e.use_tool(some[i]);
        }
    }
    if e.surfaces {
        kit.hint(ui, "Click a face to give it the chosen surface.");
        surfaces(e, kit, ui);
    } else {
        ui.small(kit.say(&e.placer.tool().hint()));
        if kit.options(ui, &mut e.placer) {
            match e.placer.grid_behind_start(12) {
                Ok(new) => changed |= new,
                Err(text) => e.problems = Some(vec![Problem { text, item: None, stops: false }]),
            }
        }
    }
    if e.placer.edited && !ui.input(|i| i.pointer.any_down()) {
        e.placer.edited = false;
        changed = true;
    }
    if panel::has_boxes(&e.placer)
        && let Some(set) = kit.items(ui, e.settings.modes.items_allowed())
    {
        e.allow_items(set);
    }

    kit.title(ui, "|Track3d|Race");
    ui.horizontal(|ui| {
        ui.label(kit.t("|Track3d|Laps"));
        let r = ui.add(egui::DragValue::new(&mut e.settings.laps).range(1..=100));
        changed |= r.drag_stopped() || r.lost_focus();
    });
    let mut hit = e.needs.contains(&"collision");
    if ui.checkbox(&mut hit, kit.t("Cars hit each other")).changed() {
        e.needs.retain(|n| *n != "collision");
        if hit {
            e.needs.push("collision");
        }
    }
    if changed {
        e.changed();
    }

    if let Some(problems) = &e.problems
        && let Some(i) = kit.problems(ui, problems).filter(|i| *i < e.placer.plan.items().len())
    {
        e.use_tool(Some(Tool::Select));
        e.placer.selected = Some(i);
        e.view.target = e.placer.plan.items()[i].ground();
        e.view.distance = e.view.distance.min(60.0);
    }
    if let Some(c) = &e.settings.credit {
        ui.add_space(8.0);
        ui.small(c);
    }
}

fn road_width(e: &Edit) -> Option<f32> {
    let [l, r] = tmf_place::edges(&e.placer.world, e.placer.world.ground(e.view.target, 5.0, 50.0)?.point, e.view.heading())?;
    Some(l.distance(r))
}

/// Which surface the surface tool gives, and to what.
fn surfaces(e: &mut Edit, kit: &mut Kit, ui: &mut Ui) {
    let id = |k: usize| format!("|Surface|{}", KINDS[k].0);
    for from in (0..KINDS.len()).step_by(3) {
        let names: Vec<String> = (from..KINDS.len().min(from + 3)).map(id).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        if let Some(i) = kit.row(ui, &names, |i| e.kind == from + i) {
            e.kind = from + i;
        }
    }
    match kit.row(ui, &["|Track3d|Whole material", "|Track3d|Only this object"], |i| (e.reach == Reach::Object) == (i == 1)) {
        Some(0) => e.reach = Reach::Material,
        Some(_) => e.reach = Reach::Object,
        None => {}
    }
    if let Some((part, kind)) = e.part.and_then(|p| Some((e.model.parts.get(p)?, e.kind_of(p)))) {
        let material = e.model.materials.get(part.material).map_or("", |m| m.name.as_str());
        let kind = kit.t(&kind.map_or("|Surface|other".into(), id));
        ui.small(format!("{:.40} / {:.40}: {kind}", part.node, material));
    }
}
