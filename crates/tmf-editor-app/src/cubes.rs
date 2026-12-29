//! The blocks of the player's own Minecraft in the bar of the own blocks (`tmf_track3d::pieces::cube`). They are read when
//! the player opens their folder; who does not have that game sees no folder.

use std::sync::{Arc, mpsc};

use egui::Ui;
use glam::{Quat, Vec3};
use tmf_place::Hit;
use tmf_track3d::pieces::cube::{self, Cube, EDGE};
use tmf_track3d::pieces::folder::{ICON_SIDE, Ready};
use tmf_track3d::pieces::{Kind, ModelFile, Pose, Shape, icon};

use crate::panel::{Kit, WIDTH};
use crate::pieces::{Id, OwnBlocks, icon_key, told};

pub fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    if lang == "de" { GERMAN } else { &[] }
}

const GERMAN: &[(&str, &str)] = &[
    ("|Cube|Minecraft blocks", "Minecraft-Blöcke"),
    ("|Cube|Whole", "Ganz"),
    ("|Cube|Half", "Halb"),
    ("Part of a name", "Teil eines Namens"),
    ("The blocks are being read ...", "Die Blöcke werden gelesen ..."),
    ("The pictures come from your own game and stay on this computer. Others see theirs, or a plain block.", "Die Bilder kommen aus deinem eigenen Spiel und bleiben auf diesem Rechner. Andere sehen ihre eigenen oder einen schlichten Block."),
];

pub(crate) const FOLDER_ICON: &str = "own:cubes";

/// Made here, nothing of the other game.
pub(crate) fn folder_icon() -> Option<crate::icons::Icon> {
    let c = Cube { name: "grass".into(), half: false };
    let s = Shape::of_model(Arc::new(ModelFile::of_cube(&c)), cube::plain_model(&c)).ok()?;
    Some(crate::icons::Icon { width: ICON_SIDE, height: ICON_SIDE, rgba: icon::draw(&s, ICON_SIDE) })
}

pub struct Offered {
    pub cube: Cube,
    /// What the player reads.
    pub name: String,
    /// Of its picture among the bar's.
    pub key: String,
    pub icon: Arc<Vec<u8>>,
}

impl Offered {
    pub fn id(&self, half: bool) -> Id {
        ModelFile::of_cube(&Cube { half, ..self.cube.clone() }).id
    }
}

#[derive(Default)]
pub struct Cubes {
    /// The player has the game.
    pub there: bool,
    pub open: bool,
    pub half: bool,
    pub search: String,
    pub all: Vec<Offered>,
    reading: Option<mpsc::Receiver<Offered>>,
}

impl Cubes {
    /// `true`: there are new ones.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.reading else { return false };
        let before = self.all.len();
        loop {
            match rx.try_recv() {
                Ok(o) => self.all.push(o),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.reading = None;
                    break;
                }
            }
        }
        self.all.len() > before
    }

    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    /// With their numbers in the whole list.
    pub fn shown(&self) -> impl Iterator<Item = (usize, &Offered)> {
        let words: Vec<String> = self.search.to_lowercase().split_whitespace().map(String::from).collect();
        self.all.iter().enumerate().filter(move |(_, o)| words.iter().all(|w| o.name.to_lowercase().contains(w)))
    }

    fn start(&mut self) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            cube::offered(|cube, model| {
                let file = Arc::new(ModelFile::of_cube(&cube));
                let Ok(s) = Shape::of_model(file.clone(), model) else { return true };
                let icon = Arc::new(icon::draw(&s, ICON_SIDE));
                tx.send(Offered { name: cube.title(), key: icon_key(file.id), cube, icon }).is_ok()
            })
        });
        self.reading = Some(rx);
    }
}

impl OwnBlocks {
    pub fn tiles(&self) -> usize {
        if self.cubes.open { self.cubes.shown().count() } else { self.bar().len() }
    }

    pub fn show_cubes(&mut self, on: bool) {
        self.cubes.open = on && self.cubes.there;
        if self.cubes.open && self.cubes.all.is_empty() && !self.cubes.is_reading() {
            self.cubes.start();
        }
    }

    /// A tile of the list, by its number in the whole list.
    pub fn take_cube(&mut self, n: usize) {
        let half = self.cubes.half;
        if let Some(o) = self.cubes.all.get(n) {
            self.hold_cube(&Cube { half, ..o.cube.clone() });
        }
    }

    pub fn hold_cube(&mut self, c: &Cube) {
        match Ready::of(Arc::new(ModelFile::of_cube(c))) {
            Ok(ready) => {
                let id = ready.shape.file.id;
                self.offer(ready);
                self.pick(id);
                // They are for building walls and floors without gaps.
                self.rules.grid |= self.held.is_some();
            }
            Err(why) => self.notice = Some(told(&why)),
        }
    }

    fn cube_of(&self, id: Id) -> Option<Cube> {
        if let Kind::Cube(c) = self.entry(id)?.ready.file.kind() { Some(c) } else { None }
    }

    /// Where a cube in the hand would stand with the grid on: flush with the cube under the pointer, else in a grid of
    /// its own size whose edges are those of the cells.
    pub(crate) fn cube_pose(&self, h: Hit) -> Option<Pose> {
        let mine = self.held.filter(|_| self.rules.grid).and_then(|id| self.cube_of(id))?;
        let (scale, edge) = (self.hand.scale, EDGE * self.hand.scale);
        let lift = |up: Vec3| up * self.hand.lift;
        let beside = self.over.and_then(|i| {
            let p = self.pieces.list.get(i)?;
            let Kind::Cube(c) = self.pieces.models.get(p.model)?.kind() else { return None };
            ((p.pose.scale / scale - 1.0).abs() < 1e-3).then_some((p.pose, c))
        });
        if let Some((other, c)) = beside {
            let n = other.rotation.inverse() * h.normal;
            let axis = n.abs().max_position();
            let side = if n[axis] < 0.0 { -1.0 } else { 1.0 };
            let mut step = Vec3::ZERO;
            step[axis] = match (axis, side > 0.0) {
                (1, true) => c.height() * scale,
                (1, false) => -mine.height() * scale,
                _ => side * edge,
            };
            let up = other.rotation * Vec3::Y;
            return Some(Pose { position: other.position + other.rotation * step + lift(up), rotation: other.rotation, scale });
        }
        let level = h.normal.y.abs() > 0.5;
        let at = if level { h.point } else { h.point + h.normal * (edge * 0.5) };
        let middle = |v: f32| ((v / edge).floor() + 0.5) * edge;
        let y = if level { at.y } else { (at.y / edge).floor() * edge };
        // Only whole quarters keep the edges on the grid.
        let quarter = std::f32::consts::FRAC_PI_2;
        let turn = Quat::from_rotation_y((self.hand.rotation.to_euler(glam::EulerRot::YXZ).0 / quarter).round() * quarter);
        Some(Pose { position: Vec3::new(middle(at.x), y, middle(at.z)) + lift(Vec3::Y), rotation: turn, scale })
    }

    /// Whether the picture of the track shows something from the player's other game, which may not be passed on.
    pub fn shows_foreign_pictures(&self) -> bool {
        let used = |n: usize| self.pieces.list.iter().any(|p| p.model == n);
        self.pieces.models.iter().enumerate().any(|(n, m)| matches!(m.kind(), Kind::Cube(c) if used(n) && cube::has_pictures(&c)))
    }
}

/// Above the tools of the block in the hand.
pub fn ui(ui: &mut Ui, o: &mut OwnBlocks, kit: &mut Kit) {
    kit.title(ui, "|Cube|Minecraft blocks");
    let hint = kit.t("Part of a name");
    ui.add(egui::TextEdit::singleline(&mut o.cubes.search).hint_text(hint).char_limit(40).desired_width(WIDTH - 8.0));
    if let Some(i) = kit.row(ui, &["|Cube|Whole", "|Cube|Half"], |i| (i == 1) == o.cubes.half) {
        o.cubes.half = i == 1;
        // The one in the hand changes with it.
        if let Some(c) = o.held.and_then(|id| o.cube_of(id)).filter(|c| c.half != o.cubes.half) {
            let hand = o.hand;
            o.hold_cube(&Cube { half: o.cubes.half, ..c });
            o.hand = hand;
        }
    }
    if o.cubes.is_reading() {
        kit.hint(ui, "The blocks are being read ...");
    } else if o.held.is_none() {
        kit.hint(ui, "The pictures come from your own game and stay on this computer. Others see theirs, or a plain block.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_place::World;

    fn down(x: f32, z: f32) -> Option<(Vec3, Vec3)> {
        Some((Vec3::new(x, 500.0, z), Vec3::NEG_Y))
    }

    fn lawn() -> World {
        let v = |x: f32, z: f32| Vec3::new(x, 9.0, z);
        World::new([([v(-99.0, -99.0), v(-99.0, 99.0), v(99.0, 99.0)], 0), ([v(-99.0, -99.0), v(99.0, 99.0), v(99.0, -99.0)], 0)])
    }

    #[test]
    fn cubes_stand_flush_with_the_cells_and_with_each_other() {
        let w = lawn();
        let mut o = OwnBlocks::begin(true, Ok(None), None).unwrap();
        o.show(true);
        o.hold_cube(&Cube { name: "some_stone".into(), half: false });
        assert!(o.rules.grid);
        let click = |o: &mut OwnBlocks, ray: Option<(Vec3, Vec3)>| {
            o.point(ray, &w);
            o.press(ray, &w);
            o.release();
            o.pieces.list.last().unwrap().pose.position
        };
        assert_eq!(click(&mut o, down(33.0, 63.9)), Vec3::new(36.0, 9.0, 60.0), "from 32 to 40 and from 56 to 64");
        assert_eq!(click(&mut o, down(39.0, 57.0)), Vec3::new(36.0, 17.0, 60.0), "on top");
        let side = Some((Vec3::new(80.0, 12.0, 61.0), Vec3::NEG_X));
        assert_eq!(click(&mut o, side), Vec3::new(44.0, 9.0, 60.0), "beside it");
        o.hold_cube(&Cube { name: "some_stone".into(), half: true });
        assert_eq!(click(&mut o, down(36.0, 60.0)), Vec3::new(36.0, 25.0, 60.0));
        o.hold_cube(&Cube { name: "some_stone".into(), half: false });
        assert_eq!(click(&mut o, down(36.0, 60.0)), Vec3::new(36.0, 29.0, 60.0), "on the half one");
        assert_eq!(o.pieces.models.len(), 2);
        assert!(!o.shows_foreign_pictures());
    }

    #[test]
    fn every_text_has_a_translation() {
        let mut c = tmf_menu::scene::Catalog::default();
        crate::panel::add_texts(&mut c, "de");
        let code = include_str!("cubes.rs").split("#[cfg(test)]").next().unwrap_or("");
        for id in code.lines().filter(|l| !l.trim_start().starts_with("//")).flat_map(|l| l.split('"').skip(1).step_by(2)) {
            let words = id.starts_with(|c: char| c.is_ascii_uppercase()) && id.contains(' ') && id.is_ascii();
            if id.starts_with('|') || words {
                assert!(c.knows(id) || GERMAN.iter().any(|g| g.1 == id), "{id}");
            }
        }
    }
}
