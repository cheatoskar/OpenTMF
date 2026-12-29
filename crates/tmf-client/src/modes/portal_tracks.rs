//! The tracks of the portal campaign. `<n>.track` in `assets/campaigns/portal/src` says what a track is made of,
//! `<n>.plan` how it is driven; from these come the track file and `<n>.run`, the inputs and shots of a whole run. The
//! run goes through the physics here as in a race and has to reach the finish. Tracks for two are in
//! `assets/campaigns/portal-coop/src`; two cars drive them at once ([`Turns`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU8;
use std::sync::{Arc, Condvar, Mutex};

use glam::{Mat4, Quat, Vec3};
use tmf_modes::options::{CoopOptions, Options, PortalOptions};
use tmf_modes::portals::{Answer, Board, Change};
use tmf_editor::catalog::BlockCatalog;
use tmf_editor::challenge::{Block as Stone, Dir, flags};
use tmf_physics::ForeverSimulation;
use tmf_scene::{CarMotion, Input, InputAction, Mode, SimSnapshot, Simulation};
use tmf_track3d::pieces::cut::{Cut, Form, Opening};
use tmf_track3d::pieces::{GameBlock, Ground, ModelFile, Piece, Pieces, Pose, Shape, pack};

use super::portal::run::{BEFORE, Deed, Run};
use super::portal::sim::{Jumps, PortalSim, Shared, lock};
use super::portal::{self, Portal, Triangles, World};
use super::*;

/// Lines of words; what follows a `#` is a remark.
fn lines(text: &str) -> impl Iterator<Item = (usize, Vec<&str>)> {
    let words = |l: &'_ str| -> usize { l.find('#').unwrap_or(l.len()) };
    text.lines().enumerate().map(move |(i, l)| (i + 1, l[..words(l)].split_whitespace().collect::<Vec<_>>())).filter(|(_, w)| !w.is_empty())
}

fn number<T: std::str::FromStr>(w: &str) -> T {
    w.parse().unwrap_or_else(|_| panic!("{w} is no number"))
}

fn vec3(w: &[&str]) -> Vec3 {
    Vec3::new(number(w[0]), number(w[1]), number(w[2]))
}

const CELL: Vec3 = Vec3::new(32.0, 8.0, 32.0);

/// What a `.track` file says.
#[derive(Debug, Default)]
pub(super) struct Recipe {
    name: String,
    uid: String,
    mood: String,
    /// Name, cell, direction, on the ground, shape.
    blocks: Vec<(String, [i32; 3], Dir, Option<bool>, u32)>,
    /// Cells of blocks that the holes go through; they become own blocks.
    bored: Vec<(String, [i32; 3])>,
    /// In the world.
    holes: Vec<Opening>,
    water: Vec<[i32; 4]>,
    dirt: Vec<[i32; 4]>,
    /// On the dirt, and how many steps high.
    hills: Vec<[i32; 5]>,
    /// Lines of the mode text.
    text: Vec<String>,
    /// Metres; 0: as far as one sees.
    reach: u16,
    /// Who drives it together.
    players: usize,
    /// Bronze, silver, gold, author (ms).
    medals: [i32; 4],
    /// `<n>.jpg`: the picture of the track in the menus, upside down as the game keeps it.
    preview: Vec<u8>,
    /// Eye and target of that picture, where one from above shows only a roof.
    view: Option<[Vec3; 2]>,
    /// Boxes a car gets to one after the other.
    pub stages: Vec<[Vec3; 2]>,
}

impl Recipe {
    pub fn parse(text: &str) -> Recipe {
        let mut r = Recipe { mood: "Day".into(), players: 1, ..Default::default() };
        for (n, w) in lines(text) {
            let cell = |w: &[&str]| [number(w[0]), number(w[1]), number(w[2])];
            match w[0] {
                "name" => r.name = w[1..].join(" "),
                "uid" => r.uid = w[1].into(),
                "mood" => r.mood = w[1].into(),
                "reach" => r.reach = number(w[1]),
                "players" => r.players = number(w[1]),
                "medals" => r.medals = [1, 2, 3, 4].map(|i| number(w[i])),
                "water" => r.water.push([1, 2, 3, 4].map(|i| number(w[i]))),
                "dirt" => r.dirt.push([1, 2, 3, 4].map(|i| number(w[i]))),
                "hill" => r.hills.push([1, 2, 3, 4, 5].map(|i| number(w[i]))),
                "view" => r.view = Some([vec3(&w[1..]), vec3(&w[4..])]),
                "stage" => r.stages.push([vec3(&w[1..]), vec3(&w[4..])]),
                "text" => r.text.push(w[1..].join(" ")),
                // hole <square|arch|round> <x> <y> <z> of its foot in the middle <heading> <width> <height> <length>
                "hole" => {
                    let [turn, width, height, length] = [5, 6, 7, 8].map(|i| number(w[i]));
                    r.holes.push(Opening { form: Form::of(w[1]).unwrap(), at: vec3(&w[2..]), turn, width, height, length, ..Default::default() });
                }
                // block <name> <x> <y> <z> <N|E|S|W> [to <x> <y> <z>] [ground|air] [shape <n>] [bored]
                "block" => {
                    let from = cell(&w[2..]);
                    let dir = Dir::from_u8("NESW".find(w[5]).unwrap_or_else(|| panic!("line {n}: a direction is missing")) as u8);
                    let after = |word: &str| w.iter().position(|x| *x == word).map(|i| &w[i + 1..]);
                    let to = after("to").map_or(from, cell);
                    let ground = if w.contains(&"ground") { Some(true) } else { w.contains(&"air").then_some(false) };
                    let shape = after("shape").map_or(0, |w| number(w[0]));
                    for x in from[0]..=to[0] {
                        for y in from[1]..=to[1] {
                            for z in from[2]..=to[2] {
                                if w.contains(&"bored") {
                                    r.bored.push((w[1].into(), [x, y, z]));
                                } else {
                                    r.blocks.push((w[1].into(), [x, y, z], dir, ground, shape));
                                }
                            }
                        }
                    }
                }
                other => panic!("line {n}: {other} is unknown"),
            }
        }
        r
    }

    /// Eye and target of a picture that shows all blocks, from behind the start and to the side.
    fn from_above(&self) -> [Vec3; 2] {
        let cells = || self.blocks.iter().map(|b| Vec3::from_array(b.1.map(|v| v as f32)) * CELL);
        let (lo, hi) = (cells().reduce(Vec3::min).unwrap(), cells().reduce(Vec3::max).unwrap() + CELL);
        let (middle, size) = ((lo + hi) / 2.0, hi - lo);
        let start = cells().next().unwrap() - middle;
        let side = Vec3::new(if start.x > 0.0 { 0.4 } else { -0.4 }, 1.0, if start.z > 0.0 { 1.0 } else { -1.0 });
        [middle + side.normalize() * size.length() * 0.86, middle]
    }

    /// Hills on the dirt. The editor does not raise ground yet; which block a cell takes is the rule of its borders.
    fn raise(&self, map: &mut tmf_editor::map::Map) {
        let high = |x: i32, z: i32| self.hills.iter().filter(|[x0, z0, x1, z1, _]| (*x0..=*x1).contains(&x) && (*z0..=*z1).contains(&z)).map(|h| h[4]).max().unwrap_or(0);
        // As in the game's own tracks (StadiumA2): dirt lies at 0, 2 and 4.
        const STEP: i32 = 2;
        for i in (0..map.blocks().len()).rev() {
            let b = map.blocks()[i].clone();
            let (x, z) = (i32::from(b.pos[0]), i32::from(b.pos[2]));
            if b.name != "StadiumDirt" || high(x, z) == 0 {
                continue;
            }
            let h = high(x, z);
            let outside = tmf_editor::terrain::AROUND.iter().enumerate().fold(0u8, |m, (i, d)| m | u8::from(high(x + d.0, z + d.1) < h) << i);
            let (name, variant, dir) = tmf_editor::terrain::border(outside).map_or(("StadiumDirt", 0, Dir::North), |(v, d)| ("StadiumDirtHill", v, d));
            map.remove(i);
            map.challenge.blocks.push(Stone::new(name, [b.pos[0], b.pos[1] + (h * STEP) as u8, b.pos[2]], dir, variant | flags::GROUND));
        }
    }

    /// Each with the part of the holes that is in it.
    fn pieces(&self) -> Pieces {
        let mut out = Pieces::default();
        for (name, at) in &self.bored {
            let block = GameBlock { environment: "Stadium".into(), name: name.clone(), variant: 0, ground: false };
            let whole = Shape::read(Arc::new(ModelFile::of_block(&block))).unwrap();
            let position = Vec3::from_array(at.map(|v| v as f32)) * CELL - whole.corner().unwrap();
            let cut = |o: Opening| {
                let o = Opening { at: o.at - position, ..o };
                let s = Shape::read(Arc::new(ModelFile::of_cut(&Cut { block: block.clone(), openings: vec![o], ways: Vec::new() }))).unwrap();
                (s.missed == 0).then_some(o)
            };
            let openings: Vec<_> = self.holes.iter().copied().filter_map(cut).collect();
            assert!(!openings.is_empty(), "no hole meets {name} at {at:?}");
            let model = out.number_of(&Arc::new(ModelFile::of_cut(&Cut { block: block.clone(), openings, ways: Vec::new() })));
            out.list.push(Piece { model, pose: Pose { position, ..Default::default() }, ground: Ground::Named });
        }
        out
    }

    pub fn build(&self, cat: &BlockCatalog) -> Vec<u8> {
        let mut map = tmf_editor::map::Map::new("Stadium", &self.mood, &self.name, "opentmf");
        map.challenge.ident.id = tmf_editor::ids::Ident::named(&self.uid, "Stadium", "").id;
        for (name, at, dir, ground, shape) in &self.blocks {
            let info = cat.get(name).unwrap_or_else(|| panic!("no block {name}"));
            let wet = self.water.iter().any(|[x0, z0, x1, z1]| (*x0..=*x1).contains(&at[0]) && (*z0..=*z1).contains(&at[2]));
            let ground = ground.unwrap_or(at[1] == 1 && !wet && info.has_ground());
            let stone = Stone::new(name, at.map(|v| v as u8), *dir, if ground { flags::GROUND } else { 0 } | shape);
            map.place(cat, stone).unwrap_or_else(|e| panic!("{name} at {at:?}: {e:?}"));
        }
        let terrain = tmf_editor::terrain::Terrain::new(cat, 0).unwrap();
        for (areas, name) in [(&self.water, "StadiumWater"), (&self.dirt, "StadiumDirt")] {
            // All at once: what is painted alone has a border where the next area begins.
            let cells: Vec<[i32; 2]> = areas.iter().flat_map(|[x0, z0, x1, z1]| (*x0..=*x1).flat_map(move |x| (*z0..=*z1).map(move |z| [x, z]))).collect();
            terrain.paint(&mut map, &cells, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        self.raise(&mut map);
        let p = &mut map.challenge.parameters;
        [p.bronze, p.silver, p.gold, p.author_time] = self.medals;
        if !self.preview.is_empty() {
            map.challenge.thumbnail = Some(tmf_editor::challenge::Thumbnail { version: 1, jpeg: self.preview.clone(), comments: String::new() });
        }
        map.shape_roads(cat);
        // The end pieces of open sides, as the editor stores them.
        tmf_editor::clips::sync(&mut map, cat, tmf_editor::map::BASE_GROUND_Y - 1);
        map.prepare_save(cat);
        assert!(map.is_complete(cat), "{:?}", map.completeness(cat));
        let own = if self.bored.is_empty() { "" } else { "blocks own\n" };
        let text = format!("opentmf-mode 2\n{}\n{own}", self.text.join("\n"));
        Course::parse(&text).unwrap_or_else(|e| panic!("mode text: {e}"));
        map.challenge.set_mode_text(Some(&text)).unwrap();
        if !self.bored.is_empty() {
            map.challenge.set_pieces(pack::write(&self.pieces()).unwrap()).unwrap();
        }
        map.to_bytes().unwrap()
    }
}

/// Several cars, each on its own thread and all in the same tick: one does its part of a tick, then the next. So a run
/// is the same every time.
#[derive(Default)]
struct Turns {
    now: Mutex<Turn>,
    changed: Condvar,
}

#[derive(Default)]
struct Turn {
    seat: usize,
    /// What the drivers have told each other (`say` and `await` of a plan).
    said: HashSet<String>,
    /// How many are done with their plans.
    done: usize,
    /// One has failed.
    over: bool,
}

/// A car on a track of the campaign.
pub(super) struct Car {
    seat: usize,
    seats: usize,
    turns: Arc<Turns>,
    sim: Box<dyn Simulation>,
    portals: Shared,
    world: World,
    machines: machines::Machines,
    cover: devices::Cover,
    jumps: Jumps,
    options: PortalOptions,
    tick: u32,
    now: SimSnapshot,
    done: Vec<(u32, Deed)>,
    steer: f32,
    held: [bool; 2],
    /// The height of the last checkpoint, or of the start.
    back: f32,
    /// Prints a line every so many ticks.
    pub trace: u32,
    /// For each shot of a plan: from the driver's seat to where it was aimed.
    seen: Vec<[Vec3; 2]>,
    /// Ticks its recorded run lags behind the others.
    behind: u32,
    /// Where it was after each tick, and how many checkpoints it had.
    way: Vec<(Vec3, u32)>,
}

impl Car {
    pub fn new(packs: &Path, track: &Path, reach: u16) -> Car {
        Car::all(packs, track, reach, 1).remove(0)
    }

    /// Those of one race.
    pub fn all(packs: &Path, track: &Path, reach: u16, seats: usize) -> Vec<Car> {
        let text = tmf_editor::mode_chunk::read(&std::fs::read(track).unwrap()).unwrap().unwrap();
        let course = Course::parse(&text).unwrap();
        tmf_track3d::pieces::physics::install();
        let mut sims: Vec<_> = (0..seats).map(|_| ForeverSimulation::open(packs, track, Mode::Live).unwrap()).collect();
        let now: Vec<_> = sims.iter_mut().map(|s| s.step(BEFORE).unwrap()).collect();
        let scene = sims[0].render_scene().unwrap();
        let mut boxes = tmf_modes::coop::gate_boxes(&course.objects);
        boxes.extend(devices::walls(&course));
        let gates = Arc::new(Blocks::new(boxes.into_iter().map(|g| Block { center: g.center, forward: g.forward, up: [0.0, 1.0, 0.0], half: g.half }).collect(), seats));
        let mut game = Game::new(seats, 1).with_options(&Options { coop: CoopOptions { help_after: 0 }, ..Default::default() });
        if course.gates_need_help() {
            game = game.with_coop(&course.objects);
        }
        let hub = Hub::new(game.with_machines(&course.objects, !course.gates_need_help()));
        let portals = Shared::default();
        hub.lock().set_portals(&portals);
        let options = PortalOptions { distance: reach, own_only: false };
        *lock(&portals) = Board::new(Vec::new()).with_options(&options);
        let mut sims = sims.into_iter().map(|s| Box::new(s) as Box<dyn Simulation>);
        let (first, others) = crate::modes::collision::join(sims.next().unwrap(), sims.collect(), &gates);
        let turns = Arc::new(Turns::default());
        // Cubes, towers and gravity.
        let faces = super::Faces::of(&scene);
        let beside = devices::beside_all(&course, seats, Some(&portals), Some(faces));
        std::iter::once(first).chain(others).zip(beside).zip(now).enumerate().map(|(seat, ((sim, (near, cover)), now))| {
            let mut machines = machines::Machines::new(&course, true, true);
            let trail = machines.trail(seats);
            // The newest tick there is.
            machines.set_ticks(seat, [u64::MAX; 2], 0.0);
            let works = machines::Works::new(&course, true, true, &trail, seat);
            let works = works.into_iter().map(|w| Box::new(w) as Box<dyn Beside>);
            let sim = ModeSim::new(sim, hub.clone(), gates.clone(), seat, seat).with(works.chain([near]).collect());
            let (sim, jumps) = PortalSim::new(Box::new(sim), portals.clone(), Arc::new(AtomicU8::new(seat as u8)));
            let world = World::build(Triangles::with_portals_on(&scene, &tmf_modes::portals::surfaces(course.portals())));
            let back = now.car.position[1];
            Car {
                seat, seats, turns: turns.clone(), sim: Box::new(sim), portals: portals.clone(), world, machines, cover, jumps, options: options.clone(), tick: 0, now, done: Vec::new(), steer: 0.0,
                held: [false; 2], back, trace: 0, seen: Vec::new(), behind: 0, way: Vec::new(),
            }
        }).collect()
    }

    /// Lets the others do their part and waits until it is this car's turn again. `false`: one has given up.
    fn take_turns(&self) -> bool {
        if self.seats == 1 {
            return true;
        }
        let mut t = lock(&self.turns.now);
        if t.seat == self.seat {
            t.seat = (t.seat + 1) % self.seats;
            self.turns.changed.notify_all();
        }
        while t.seat != self.seat && !t.over {
            t = self.turns.changed.wait(t).unwrap();
        }
        !t.over
    }

    /// Whether all others are done as well.
    fn drive_on(&mut self) -> bool {
        lock(&self.turns.now).done += 1;
        while lock(&self.turns.now).done < self.seats {
            if !self.take_turns() {
                return false;
            }
            self.tick_on();
        }
        // Who waits for this car sees that all are done.
        let mut t = lock(&self.turns.now);
        t.seat = (self.seat + 1) % self.seats;
        self.turns.changed.notify_all();
        !t.over
    }

    pub fn at(&self) -> Vec3 {
        self.now.car.position.into()
    }

    fn velocity(&self) -> Vec3 {
        self.now.car.linear_velocity.into()
    }

    fn rotation(&self) -> Quat {
        Quat::from_array(self.now.car.rotation).normalize()
    }

    fn eye(&self) -> Vec3 {
        crate::look::seat_pose(&self.now.car, crate::look::seat("Stadium"), Mat4::IDENTITY).position.into()
    }

    fn step(&mut self) {
        self.take_turns();
        self.tick_on();
    }

    fn tick_on(&mut self) {
        let before = self.now.checkpoints_collected;
        self.now = self.sim.step(1).unwrap();
        if self.now.checkpoints_collected > before {
            self.back = self.at().y;
        }
        self.tick += 1;
        self.way.push((self.at(), self.now.checkpoints_collected));
        if self.trace > 0 && self.tick.is_multiple_of(self.trace) && self.velocity().length() > 0.6 {
            let (p, v, r) = (self.at(), self.velocity(), self.rotation());
            println!(
                "{} {:6.2} s  at {:7.1} {:6.1} {:7.1}  v {:6.1} {:6.1} {:6.1} ({:5.1})  nose {:5.2}/{:5.2} up {:5.2}  wheels {}  cp {}  jumps {}",
                if self.seats > 1 { ["A", "B", "C", "D"][self.seat] } else { " " }, self.now.race_time_ms as f32 / 1000.0, p.x, p.y, p.z, v.x, v.y, v.z, v.length(), (r * Vec3::Z).x, (r * Vec3::Z).y, (r * Vec3::Y).y,
                self.now.car.wheel_contact.iter().filter(|w| **w).count(), self.now.checkpoints_collected, self.jumps.count(),
            );
        }
    }

    /// Does it and notes it down. A shot has to put a portal on a surface, by the ways of a race.
    fn act(&mut self, deed: Deed) -> Result<Option<portal::Portal>, String> {
        self.done.push((self.tick, deed));
        match deed {
            Deed::Switch(action, pressed) => self.sim.push_input(Input::Switch { action, pressed }).unwrap(),
            Deed::Steer(v) => self.sim.push_input(Input::Steer(v)).unwrap(),
            Deed::Shot(slot, dir) => {
                let forward = self.rotation().inverse() * dir;
                if forward.normalize().y.asin().abs() > 1.2 {
                    return Err(format!("the driver cannot look that steeply: {forward}"));
                }
                let ways: Vec<_> = lock(&self.portals).pairs_for(self.seat as u8).collect();
                let shot = portal::shot(&self.world, &ways, self.eye(), dir, 0.0, self.options.reach()).ok_or_else(|| format!("no room from {} along {dir}", self.eye()))?;
                if !shot.is_clear(|a, b| self.machines.hide(self.seat, a, b)) {
                    return Err("a machine is in the way".into());
                }
                if !shot.is_clear(|a, b| self.cover.hides(a, b)) {
                    return Err("a cube or a tower is in the way".into());
                }
                let p = shot.portal;
                let change = Change { owner: self.seat as u8, slot, tick: self.done.len() as u32, gate: Some(p.gate()) };
                return match lock(&self.portals).ask(&change, self.now.car.position, u64::from(self.tick) * 10, |_| true) {
                    Answer::All(_) => Ok(Some(p)),
                    Answer::Owner(_, why) => Err(format!("refused: {why:?}")),
                };
            }
        }
        Ok(None)
    }

    /// The time at the finish (ms).
    pub fn replay(&mut self, run: &Run) -> Result<Option<u32>, String> {
        let last = run.0.last().map_or(0, |r| r.0);
        let mut todo = run.0.iter().peekable();
        for _ in 0..self.behind {
            self.take_turns();
        }
        while self.tick <= last + 1500 && self.now.finish_time_ms.is_none() {
            while let Some((_, d)) = todo.next_if(|(t, _)| *t <= self.tick) {
                self.act(*d)?;
            }
            self.step();
        }
        Ok(self.now.finish_time_ms)
    }

    fn hold(&mut self, i: usize, on: bool) {
        if std::mem::replace(&mut self.held[i], on) != on {
            self.act(Deed::Switch([InputAction::Accelerate, InputAction::Brake][i], on)).unwrap();
        }
    }

    fn turn(&mut self, v: f32) {
        let v = (v.clamp(-1.0, 1.0) * 20.0).round() / 20.0;
        if v != self.steer {
            self.steer = v;
            self.act(Deed::Steer(v)).unwrap();
        }
    }

    /// Steers for a point on the ground plan and holds the speed (m/s). Whether it is there or has passed it.
    fn head_for(&mut self, to: Vec3, speed: f32, within: f32) -> bool {
        let way = (to - self.at()).with_y(0.0);
        let r = self.rotation();
        let (ahead, right) = ((r * Vec3::Z).with_y(0.0).normalize_or_zero(), (r * Vec3::NEG_X).with_y(0.0).normalize_or_zero());
        let (f, s) = (way.dot(ahead), way.dot(right));
        if way.length() < within || f < 0.0 && way.length() < 3.0 * within {
            return true;
        }
        self.turn(s.atan2(f) * 2.5);
        let v = self.velocity().dot(r * Vec3::Z);
        self.hold(0, v < speed);
        self.hold(1, v > speed + 4.0);
        false
    }

    /// Out of a portal in a wall on a new race, with its wheels at the lower edge: where it is every 5 ticks for 5 s.
    fn come_out(&mut self, p: &Portal, (speed, turn): (f32, f32)) -> Vec<Vec3> {
        self.sim.restart().unwrap();
        self.sim.step(BEFORE).unwrap();
        let z = Quat::from_rotation_y(turn) * p.normal.with_y(0.0).normalize();
        let position = p.center + p.normal * 2.6 - Vec3::Y * (portal::HALF.y - 0.05);
        let rotation = Quat::from_mat3(&glam::Mat3::from_cols(Vec3::Y.cross(z), Vec3::Y, z));
        self.sim.set_motion(&CarMotion { position: position.to_array(), rotation: rotation.to_array(), velocity: (z * speed).to_array(), angular_velocity: [0.0; 3] }).unwrap();
        for pressed in [false, true] {
            self.sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed }).unwrap();
        }
        (0..100).map(|_| self.sim.step(5).unwrap().car.position.into()).collect()
    }

    /// Drives by a `.plan`. `Err`: the line at which it went wrong.
    pub fn drive(&mut self, plan: &str) -> Result<Option<u32>, String> {
        for (n, w) in lines(plan) {
            let deed = self.follow(&w).map_err(|e| format!("line {n} ({}): {e}, at {} after {:.1} s", w.join(" "), self.at(), self.tick as f32 / 100.0))?;
            if let Some(p) = deed {
                println!("{:6.2} s {}: portal at {:.1} facing {:.2}, up {:.2}, {:.0} m away", self.tick as f32 / 100.0, w[1], p.center, p.normal, p.up, p.center.distance(self.at()));
            }
            if self.now.finish_time_ms.is_some() {
                break;
            }
        }
        Ok(self.now.finish_time_ms)
    }

    fn follow(&mut self, w: &[&str]) -> Result<Option<portal::Portal>, String> {
        let option = |word: &str, or: f32| w.iter().position(|x| *x == word).map_or(or, |i| number(w[i + 1]));
        // At most 20 s for one step.
        let mut left = (option("for", 20.0) * 100.0) as u32;
        let mut until = |car: &mut Car, done: &mut dyn FnMut(&mut Car) -> bool| {
            while !done(car) {
                if car.now.finish_time_ms.is_some() {
                    return Ok(());
                }
                if c_over(car) {
                    return Err("the other one is stuck".into());
                }
                if left == 0 {
                    return Err("this takes too long".to_string());
                }
                left -= 1;
                car.step();
            }
            Ok(())
        };
        match w[0] {
            // to <x> <z> [speed <m/s>] [within <m>]
            "to" => {
                let to = Vec3::new(number(w[1]), 0.0, number(w[2]));
                until(self, &mut |c| c.head_for(to, option("speed", 999.0), option("within", 4.0)))?;
            }
            // through <x> <z>: until the car comes out of a portal
            "through" => {
                let (to, before) = (Vec3::new(number(w[1]), 0.0, number(w[2])), self.jumps.count());
                until(self, &mut |c| {
                    c.head_for(to, option("speed", 999.0), 0.0);
                    c.jumps.count() > before
                })?;
                self.turn(0.0);
            }
            "wait" => {
                let end = self.tick + (number::<f32>(w[1]) * 100.0) as u32;
                until(self, &mut |c| c.tick >= end)?;
            }
            "gas" => self.hold(0, w[1] == "1"),
            "brake" => self.hold(1, w[1] == "1"),
            "steer" => self.turn(number(w[1])),
            // Until it stands.
            "stop" => {
                self.turn(0.0);
                self.hold(0, false);
                until(self, &mut |c| {
                    let v = c.velocity().dot(c.rotation() * Vec3::Z);
                    c.hold(1, v > 0.5);
                    c.velocity().length() < 0.5
                })?;
                self.hold(1, false);
            }
            // Until it is on its wheels again for a moment.
            "land" => {
                let mut on = 0;
                until(self, &mut |c| {
                    on = if c.now.car.wheel_contact == [true; 4] { on + 1 } else { 0 };
                    on > 10
                })?;
            }
            // shoot <1|2> <x> <y> <z>
            "shoot" => {
                self.seen.push([self.eye(), vec3(&w[2..])]);
                return self.act(Deed::Shot(number::<u8>(w[1]) - 1, (vec3(&w[2..]) - self.eye()).normalize()));
            }
            // aim <1|2> <x> <y> <z>: shoots as soon as nothing is in the way
            "aim" => {
                let to = vec3(&w[2..]);
                until(self, &mut |c| {
                    let (eye, dir) = (c.eye(), (to - c.eye()).normalize());
                    let there = portal::shot(&c.world, &lock(&c.portals).pairs_for(c.seat as u8).collect::<Vec<_>>(), eye, dir, 0.0, c.options.reach()).filter(|s| s.portal.center.distance(to) < 8.0);
                    there.is_some_and(|s| s.is_clear(|a, b| c.machines.hide(c.seat, a, b)))
                })?;
                return self.follow(&["shoot", w[1], w[2], w[3], w[4]]);
            }
            // fall [height]: off the edge ahead until the car is that low (into the water), and back by the key.
            "fall" => {
                let height = self.back;
                self.turn(0.0);
                self.hold(0, true);
                let low = w.get(1).map_or((height - 15.0).max(5.0), |h| number(h));
                until(self, &mut |c| c.at().y < low)?;
                self.hold(0, false);
                let end = self.tick + 100;
                until(self, &mut |c| c.tick >= end)?;
                self.press_respawn();
                if (self.at().y - height).abs() > 4.0 || self.velocity().length() > 5.0 {
                    return Err(format!("not back after the key, {} m/s", self.velocity().length()));
                }
            }
            "respawn" => self.press_respawn(),
            // For the plan of the other car, which waits for the word with `await`.
            "say" => drop(lock(&self.turns.now).said.insert(w[1].into())),
            "await" => {
                self.turn(0.0);
                until(self, &mut |c| lock(&c.turns.now).said.contains(w[1]))?;
                // Over a network what the other one did arrives later: `TMF_LATE=<seconds>` for runs that are driven there.
                let end = self.tick + (std::env::var("TMF_LATE").map_or(0.0, |s| number::<f32>(&s)) * 100.0) as u32;
                until(self, &mut |c| c.tick >= end)?;
            }
            other => return Err(format!("{other} is unknown")),
        }
        Ok(None)
    }

    fn press_respawn(&mut self) {
        for on in [true, false] {
            self.act(Deed::Switch(InputAction::Respawn, on)).unwrap();
            self.step();
        }
    }

    pub fn run(&self) -> Run {
        Run(self.done.clone())
    }
}

fn c_over(car: &Car) -> bool {
    car.seats > 1 && lock(&car.turns.now).over
}

/// The parts of a plan for each car: `car 1` and `car 2` before their lines, none before those of a car alone.
fn parts(plan: &str, seats: usize) -> Vec<String> {
    let mut out = vec![String::new(); seats];
    let mut to = 0;
    for l in plan.lines() {
        match l.strip_prefix("car ") {
            Some(n) => to = number::<usize>(n.trim()) - 1,
            None => out[to] += l,
        }
        // The numbers of the lines stay.
        out.iter_mut().for_each(|p| p.push('\n'));
    }
    out
}

/// Does `deed` with all cars at once.
fn together<T: Send>(cars: &mut [Car], deed: impl Fn(&mut Car) -> Result<T, String> + Sync) -> Vec<Result<T, String>> {
    if let [car] = cars {
        return vec![deed(car)];
    }
    if let Some(c) = cars.first() {
        (lock(&c.turns.now).done, lock(&c.turns.now).over) = (0, false);
    }
    std::thread::scope(|s| {
        let deed = &deed;
        let drive = |c: &mut Car| {
            // The first look at the turn, before anything is done.
            {
                let turns = c.turns.clone();
                let mut t = lock(&turns.now);
                while t.seat != c.seat && !t.over {
                    t = turns.changed.wait(t).unwrap();
                }
            }
            let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| deed(c))).unwrap_or_else(|_| Err("a panic".into()));
            if end.is_err() {
                lock(&c.turns.now).over = true;
                c.turns.changed.notify_all();
            }
            c.drive_on();
            end
        };
        let all: Vec<_> = cars.iter_mut().map(|c| s.spawn(move || drive(c))).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    })
}

/// Drives a plan; the time at which the last one is at the finish. `Err`: what went wrong first.
fn drive_all(cars: &mut [Car], plan: &str) -> Result<Option<u32>, String> {
    let plans = parts(plan, cars.len());
    all_there(together(cars, |c| c.drive(&plans[c.seat])))?;
    // One drives on while the other still has something to do.
    Ok(cars.iter().map(|c| c.now.finish_time_ms).collect::<Option<Vec<_>>>().and_then(|t| t.into_iter().max()))
}

fn all_there(ends: Vec<Result<Option<u32>, String>>) -> Result<(), String> {
    let mut wrong: Vec<_> = ends.into_iter().enumerate().filter_map(|(k, e)| Some((k, e.err()?))).collect();
    wrong.sort_by_key(|(_, e)| e.contains("the other one is stuck"));
    wrong.first().map_or(Ok(()), |(k, e)| Err(format!("car {}: {e}", k + 1)))
}

/// A track of the campaigns: where its recipe is, its number there, what it is called here (`TMF_ONLY`).
struct Source {
    dir: PathBuf,
    n: u32,
    id: String,
    recipe: Recipe,
}

impl std::ops::Deref for Source {
    type Target = Recipe;
    fn deref(&self) -> &Recipe {
        &self.recipe
    }
}

impl Source {
    fn read(&self, kind: &str) -> Option<String> {
        std::fs::read_to_string(self.path(kind)).ok()
    }

    fn path(&self, kind: &str) -> PathBuf {
        self.dir.join(format!("{}.{kind}", self.n))
    }

    fn shipped(&self) -> PathBuf {
        self.dir.with_file_name(format!("{}.Challenge.Gbx", self.n))
    }

    fn cars(&self, packs: &Path) -> Vec<Car> {
        Car::all(packs, &self.shipped(), self.reach, self.players)
    }

    /// The files of the runs, one for each car.
    fn runs(&self) -> Vec<PathBuf> {
        if self.players == 1 { vec![self.path("run")] } else { (1..=self.players).map(|k| self.path(&format!("{k}.run"))).collect() }
    }
}

pub(super) fn catalog(packs: &Path) -> BlockCatalog {
    tmf_track3d::pieces::probe::set_packs(packs);
    BlockCatalog::load(&tmf_pak::PackSet::open(packs).unwrap(), Some("Stadium")).unwrap()
}

/// `TMF_ONLY=2,c1`: only the second track and the first one for two. `TMF_PORTAL_TRACKS`: drafts in another folder.
fn recipes() -> Vec<Source> {
    let only = std::env::var("TMF_ONLY").ok();
    let campaigns = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmf-client/assets/campaigns");
    let mut all = Vec::new();
    for (folder, short) in [("portal", ""), ("portal-coop", "c")] {
        let dir = std::env::var_os("TMF_PORTAL_TRACKS").map_or_else(|| campaigns.join(folder).join("src"), PathBuf::from);
        for n in 1..=20 {
            let id = format!("{short}{n}");
            if only.as_ref().is_some_and(|o| !o.split(',').any(|w| w == id)) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(dir.join(format!("{n}.track"))) else { continue };
            let preview = std::fs::read(dir.join(format!("{n}.jpg"))).unwrap_or_default();
            all.push(Source { dir: dir.clone(), n, id, recipe: Recipe { preview, ..Recipe::parse(&text) } });
        }
    }
    assert!(!all.is_empty());
    all
}

#[test]
#[ignore = "needs the installed game"]
fn the_tracks_are_those_of_their_recipes() {
    let cat = catalog(&tmf_paths::find_packs(None).unwrap());
    for t in recipes() {
        assert_eq!(std::fs::read(t.shipped()).unwrap(), t.build(&cat), "{}: build_the_tracks_and_drive_the_plans writes it anew", t.id);
    }
}

/// Opened, changed and saved in the editor a track has the blocks it had, end pieces included: the steps of `map_bytes`
/// in `tmf_editor_app::state`.
#[test]
#[ignore = "needs the installed game"]
fn the_editor_keeps_the_blocks_of_the_tracks() {
    use tmf_editor::challenge::{Challenge, challenge_bytes};
    use tmf_editor::map::{BASE_GROUND_Y, Map};
    let cat = catalog(&tmf_paths::find_packs(None).unwrap());
    let read = |b: &[u8]| Challenge::parse(&challenge_bytes(b).unwrap()).unwrap();
    for t in recipes() {
        let mut map = Map::from_challenge(read(&std::fs::read(t.shipped()).unwrap()));
        let blocks = map.blocks().to_vec();
        assert_eq!(tmf_editor::clips::sync(&mut map, &cat, BASE_GROUND_Y - 1), (0, 0), "{}: end pieces that came and went", t.id);
        map.prepare_save(&cat);
        assert_eq!(read(&map.to_bytes().unwrap()).blocks, blocks, "{}", t.id);
        println!("{}: {} blocks, {} of them end pieces", t.id, blocks.len(), blocks.iter().filter(|b| cat.get(&b.name).is_some_and(|i| i.is_clip())).count());
    }
}

/// Every track can be done: the recorded run gets to the finish, however slowly. The author times are driven by hand.
#[test]
#[ignore = "needs the installed game"]
fn the_recorded_runs_reach_the_finish() {
    let packs = tmf_paths::find_packs(None).unwrap();
    for t in recipes() {
        let n = &t.id;
        let runs: Vec<Run> = t.runs().iter().map(|f| std::fs::read_to_string(f).ok().and_then(|t| Run::parse(&t)).unwrap_or_else(|| panic!("no run of track {n}"))).collect();
        let mut cars = t.cars(&packs);
        all_there(together(&mut cars, |c| c.replay(&runs[c.seat]))).unwrap();
        // A medal is for each driver, by the own time.
        let times: Vec<i32> = cars.iter().map(|c| c.now.finish_time_ms.unwrap_or_else(|| panic!("{n}: no finish")) as i32).collect();
        let [bronze, silver, gold, author] = t.medals;
        println!("{n}: hit by towers {:?} times", cars.iter().map(|c| c.cover.hits()).collect::<Vec<_>>());
        println!("{n} {}: {times:?} ms, author {author}, gold {gold}, silver {silver}, bronze {bronze}", t.name);
        assert!(0 < author && author < gold && gold < silver && silver < bronze, "{n}: {:?}", t.medals);
    }
}

/// The recorded run of a track, kept as a race keeps it, drives along: in the same place in every tick, with its portals
/// when they were placed, and the car beside it drives as it did alone. `TMF_GHOSTS`: a folder for the replays.
#[cfg(feature = "fv")]
#[test]
#[ignore = "needs the installed game"]
fn a_recorded_run_drives_along() {
    use crate::mod_tape::{About, Tape, wrap};
    use tmf_modes::options::RaceModes;
    let packs = tmf_paths::find_packs(None).unwrap();
    let kept = std::env::var_os("TMF_GHOSTS").map(PathBuf::from);
    let dir = kept.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("tmf-modghost-{}", std::process::id())));
    std::fs::create_dir_all(&dir).unwrap();
    for t in recipes().iter().filter(|t| t.players == 1) {
        let (n, track) = (&t.id, t.shipped());
        let asked = crate::course::asked(&track);
        assert!(asked.iter().any(|m| m == "portal"), "{n}: {asked:?}");
        let run = Run::parse(&t.read("run").unwrap()).unwrap();
        let first = t.cars(&packs).remove(0);
        let about = About { names: vec!["Run".into()], modes: RaceModes { modes: asked.clone(), ..Default::default() }, course: tmf_editor::mode_chunk::read(&std::fs::read(&track).unwrap()).unwrap().unwrap(), track: Some(track.clone()), packs: Some(packs.clone()), ..Default::default() };
        let tape = Tape::new(about, Some(first.portals.clone()), None);
        let mut first = Car { sim: wrap(&tape, 0, first.sim, first.jumps.clone()), ..first };
        let finish = first.replay(&run).unwrap();
        tape.save(dir.clone(), &format!("track-{n}")).join().unwrap();
        let file = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()).find(|f| f.file_name().unwrap().to_string_lossy().starts_with(&format!("track-{n} "))).expect("a replay");

        // In the lists of this track, and in no other.
        assert_eq!(crate::course::asked(&file), asked);
        let tmf_library::Record::Replay(entry) = tmf_library::read_record(tmf_library::FileMeta { path: file.to_string_lossy().into_owned(), size: 0, mtime_ns: 0 }) else { panic!("{n}: no replay") };
        assert_eq!((entry.time_ms, crate::mod_ghost::time(&entry, &asked), crate::mod_ghost::time::<String>(&entry, &[])), (None, finish, None));
        let replay = tmf_replay::ReplayFile::read_path(&file).unwrap();
        assert!(crate::mod_ghost::load(&replay, &file, &[]).is_err() && crate::mod_ghost::load(&replay, &file, &["football"]).is_err());
        let ghost = crate::mod_ghost::load(&replay, &file, &asked.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        assert_eq!((ghost.finish_ms, ghost.splits.len() as u32), (finish, first.now.checkpoints_total + 1));

        let mut second = t.cars(&packs).remove(0);
        let mut todo = run.0.iter().peekable();
        let (mut most, mut widest) = (0, 0.0f32);
        while second.now.finish_time_ms.is_none() {
            while let Some((_, d)) = todo.next_if(|(t, _)| *t <= second.tick) {
                second.act(*d).unwrap();
            }
            let before = second.at();
            second.step();
            let ms = f64::from(second.now.race_time_ms as u32);
            if finish.is_some_and(|f| ms > f64::from(f)) {
                break;
            }
            let (at, turned) = ghost.pose_at(ms).unwrap();
            assert_eq!(at, second.at(), "{n}, {ms} ms");
            assert!(turned.dot(second.rotation()).abs() > 0.99999, "{n}, {ms} ms");
            // Half a tick earlier it is on one side of a portal or the other.
            let half = ghost.pose_at(ms - 5.0).unwrap().0;
            let step = second.velocity().length() * 0.01 + 0.5;
            assert!(half.distance(before) < step || half.distance(at) < step, "{n}, {ms} ms: {half} between {before} and {at}");
            widest = widest.max(before.distance(at));
            let doors = ghost.doors_at(ms);
            most = most.max(doors.len());
            // Read from the file its axes are made unit length once more, which may move the last digit.
            let apart = |a: &portal::Portal, b: &portal::Portal| a.center.distance(b.center) + a.normal.distance(b.normal) + a.up.distance(b.up);
            let there = portal::view::doors(&lock(&second.portals));
            assert!(doors.len() == there.len() && doors.iter().zip(&there).all(|(a, b)| apart(&a.at, &b.at) < 1e-4), "{n}, {ms} ms: {:?}", doors.iter().map(|d| d.at).collect::<Vec<_>>());
        }
        assert_eq!((second.now.finish_time_ms, second.now.car.position), (finish, first.now.car.position), "{n}");
        println!("{n}: {finish:?} ms, {} jumps, widest {widest:.1} m, {most} portals at once", first.jumps.count());
    }
    if kept.is_none() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// `<n>.falls` goes into the water after the start and after every checkpoint, or takes the key, and still gets to the finish from there,
/// standing. The other car of two drives on meanwhile.
/// In a game each car has a simulation of its own, and they are never in quite the same tick. `TMF_APART=<ticks>,...`:
/// other distances.
#[test]
#[ignore = "needs the installed game"]
fn a_run_of_two_does_not_hang_on_a_tick() {
    let packs = tmf_paths::find_packs(None).unwrap();
    let apart = std::env::var("TMF_APART").unwrap_or_else(|_| "3".into());
    let mut failed = Vec::new();
    for t in recipes().iter().filter(|t| t.players > 1) {
        let runs: Vec<Run> = t.runs().iter().map(|f| Run::parse(&std::fs::read_to_string(f).unwrap()).unwrap()).collect();
        for (behind, late) in apart.split(',').map(number::<u32>).flat_map(|b| (0..t.players).map(move |s| (b, s))) {
            let mut cars = t.cars(&packs);
            cars[late].behind = behind;
            let end = all_there(together(&mut cars, |c| c.replay(&runs[c.seat])));
            let times: Vec<_> = cars.iter().map(|c| c.now.finish_time_ms).collect();
            println!("{}, car {} {behind} ticks behind: {times:?} {end:?}", t.id, late + 1);
            if end.is_err() || times.contains(&None) {
                failed.push((t.id.clone(), late + 1, behind));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
#[ignore = "needs the installed game"]
fn every_fall_goes_on_at_the_last_checkpoint() {
    let packs = tmf_paths::find_packs(None).unwrap();
    for t in recipes() {
        let n = &t.id;
        let plan = t.read("falls").unwrap_or_else(|| panic!("no falls on track {n}"));
        let mut cars = t.cars(&packs);
        // In a closed hall nobody falls.
        let falls = plan.lines().filter(|l| l.starts_with("fall") || *l == "respawn").count() as u32;
        assert!(falls > cars[0].now.checkpoints_total, "{n}: {falls} falls");
        let end = drive_all(&mut cars, &plan);
        assert!(matches!(end, Ok(Some(_))), "{n}: {end:?}");
        println!("{n}: {falls} falls, finish after {} ms", end.unwrap().unwrap());
    }
}

/// Whoever stays in front of a tower stands at the checkpoint again with the third hit, or with the second after one on the way there.
#[test]
#[ignore = "needs the installed game"]
fn the_third_hit_goes_back_to_the_checkpoint() {
    let packs = tmf_paths::find_packs(None).unwrap();
    let Some(t) = recipes().into_iter().find(|t| t.id == "13") else { return };
    let plan = t.read("plan").unwrap().replace("\r\n", "\n");
    let mut probe = t.cars(&packs).remove(0);
    let way: String = plan.split_inclusive('\n').take_while(|l| probe.drive(l).unwrap().is_none() && probe.now.checkpoints_collected == 0).collect();
    let mut car = t.cars(&packs).remove(0);
    car.drive(&way).unwrap();
    assert_eq!((car.now.checkpoints_collected, car.now.respawn_count), (0, 0));
    let (mut first, mut last, hits) = (car.at(), car.at(), car.cover.hits());
    for _ in 0..6000 {
        // Past the cube, into the open before the second tower.
        car.head_for(Vec3::new(404.0, 40.0, 329.0), 20.0, 1.0);
        if car.at().x > 396.0 {
            car.hold(0, false);
        }
        car.step();
        if car.now.checkpoints_collected == 0 {
            first = car.at();
        }
        if car.now.respawn_count > 0 {
            break;
        }
        last = car.at();
    }
    println!("from {last} to {} after {} hits, {:.1} s", car.at(), car.cover.hits() - hits, car.tick as f32 / 100.0);
    assert_eq!((car.now.checkpoints_collected, car.now.respawn_count), (1, 1));
    assert!((2..=3).contains(&(car.cover.hits() - hits)));
    assert!(car.at().distance(first) < 25.0, "{} is not the checkpoint", car.at());
}

/// `<n>.cheats`: ways around the idea of the track, one after an empty line each. None gets to the next checkpoint. On a
/// track for two these are ways for one car alone while the other stands where it is.
#[test]
#[ignore = "needs the installed game"]
fn no_way_around_the_portals() {
    let packs = tmf_paths::find_packs(None).unwrap();
    for t in recipes() {
        let n = &t.id;
        let text = t.read("cheats").unwrap_or_else(|| panic!("no cheats for track {n}"));
        for (i, plan) in text.replace("\r\n", "\n").split("\n\n").filter(|p| lines(p).next().is_some()).enumerate() {
            let mut cars = t.cars(&packs);
            // Before `try` the way is that of the track.
            let (way, attempt) = plan.split_once("try\n").unwrap_or(("", plan));
            drive_all(&mut cars, way).unwrap_or_else(|e| panic!("{n}, cheat {}: {e}", i + 1));
            let before: Vec<_> = cars.iter().map(|c| c.now.checkpoints_collected).collect();
            let end = drive_all(&mut cars, attempt);
            println!("{n}, cheat {}: {end:?} at {}", i + 1, cars.iter().map(|c| c.at().to_string()).collect::<Vec<_>>().join(" and "));
            for (c, before) in cars.iter().zip(before) {
                assert!(c.now.finish_time_ms.is_none() && c.now.checkpoints_collected == before, "{n}, cheat {} works:\n{plan}", i + 1);
            }
        }
    }
}

/// Portals in a wall that stood on the ground before [`portal`]'s `STEP` went from 2.2 m to 1.2 m:
/// whether a car that comes out of one gets farther than out of any portal there was before. Asked for all walls seen
/// from the way of the recorded run, by a real car that comes out at several speeds and keeps its foot down. A lead is
/// the way of the recorded run between two checkpoints that it cuts off; `TMF_ONLY` as elsewhere.
#[test]
#[ignore = "needs the installed game, takes long"]
fn what_portals_that_stay_up_cut_off() {
    let packs = tmf_paths::find_packs(None).unwrap();
    let (todo, opens) = (Mutex::new(recipes()), Mutex::new(()));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some(t) = { let mut l = lock(&todo); l.pop() } {
                    println!("{}", cut_off(&t, &packs, &opens));
                }
            });
        }
    });
}

/// Speeds (m/s) and headings (rad, from straight out of the wall) of a car that comes out.
const EXITS: [(f32, f32); 6] = [(12.0, 0.0), (22.0, 0.0), (35.0, 0.0), (55.0, 0.0), (30.0, 0.5), (30.0, -0.5)];

fn cut_off(t: &Source, packs: &Path, opens: &Mutex<()>) -> String {
    use std::fmt::Write;
    let runs: Vec<Run> = t.runs().iter().map(|f| Run::parse(&std::fs::read_to_string(f).unwrap()).unwrap()).collect();
    let (mut cars, mut probe) = {
        let _one = lock(opens);
        (t.cars(packs), Car::all(packs, &t.shipped(), t.reach, 1).remove(0))
    };
    // With a run that does not reach the finish any more: as far as it gets.
    let ends = together(&mut cars, |c| c.replay(&runs[c.seat]));
    let mut out = format!("CUT {}: runs {ends:?}\n", t.id);
    let reach = probe.options.reach().min(400.0);
    // Portals, each with the leg and the tick from which it is first seen.
    let (mut old, mut new): (Vec<(Portal, usize, usize)>, Vec<(Portal, usize, usize)>) = Default::default();
    for (seat, car) in cars.iter().enumerate() {
        let (mut hits, mut places) = (HashSet::new(), HashSet::new());
        for i in (0..car.way.len()).step_by(50) {
            let (at, leg) = car.way[i];
            let eye = at + Vec3::Y * 1.1;
            for (yaw, pitch) in (0..72).flat_map(|y| [-4.0f32, 0.0, 4.0, 8.0, 12.0, 16.0, 20.0, 26.0, 34.0].map(|p| (5.0 * y as f32, p))) {
                let d = Quat::from_rotation_y(yaw.to_radians()) * Quat::from_rotation_x(-pitch.to_radians()) * Vec3::Z;
                let Some((far, n)) = probe.world.ray(eye, d, reach).filter(|(_, n)| n.y.abs() < 0.1) else { continue };
                let cell = |p: Vec3, by: f32| (p / by).round().as_ivec3().to_array();
                if !hits.insert((leg, cell(eye + d * far, 1.5), cell(n, 0.5))) {
                    continue;
                }
                let Some(p) = portal::place(&probe.world, eye, d, 0.0, reach) else { continue };
                let below = [0.3, 1.5].into_iter().filter_map(|o| probe.world.ray(p.center + p.normal * o, Vec3::NEG_Y, portal::HALF.y + 2.2)).map(|h| h.0).reduce(f32::min);
                let sill = below.map(|b| b - portal::HALF.y).filter(|s| *s > 0.3);
                if places.insert((leg, cell(p.center, 3.0), cell(n, 0.5))) {
                    let entry = (p, seat * 100 + leg as usize, i);
                    let Some(s) = sill else {
                        old.push(entry);
                        continue;
                    };
                    new.push(entry);
                    old.push((Portal { center: p.center - Vec3::Y * s, ..p }, entry.1, i));
                }
            }
        }
    }
    // The way of a leg, and the best lead on it so far for each exit.
    let mut legs: BTreeMap<usize, Vec<Vec3>> = Default::default();
    let mut begins: HashMap<usize, usize> = HashMap::new();
    for (seat, car) in cars.iter().enumerate() {
        for (i, (at, leg)) in car.way.iter().enumerate() {
            begins.entry(seat * 100 + *leg as usize).or_insert(i);
            legs.entry(seat * 100 + *leg as usize).or_default().push(*at);
        }
    }
    let mut lead = |p: &Portal, leg: usize, seen: usize, exit: (f32, f32)| -> i32 {
        let (way, begin) = (&legs[&leg], begins[&leg]);
        let mut best = 0;
        for (n, at) in probe.come_out(p, exit).into_iter().enumerate() {
            // The latest place of the recorded run this one is at.
            for j in (0..way.len()).rev().step_by(10) {
                let ahead = (begin + j) as i32 - seen as i32 - 5 * n as i32;
                if ahead <= best {
                    break;
                }
                let to = way[j] - at;
                let up = Vec3::Y * 0.8;
                if to.y.abs() < 1.5 && to.with_y(0.0).length() < 5.0 && (to.length() < 0.5 || probe.world.ray(at + up, to.normalize(), to.length()).is_none()) {
                    best = ahead;
                    break;
                }
            }
        }
        best
    };
    let mut best: BTreeMap<(usize, usize), (i32, String)> = Default::default();
    for (e, exit) in EXITS.into_iter().enumerate() {
        for (p, leg, seen) in &old {
            let l = lead(p, *leg, *seen, exit);
            let b = best.entry((*leg, e)).or_default();
            if l > b.0 {
                *b = (l, format!("{:.1}", p.center));
            }
        }
    }
    let _ = writeln!(out, "CUT {}: {} portals that stay up, {} others and as they stood before, {} legs", t.id, new.len(), old.len() - new.len(), begins.len());
    for (e, exit) in EXITS.into_iter().enumerate() {
        for (p, leg, seen) in &new {
            let l = lead(p, *leg, *seen, exit);
            let (b, there) = best.get(&(*leg, e)).cloned().unwrap_or_default();
            if l > b + 50 {
                let _ = writeln!(
                    out, "CUT {} NEW: car {} after checkpoint {}, portal at {:.1} facing {:.1}, out at {} m/s {:+.1}: {:.1} s ahead, before {:.1} s at best ({there})",
                    t.id, leg / 100 + 1, leg % 100, p.center, p.normal, exit.0, exit.1, l as f32 / 100.0, b as f32 / 100.0
                );
            }
        }
    }
    for ((leg, e), (l, there)) in best {
        let _ = writeln!(out, "CUT {} before: car {} after checkpoint {}, out at {} m/s {:+.1}: {:.1} s ahead at {there}", t.id, leg / 100 + 1, leg % 100, EXITS[e].0, EXITS[e].1, l as f32 / 100.0);
    }
    out
}

/// Track 13 by its plan, with its tower that slows as it was and as it is: when it is where.
#[test]
#[ignore = "needs the installed game"]
fn what_the_slowing_tower_costs_on_cover() {
    let packs = tmf_paths::find_packs(None).unwrap();
    let cat = catalog(&packs);
    let Some(t) = recipes().into_iter().find(|t| t.id == "13") else { return };
    let (text, plan) = (t.read("track").unwrap(), t.read("plan").unwrap().replace("\r\n", "\n"));
    for (word, line) in [("hardly", "1 slow"), ("before", "9.333333 slow"), ("now", "14 slow")] {
        assert_eq!(text.matches("14 slow").count(), 1);
        let recipe = Recipe { preview: std::fs::read(t.path("jpg")).unwrap_or_default(), ..Recipe::parse(&text.replace("14 slow", line)) };
        let file = std::env::temp_dir().join(format!("opentmf-cover-{word}.Challenge.Gbx"));
        std::fs::write(&file, recipe.build(&cat)).unwrap();
        let mut car = Car::new(&packs, &file, t.reach);
        let end = car.drive(&plan);
        let (hits, mut struck) = (car.cover.hits(), Vec::new());
        for i in 1..car.way.len() {
            let v = |i: usize| car.way[i].0.distance(car.way[i - 1].0) * 360.0;
            if i > 14 && v(i) < v(i - 12) - 15.0 && struck.last().is_none_or(|(at, ..): &(usize, f32, f32)| i > at + 60) {
                struck.push((i, v(i - 12), v(i)));
            }
        }
        let gates: Vec<_> = (1..car.way.len()).filter(|i| car.way[*i].1 != car.way[*i - 1].1).map(|i| i as f32 / 100.0).collect();
        println!("COVER {word}: {end:?}, {hits} hits, checkpoints at {gates:?} s, sudden losses of speed (tick, km/h before, after) {struck:.0?}");
        std::fs::remove_file(&file).unwrap();
    }
}

/// Builds the tracks and drives their plans.
#[test]
#[ignore = "needs the installed game; writes assets/campaigns/portal and portal-coop"]
fn build_the_tracks_and_drive_the_plans() {
    let packs = tmf_paths::find_packs(None).unwrap();
    let cat = catalog(&packs);
    for t in recipes() {
        let (n, file) = (&t.id, t.shipped());
        std::fs::write(&file, t.build(&cat)).unwrap();
        println!("{n} {}: {} bytes", t.name, std::fs::metadata(&file).unwrap().len());
        // `TMF_PLAN=falls`: that one instead, without writing the run.
        let kind = std::env::var("TMF_PLAN").unwrap_or_else(|_| "plan".into());
        let Some(plan) = t.read(&kind) else { continue };
        let mut cars = t.cars(&packs);
        let trace = std::env::var("TMF_TRACE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        cars.iter_mut().for_each(|c| c.trace = trace);
        println!("  start at {}, {} checkpoints", cars[0].at(), cars[0].now.checkpoints_total);
        match drive_all(&mut cars, &plan) {
            Ok(Some(ms)) => {
                if kind == "plan" {
                    for (c, f) in cars.iter().zip(t.runs()) {
                        std::fs::write(f, c.run().to_string()).unwrap();
                    }
                }
                println!("  finish after {ms} ms");
            }
            Ok(None) => println!("  the plan ends at {} without the finish", cars.iter().map(|c| c.at().to_string()).collect::<Vec<_>>().join(" and ")),
            Err(e) => println!("  FAILED: {e}"),
        }
        if std::env::var_os("TMF_SHOTS").is_some() {
            let mut stage = shots::Stage::new(&file);
            let machines = stage.machines(None, false);
            let mut picture = |name: &str, [eye, at]: [Vec3; 2]| {
                stage.save(&format!("{n}-{name}"), &tmf_render::Camera::look_at(eye, at, 1.05, 1600.0 / 900.0, 0.1, 5000.0), &machines, None);
            };
            // `TMF_VIEW=<name> <eye> <target>;...`: these pictures instead.
            if let Ok(v) = std::env::var("TMF_VIEW") {
                for w in v.split(';').map(|v| v.split_whitespace().collect::<Vec<_>>()) {
                    picture(w[0], [vec3(&w[1..]), vec3(&w[4..])]);
                }
                continue;
            }
            picture("above", t.from_above());
            // `TMF_PREVIEWS=1`: the picture for the menus as well, which the next build takes in.
            if std::env::var_os("TMF_PREVIEWS").is_some() {
                let [eye, at] = t.view.unwrap_or_else(|| t.from_above());
                stage.preview(&t.path("jpg"), &tmf_render::Camera::look_at(eye, at, 0.8, 16.0 / 9.0, 0.1, 5000.0), &machines);
                continue;
            }
            // The first aim again, as the camera behind the car sees it.
            if let Some([eye, at]) = cars[0].seen.first() {
                let ahead = (*at - *eye).with_y(0.0).normalize();
                picture("behind", [*eye - ahead * 9.0 + Vec3::Y * 2.5, *eye + ahead * 10.0]);
            }
            for (k, s) in cars[0].seen.iter().enumerate() {
                picture(&format!("{:02}", k + 1), *s);
            }
        }
    }
}
