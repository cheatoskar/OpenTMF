//! Own blocks in the track editor "OpenTMF": 3D models from the player's folder, placed freely on roads, ground, blocks
//! and on each other (`tmf_track3d::pieces`). An own addition, not in the original game. This file knows neither the
//! window nor the renderer; the panel is in `pieces_ui.rs`, input and picture are in `pieces_run.rs`.
//!
//! As with the objects (`placing.rs`) the list here is the truth while the editor runs, with undo steps of its own;
//! after every change its bytes go into the track. The original's editors show own blocks and keep them unchanged.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use glam::{Quat, Vec3};
use tmf_place::{History, Hit, Text, World};
use tmf_track3d::pieces::folder::{News, Ready, Watch};
use tmf_track3d::pieces::{GameBlock, Ground, Kind, ModelFile, Piece, Pieces, Pose, Refusal, Shape, build, from_angles, pack};
use tmf_track3d::surface::Surface;

use crate::cubes::Cubes;
use crate::cutting::{self, Cutting, Wish};

/// Checksum of a model file.
pub type Id = u128;

pub const GROUNDS: [(&str, Ground); 12] = [
    ("|Model|As the model says", Ground::Named),
    ("|Model|Asphalt", Ground::All(Surface(16))),
    ("|Model|Concrete", Ground::All(Surface(0))),
    ("|Model|Grass", Ground::All(Surface(2))),
    ("|Model|Dirt", Ground::All(Surface(6))),
    ("|Model|Sand", Ground::All(Surface(5))),
    ("|Model|Ice", Ground::All(Surface(3))),
    ("|Model|Metal", Ground::All(Surface(4))),
    ("|Model|Wood", Ground::All(Surface(14))),
    ("|Model|Rubber", Ground::All(Surface(9))),
    ("|Model|Turbo", Ground::All(Surface(7))),
    ("|Model|Only decoration", Ground::Scenery),
];
pub const TURNS: [f32; 5] = [90.0, 45.0, 15.0, 5.0, 1.0];
const REACH: f32 = 5000.0;

/// A model the bar offers.
pub struct Entry {
    /// With its folders.
    pub name: String,
    /// `None`: it only lies in the track.
    pub path: Option<PathBuf>,
    pub ready: Ready,
}

impl Entry {
    pub fn id(&self) -> Id {
        self.ready.shape.file.id
    }

    /// Of its picture among the bar's.
    pub fn key(&self) -> String {
        icon_key(self.id())
    }
}

/// What a tile of the bar stands for while own blocks are open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnTile {
    /// A folder inside the open one, by its name.
    Folder(String),
    /// Of [`OwnBlocks::entries`].
    Model(usize),
    /// The player's Minecraft blocks.
    Cubes,
}

pub fn icon_key(id: Id) -> String {
    format!("own:{id:032x}")
}

/// For the next piece placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hand {
    pub rotation: Quat,
    /// Above the surface.
    pub lift: f32,
    pub scale: f32,
    pub ground: Ground,
}

impl Default for Hand {
    fn default() -> Hand {
        Hand { rotation: Quat::IDENTITY, lift: 0.0, scale: 1.0, ground: Ground::Named }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    /// Pieces lean with the surface under them.
    pub align: bool,
    pub grid: bool,
    /// Metres; the blocks' own cells are 32.
    pub step: f32,
    /// Degrees of one turn.
    pub turn: f32,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules { align: false, grid: false, step: 4.0, turn: 15.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// About the world's up axis.
    Turn,
    /// About the piece's own side and long axes.
    Tilt,
    Roll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Open(bool),
    /// The folder of the player's models in the bar, in place of the game's blocks.
    List(bool),
    Pick(Id),
    Folder,
    /// Takes the block chosen in the bar ([`OwnBlocks::block`]) out of its cells.
    Block,
    Copy,
    Cut,
    Paste,
    /// Copies the chosen piece and takes the copy into the hand.
    Duplicate,
    Delete,
    CloseNotice,
    Opening(cutting::Act),
    /// The folder of the player's Minecraft blocks.
    Cubes(bool),
    /// The folder of a tile, by its place in [`OwnBlocks::bar`].
    Enter(usize),
    Cube(usize),
}

#[derive(Clone, Copy)]
struct Drag {
    index: usize,
    /// From the surface under the pointer to the piece.
    offset: Vec3,
    old: Piece,
}

pub struct OwnBlocks {
    /// The editor with our additions; the others only show them.
    pub offered: bool,
    /// Clicks place freely. The bar stays that of the game's blocks.
    pub open: bool,
    /// The bar shows the player's models instead.
    pub listed: bool,
    /// They could not be read: nothing is changed and nothing written.
    pub locked: bool,
    pub entries: Vec<Entry>,
    /// The folder open in the bar: empty, or with `/` at its end.
    pub inside: String,
    /// Files of the folder that cannot be used: name, path, reason.
    pub bad: Vec<(String, PathBuf, Refusal)>,
    pub pieces: Pieces,
    pub held: Option<Id>,
    pub hand: Hand,
    pub rules: Rules,
    pub selected: Option<usize>,
    pub notice: Option<Text>,
    /// The game's block that can be placed freely now.
    pub block: Option<GameBlock>,
    /// Its shape is being read from the game.
    reading: Option<mpsc::Receiver<Result<Ready, Refusal>>>,
    /// Counts what changes the picture.
    pub generation: u64,
    /// Authors the player names, for models that say nothing themselves.
    credits: HashMap<Id, String>,
    copied: Option<(Arc<ModelFile>, Hand)>,
    pub cutting: Cutting,
    pub cubes: Cubes,
    pub(crate) last_wish: Wish,
    pub(crate) last_tunnel: crate::tunneling::Plan,
    pub(crate) hit: Option<Hit>,
    pub(crate) over: Option<usize>,
    drag: Option<Drag>,
    history: History<Pieces>,
    saved: Pieces,
    changed: bool,
    shapes: Vec<Arc<Shape>>,
    worlds: HashMap<Id, World>,
    watch: Option<Watch>,
    folder: Option<PathBuf>,
}

pub fn told(r: &Refusal) -> Text {
    let t = Text::new(r.msgid);
    if r.detail.is_empty() { t } else { t.with(&r.detail) }
}

/// Turns the up axis onto `n` on the shortest way.
fn lean(n: Vec3) -> Quat {
    Quat::from_rotation_arc(Vec3::Y, n.try_normalize().unwrap_or(Vec3::Y))
}

fn world_of(s: &Shape) -> World {
    World::new(s.visual.meshes.iter().flat_map(|m| {
        let at = |k: u32| m.vertices.get(k as usize).map(|v| Vec3::from_array(v.position));
        m.indices.chunks_exact(3).filter_map(move |t| Some(([at(t[0])?, at(t[1])?, at(t[2])?], 0)))
    }))
}

impl OwnBlocks {
    /// `data`: what the track carries; `folder`: where the player's models are. `None`: nothing to do with this track.
    pub fn begin(offered: bool, data: Result<Option<&[u8]>, String>, folder: Option<PathBuf>) -> Option<OwnBlocks> {
        if !offered && matches!(data, Ok(None)) {
            return None;
        }
        let read = data.map_err(Text::from).and_then(|d| {
            let p = d.map_or(Ok(Pieces::default()), pack::read).map_err(|e| told(&e))?;
            let shapes = build::shapes(&p).map_err(|e| told(&e))?;
            build::check(&p, &shapes).map_err(|e| told(&e))?;
            Ok((p, shapes))
        });
        let ((pieces, shapes), problem) = match read {
            Ok(r) => (r, None),
            Err(e) => {
                eprintln!("Own blocks of the track: {e}");
                (Default::default(), Some(e))
            }
        };
        let mut o = OwnBlocks {
            offered,
            open: false,
            listed: false,
            locked: problem.is_some(),
            entries: Vec::new(),
            inside: String::new(),
            bad: Vec::new(),
            held: None,
            hand: Hand::default(),
            rules: Rules::default(),
            selected: None,
            block: None,
            reading: None,
            notice: problem.filter(|_| offered),
            generation: 1,
            credits: HashMap::new(),
            copied: None,
            cutting: Cutting::Off,
            cubes: Cubes::default(),
            last_wish: Wish::default(),
            last_tunnel: Default::default(),
            hit: None,
            over: None,
            drag: None,
            history: History::new(pieces.clone()),
            saved: pieces.clone(),
            pieces,
            changed: false,
            worlds: HashMap::new(),
            shapes: Vec::new(),
            watch: None,
            folder,
        };
        // The shape may be known from a file with the same content and another name.
        for (s, file) in shapes.into_iter().zip(o.pieces.models.clone()) {
            o.know(&s);
            if let Some(c) = file.credit.clone().filter(|_| !file.names_author()) {
                o.credits.insert(file.id, c);
            }
            if let Ok(ready) = Ready::of(file.clone()) {
                o.entries.push(Entry { name: file.name.clone(), path: None, ready });
            }
            o.shapes.push(s);
        }
        Some(o)
    }

    fn know(&mut self, s: &Shape) {
        self.worlds.entry(s.file.id).or_insert_with(|| world_of(s));
    }

    pub fn shapes(&self) -> &[Arc<Shape>] {
        &self.shapes
    }

    pub fn can_edit(&self) -> bool {
        self.offered && !self.locked
    }

    pub fn unsaved(&self) -> bool {
        !self.locked && self.pieces.list != self.saved.list
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.pieces.clone();
    }

    /// Folders first, as in the bar of the game's blocks. Blocks and cubes that stand on the track have their own places.
    pub fn bar(&self) -> Vec<OwnTile> {
        let (mut folders, mut models) = (Vec::new(), Vec::new());
        for (i, e) in self.entries.iter().enumerate().filter(|(_, e)| e.path.is_some() || e.ready.file.kind() == Kind::Model) {
            match e.name.strip_prefix(&self.inside).map(|n| n.split_once('/')) {
                Some(Some((dir, _))) if !folders.iter().any(|f| matches!(f, OwnTile::Folder(d) if d == dir)) => folders.push(OwnTile::Folder(dir.into())),
                Some(None) => models.push(OwnTile::Model(i)),
                _ => {}
            }
        }
        folders.extend((self.inside.is_empty() && self.cubes.there).then_some(OwnTile::Cubes));
        folders.extend(models);
        folders
    }

    /// Of a folder in the open one: the first model in it.
    pub fn first_in(&self, dir: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name.strip_prefix(&self.inside).and_then(|n| n.split_once('/')).is_some_and(|(d, _)| d == dir))
    }

    pub fn enter(&mut self, dir: &str) {
        self.inside += dir;
        self.inside.push('/');
    }

    /// One folder up; `false`: there is none.
    pub fn leave(&mut self) -> bool {
        let there = self.inside.pop().is_some();
        self.inside.truncate(self.inside.rfind('/').map_or(0, |i| i + 1));
        there
    }

    pub fn entry(&self, id: Id) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id() == id)
    }

    /// Opens or closes the tools. The folder is watched from the first opening on.
    pub fn show(&mut self, on: bool) {
        self.cancel();
        self.cut_escape();
        self.held = None;
        self.selected = None;
        self.open = on && self.can_edit();
        self.list(false);
        if self.open && self.watch.is_none() {
            self.watch = self.folder.clone().map(Watch::start);
            self.cubes.there = !tmf_paths::minecraft_jars().is_empty();
        }
        if let Some(w) = &self.watch {
            w.set_active(self.open);
        }
    }

    /// The player's models in the bar, from their first folder on.
    pub fn list(&mut self, on: bool) {
        self.listed = on && self.open;
        self.cubes.open = false;
        self.inside.clear();
    }

    pub fn folder(&self) -> Option<&PathBuf> {
        self.folder.as_ref()
    }

    /// A file dropped onto the window; the folder's thread brings it into the bar.
    pub fn take_file(&mut self, file: &std::path::Path) {
        if let Some(Err(why)) = self.folder.as_ref().map(|dir| tmf_track3d::pieces::folder::take_in(dir, file)) {
            self.notice = Some(told(&why));
        }
    }

    /// Takes what the folder's thread has read; `true`: there are new pictures for the bar.
    pub fn poll(&mut self) -> bool {
        let news: Vec<News> = self.watch.iter().flat_map(Watch::news).collect();
        let mut any = !news.is_empty();
        news.into_iter().for_each(|n| self.take(n));
        match self.reading.as_ref().map(mpsc::Receiver::try_recv) {
            None | Some(Err(mpsc::TryRecvError::Empty)) => {}
            Some(r) => {
                self.reading = None;
                any = true;
                match r {
                    Ok(Ok(ready)) => self.hold(ready),
                    Ok(Err(why)) => self.notice = Some(told(&why)),
                    Err(_) => {}
                }
            }
        }
        any
    }

    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    /// The game's block into the hand. Its shape takes a moment, so a thread reads it.
    pub fn take_block(&mut self, b: &GameBlock) {
        let file = Arc::new(ModelFile::of_block(b));
        if self.entry(file.id).is_some() {
            self.held = None;
            self.pick(file.id);
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || tx.send(Ready::of(file)));
        self.reading = Some(rx);
    }

    /// An empty hand, also when a block is only on its way there.
    pub(crate) fn put_away(&mut self) {
        (self.held, self.reading) = (None, None);
    }

    /// A model that is in no file of the folder.
    fn hold(&mut self, ready: Ready) {
        let id = ready.shape.file.id;
        self.offer(ready);
        if self.open {
            self.held = None;
            self.pick(id);
        }
    }

    pub(crate) fn offer(&mut self, ready: Ready) {
        self.know(&ready.shape);
        if self.entry(ready.shape.file.id).is_none() {
            self.entries.push(Entry { name: ready.file.name.clone(), path: None, ready });
        }
    }

    /// Waits for the first look at the folder (scripts).
    pub fn wait_for(&mut self, name: &str, longest: std::time::Duration) -> bool {
        let end = std::time::Instant::now() + longest;
        while !self.entries.iter().any(|e| e.name == name) {
            let Some(n) = self.watch.as_ref().and_then(|w| w.wait(end.saturating_duration_since(std::time::Instant::now()))) else { return false };
            self.take(n);
        }
        true
    }

    fn take(&mut self, n: News) {
        let path = match &n {
            News::Found(f) => f.path.clone(),
            News::Gone(p) => p.clone(),
        };
        self.bad.retain(|b| b.1 != path);
        let on_track = |e: &Entry, all: &[Arc<Shape>]| all.iter().any(|s| s.file.id == e.id());
        // A changed file is another model; the pieces that stand keep the old one.
        let shapes = &self.shapes;
        self.entries.retain_mut(|e| {
            if e.path.as_ref() != Some(&path) {
                return true;
            }
            e.path = None;
            on_track(e, shapes)
        });
        if let News::Found(f) = n {
            match f.model {
                Ok(ready) => {
                    let id = ready.shape.file.id;
                    self.know(&ready.shape);
                    match self.entries.iter_mut().find(|e| e.id() == id) {
                        Some(e) => (e.name, e.path) = (f.name, Some(f.path)),
                        None => self.entries.push(Entry { name: f.name, path: Some(f.path), ready }),
                    }
                }
                Err(why) => self.bad.push((f.name, f.path, why)),
            }
        }
        self.entries.sort_by_cached_key(|e| (e.path.is_none(), e.name.to_lowercase()));
        self.held = self.held.filter(|h| self.entries.iter().any(|e| e.id() == *h));
    }

    /// A click on a tile: takes the model, or lays it down again.
    pub fn pick(&mut self, id: Id) {
        self.cancel();
        self.cut_escape();
        self.selected = None;
        if self.held.take() == Some(id) {
            return;
        }
        let Some(scale) = self.entry(id).map(|e| e.ready.shape.first_scale()) else { return };
        self.held = Some(id);
        self.hand = Hand { scale, ground: self.last_ground(id), ..Hand::default() };
    }

    /// What the model was placed with last.
    fn last_ground(&self, id: Id) -> Ground {
        self.pieces.list.iter().rev().find(|p| self.pieces.models[p.model].id == id).map_or(Ground::Named, |p| p.ground)
    }

    /// The nearest piece on a ray.
    fn piece_under(&self, from: Vec3, d: Vec3, skip: Option<usize>) -> Option<(Hit, usize)> {
        let d = d.try_normalize()?;
        let hits = self.pieces.list.iter().enumerate().filter(|(i, _)| Some(*i) != skip).filter_map(|(i, p)| {
            let s = self.shapes.get(p.model)?;
            let (r, scale) = (p.pose.rotation, p.pose.scale);
            // Past the ball around it?
            let middle = p.pose.position + r * ((s.lo + s.hi) * 0.5 * scale) - from;
            let along = middle.dot(d);
            if (middle - d * along).length() > (s.hi - s.lo).length() * 0.5 * scale + 1e-3 {
                return None;
            }
            let back = r.inverse();
            let h = self.worlds.get(&s.file.id)?.ray(back * (from - p.pose.position) / scale, back * d, REACH / scale)?;
            Some((Hit { point: from + d * (h.way * scale), normal: r * h.normal, tag: 0, way: h.way * scale }, i))
        });
        hits.min_by(|a, b| a.0.way.total_cmp(&b.0.way))
    }

    fn surface(&self, (from, d): (Vec3, Vec3), ground: &World, skip: Option<usize>) -> (Option<Hit>, Option<usize>) {
        let block = ground.ray(from, d, REACH);
        match (block, self.piece_under(from, d, skip)) {
            (Some(b), Some((p, _))) if b.way <= p.way => (Some(b), None),
            (_, Some((p, i))) => (Some(p), Some(i)),
            (b, None) => (b, None),
        }
    }

    /// How far it is to the next surface on this line, and how that looks.
    pub(crate) fn next_surface(&self, from: Vec3, d: Vec3, reach: f32, ground: &World) -> Option<(f32, Vec3)> {
        self.surface((from, d), ground, None).0.filter(|h| h.way < reach).map(|h| (h.way, h.normal))
    }

    /// What lies under the pointer now; `ground`: the blocks and the lawn.
    pub fn point(&mut self, ray: Option<(Vec3, Vec3)>, ground: &World) {
        let skip = self.drag.map(|d| d.index);
        (self.hit, self.over) = ray.map_or((None, None), |r| self.surface(r, ground, skip));
        if let (Some(d), Some(hit)) = (self.drag, self.hit) {
            let mut to = d.old;
            to.pose.position = self.snapped(hit.point + d.offset);
            if self.rules.align {
                // Its own turn about its up axis stays.
                let up = d.old.pose.rotation * Vec3::Y;
                to.pose.rotation = lean(hit.normal) * (lean(up).inverse() * d.old.pose.rotation);
            }
            self.put(d.index, to);
        }
    }

    fn snapped(&self, p: Vec3) -> Vec3 {
        let step = self.rules.step.max(0.01);
        let to = |v: f32| if self.rules.grid { (v / step).round() * step } else { v };
        Vec3::new(to(p.x), p.y, to(p.z))
    }

    /// Where the model in the hand would stand.
    pub fn held_pose(&self) -> Option<Pose> {
        self.held?;
        let h = self.hit?;
        if let Some(p) = self.cube_pose(h) {
            return p.cleaned();
        }
        let mut at = self.snapped(h.point);
        // The grid moves it along the slope, not into it.
        if h.normal.y.abs() > 0.2 {
            at.y -= (h.normal.x * (at.x - h.point.x) + h.normal.z * (at.z - h.point.z)) / h.normal.y;
        }
        let base = if self.rules.align { lean(h.normal) } else { Quat::IDENTITY };
        let up = if self.rules.align { h.normal } else { Vec3::Y };
        Pose { position: at + up * self.hand.lift, rotation: base * self.hand.rotation, scale: self.hand.scale }.cleaned()
    }

    fn put(&mut self, index: usize, to: Piece) {
        // Moved alone it would leave a hole in the tunnel.
        if self.pieces.list.get(index).is_some_and(|p| p.pose != to.pose) && tmf_track3d::pieces::dig::tunnel_of(&self.pieces, index).is_some() {
            self.notice = Some(Text::new(crate::tunneling::PART_OF));
            return;
        }
        if let (Some(p), Some(pose)) = (self.pieces.list.get_mut(index), to.pose.cleaned()) {
            let to = Piece { pose, ..to };
            if *p != to {
                *p = to;
                self.generation += 1;
            }
        }
    }

    /// The left button goes down over the scene.
    pub fn press(&mut self, ray: Option<(Vec3, Vec3)>, ground: &World) {
        if self.held.is_some() {
            if let Some(pose) = self.held_pose() {
                self.place(pose);
            }
            return;
        }
        self.selected = self.over;
        let (Some(index), Some(ray)) = (self.over, ray) else { return };
        let old = self.pieces.list[index];
        // What is under the piece at the pointer is what it is moved over.
        let on = self.surface(ray, ground, Some(index)).0.map_or(old.pose.position, |h| h.point);
        self.drag = Some(Drag { index, offset: old.pose.position - on, old });
    }

    /// Adds the model in the hand; it stays there for the next one.
    pub fn place(&mut self, pose: Pose) {
        let Some(ready) = self.held.and_then(|id| self.entry(id)).map(|e| e.ready.clone()) else { return };
        self.stand(&ready, Piece { model: 0, pose, ground: self.hand.ground }, None);
    }

    /// Puts a piece onto the track, or in the place of another one: a step of its own. `false`: it does not fit.
    pub(crate) fn stand(&mut self, ready: &Ready, piece: Piece, instead: Option<usize>) -> bool {
        let mut new = self.pieces.clone();
        let model = new.number_of(&ready.file);
        let piece = Piece { model, ..piece };
        match instead.and_then(|i| new.list.get_mut(i)) {
            Some(p) => *p = piece,
            None => new.list.push(piece),
        }
        // After an undo there may be one more, of a model that is gone again.
        let mut shapes = self.shapes.clone();
        shapes.truncate(self.pieces.models.len());
        if model == shapes.len() {
            shapes.push(ready.shape.clone());
        }
        let fits = build::check(&new, &shapes).and_then(|()| pack::write(&new).map(|_| ()));
        match fits {
            Ok(()) => {
                (self.pieces, self.shapes) = (new, shapes);
                self.commit();
                true
            }
            Err(why) => {
                self.notice = Some(told(&why));
                false
            }
        }
    }

    /// Another list as one step, its models after those there are; `false`: it does not fit.
    pub(crate) fn settle(&mut self, new: Pieces) -> bool {
        let fits = build::shapes(&new).and_then(|shapes| build::check(&new, &shapes).and_then(|()| pack::write(&new)).map(|_| shapes));
        match fits {
            Ok(shapes) => {
                shapes.iter().for_each(|s| self.know(s));
                (self.pieces, self.shapes) = (new, shapes);
                self.commit();
                true
            }
            Err(why) => {
                self.notice = Some(told(&why));
                false
            }
        }
    }

    /// The pieces after a change, if they still fit onto the track.
    pub(crate) fn changed(&self, change: impl FnOnce(&mut Pieces, &mut Vec<Arc<Shape>>)) -> Result<(Pieces, Vec<Arc<Shape>>), String> {
        let (mut new, mut shapes) = (self.pieces.clone(), self.shapes.clone());
        // After an undo there may be one more, of a model that is gone again.
        shapes.truncate(new.models.len());
        change(&mut new, &mut shapes);
        build::check(&new, &shapes).and_then(|()| pack::write(&new).map(|_| ())).map_err(|e| e.to_string())?;
        Ok((new, shapes))
    }

    pub(crate) fn set_all(&mut self, (pieces, shapes): (Pieces, Vec<Arc<Shape>>)) {
        self.cancel();
        self.selected = None;
        shapes.iter().for_each(|s| self.know(s));
        (self.pieces, self.shapes) = (pieces, shapes);
        self.commit();
    }

    pub fn release(&mut self) {
        if self.drag.take().is_some() {
            self.commit();
        }
    }

    /// Ends a drag without effect.
    pub fn cancel(&mut self) {
        if let Some(d) = self.drag.take() {
            self.put(d.index, d.old);
        }
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Who made a model: what the player wrote, `None` for one that says it itself or needs no author.
    pub fn credit_of(&self, m: &ModelFile) -> Option<String> {
        (m.kind() == Kind::Model && !m.names_author()).then(|| self.credits.get(&m.id).cloned().unwrap_or_default())
    }

    /// No undo step: it changes no piece. `done`: the player has stopped writing.
    pub fn set_credit(&mut self, id: Id, by: String, done: bool) {
        self.credits.insert(id, by);
        self.changed |= done && self.pieces.models.iter().any(|m| m.id == id);
    }

    /// Every finished change goes through here.
    pub fn commit(&mut self) {
        if self.history.record(self.pieces.clone()) {
            self.changed = true;
            self.generation += 1;
        }
    }

    /// Counts the undo steps made so far.
    pub fn steps(&self) -> u64 {
        self.history.recorded()
    }

    pub fn can(&self) -> [bool; 2] {
        [self.history.can_undo(), self.history.can_redo()]
    }

    pub fn undo(&mut self, back: bool) {
        self.cancel();
        self.cut_escape();
        let state = if back { self.history.undo() } else { self.history.redo() };
        let Some(p) = state.cloned() else { return };
        // Numbers of models only grow, so the shapes known so far still fit.
        self.pieces = p;
        self.selected = self.selected.filter(|i| *i < self.pieces.list.len());
        self.changed = true;
        self.generation += 1;
    }

    /// The bytes for the track after a change: `Some(None)` takes them out.
    pub fn take_bytes(&mut self) -> Option<Option<Vec<u8>>> {
        if !std::mem::take(&mut self.changed) || self.locked {
            return None;
        }
        let mut p = self.pieces.clone();
        for m in &mut p.models {
            if let Some(c) = self.credits.get(&m.id) {
                *m = Arc::new(m.credited(c));
            }
        }
        match pack::write(&p) {
            Ok(b) => Some(b),
            Err(why) => {
                self.notice = Some(told(&why));
                None
            }
        }
    }

    pub fn selected_piece(&self) -> Option<Piece> {
        self.pieces.list.get(self.selected?).copied()
    }

    /// Changes the selected piece without an undo step; [`OwnBlocks::commit`] ends the change.
    pub fn set_selected(&mut self, to: Piece) {
        if let Some(i) = self.selected.filter(|_| self.drag.is_none()) {
            self.put(i, to);
        }
    }

    /// `steps` of the set turn; `fine`: single degrees.
    pub fn turn(&mut self, axis: Axis, steps: f32, fine: bool) {
        let a = (steps * if fine { 1.0 } else { self.rules.turn }).to_radians();
        if self.cut_turn(axis, a.to_degrees()) {
            return;
        }
        let turned = |q: Quat| {
            let q = match axis {
                Axis::Turn => Quat::from_rotation_y(a) * q,
                Axis::Tilt => q * Quat::from_rotation_x(a),
                Axis::Roll => q * Quat::from_rotation_z(a),
            };
            q.normalize()
        };
        if self.held.is_some() {
            self.hand.rotation = turned(self.hand.rotation);
        } else if let Some(mut p) = self.selected_piece() {
            p.pose.rotation = turned(p.pose.rotation);
            self.set_selected(p);
            self.commit();
        }
    }

    pub fn raise(&mut self, metres: f32) {
        // Without the dust of adding up.
        if self.cut_raise(metres) {
            return;
        }
        let to = |v: f32| ((v + metres) * 1000.0).round() / 1000.0;
        if self.held.is_some() {
            self.hand.lift = to(self.hand.lift).clamp(-500.0, 500.0);
        } else if let Some(mut p) = self.selected_piece() {
            p.pose.position.y = to(p.pose.position.y);
            self.set_selected(p);
            self.commit();
        }
    }

    pub fn resize(&mut self, factor: f32) {
        if self.cut_resize(factor) {
            return;
        }
        let limits = tmf_track3d::pieces::SCALES;
        let to = |v: f32| (v * factor).clamp(*limits.start(), *limits.end());
        if self.held.is_some() {
            self.hand.scale = to(self.hand.scale);
        } else if let Some(mut p) = self.selected_piece() {
            p.pose.scale = to(p.pose.scale);
            self.set_selected(p);
            self.commit();
        }
    }

    pub fn set_ground(&mut self, g: Ground) {
        if self.held.is_some() {
            self.hand.ground = g;
        } else if let Some(p) = self.selected_piece() {
            self.set_selected(Piece { ground: g, ..p });
            self.commit();
        }
    }

    pub fn delete(&mut self) {
        self.cancel();
        self.cut_escape();
        // The tunnel goes as a whole.
        if self.chosen_tunnel().is_some() {
            if self.chosen_tunnel() == self.selected {
                self.tunnel_close();
            } else {
                self.notice = Some(Text::new(crate::tunneling::PART_OF));
            }
            return;
        }
        if let Some(i) = self.selected.take().filter(|i| *i < self.pieces.list.len()) {
            self.pieces.list.remove(i);
            self.commit();
        }
    }

    pub fn copy(&mut self) {
        if let Some(p) = self.selected_piece() {
            let hand = Hand { rotation: p.pose.rotation, lift: 0.0, scale: p.pose.scale, ground: p.ground };
            self.copied = Some((self.pieces.models[p.model].clone(), hand));
        }
    }

    /// Takes the copied piece into the hand, turned and sized as it was.
    pub fn paste(&mut self) {
        let Some((model, hand)) = self.copied.clone() else { return };
        self.cancel();
        self.cut_escape();
        if self.entry(model.id).is_none()
            && let Ok(ready) = Ready::of(model.clone())
        {
            self.know(&ready.shape);
            self.entries.push(Entry { name: model.name.clone(), path: None, ready });
        }
        self.selected = None;
        self.held = Some(model.id);
        self.hand = hand;
    }

    /// One step back: the drag, the model in the hand, the choice, the folder; `false`: nothing was left.
    pub fn escape(&mut self) -> bool {
        if self.dragging() {
            self.cancel();
            return true;
        }
        let used = self.cut_escape() || self.held.take().is_some() || self.selected.take().is_some();
        if !used && self.listed {
            self.list(false);
            return true;
        }
        used
    }

    /// Something in the hand or chosen, whose height the wheel changes.
    pub fn has_height(&self) -> bool {
        self.held.is_some() || self.selected.is_some() || self.work().is_some() || self.tunnel().is_some_and(|t| t.stage == crate::tunneling::Stage::Edit)
    }

    /// For the script commands: the numbers as the fields have them.
    pub fn hand_angles(&mut self, a: [f32; 3]) {
        self.hand.rotation = from_angles(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_track3d::glb_write::write;
    use tmf_track3d::model::{Model, ModelMaterial, Part};
    use tmf_track3d::pieces::angles;

    /// A box of 4 x 2 x 4 m or of another size.
    fn model(name: &str, [x, y, z]: [f32; 3]) -> Arc<ModelFile> {
        let at = |k: usize| [[0.0, x][k & 1], [0.0, y][k >> 1 & 1], [0.0, z][k >> 2]];
        let quads = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
        let triangles = quads.iter().flat_map(|q: &[u32; 4]| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        let part = Part { positions: (0..8).map(at).collect(), triangles, ..Default::default() };
        let m = Model { materials: vec![ModelMaterial::named("road")], parts: vec![part], ..Default::default() };
        Arc::new(ModelFile::new(name, write(&m).unwrap()).unwrap())
    }

    /// A lawn at y = 1; from x = 100 on it rises to +X at 45 degrees.
    fn ground() -> World {
        let quad = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| [([a, b, c], 0), ([a, c, d], 0)];
        let v = Vec3::new;
        let flat = quad(v(-100.0, 1.0, -100.0), v(-100.0, 1.0, 100.0), v(100.0, 1.0, 100.0), v(100.0, 1.0, -100.0));
        let slope = quad(v(100.0, 1.0, -100.0), v(100.0, 1.0, 100.0), v(200.0, 101.0, 100.0), v(200.0, 101.0, -100.0));
        World::new(flat.into_iter().chain(slope))
    }

    fn down(x: f32, z: f32) -> Option<(Vec3, Vec3)> {
        Some((Vec3::new(x, 500.0, z), Vec3::NEG_Y))
    }

    fn open(all: &[&Arc<ModelFile>]) -> OwnBlocks {
        let mut o = OwnBlocks::begin(true, Ok(None), None).unwrap();
        o.show(true);
        for m in all {
            let ready = Ready::of((*m).clone()).unwrap();
            o.take(News::Found(Box::new(tmf_track3d::pieces::folder::Found { name: m.name.clone(), path: m.name.clone().into(), model: Ok(ready) })));
        }
        o
    }

    fn click(o: &mut OwnBlocks, w: &World, x: f32, z: f32) {
        o.point(down(x, z), w);
        o.press(down(x, z), w);
        o.release();
    }

    #[test]
    fn folders_of_the_player_are_folders_of_the_bar() {
        let edge = [4.0, 5.0, 6.0, 7.0];
        let models: Vec<_> = ["box", "walls/brick", "walls/old/low", "walls/stone"].iter().zip(edge).map(|(n, e)| model(n, [e, 2.0, 4.0])).collect();
        let mut o = open(&models.iter().collect::<Vec<_>>());
        o.cubes.there = false;
        let names = |o: &OwnBlocks| o.bar().into_iter().map(|t| match t {
            OwnTile::Folder(d) => format!("{d}/"),
            OwnTile::Model(i) => o.entries[i].name.clone(),
            OwnTile::Cubes => "cubes".into(),
        }).collect::<Vec<_>>();
        assert_eq!(names(&o), ["walls/", "box"]);
        assert_eq!(o.first_in("walls").unwrap().name, "walls/brick");
        o.enter("walls");
        assert_eq!(names(&o), ["old/", "walls/brick", "walls/stone"]);
        o.enter("old");
        assert_eq!((names(&o), o.tiles()), (vec!["walls/old/low".to_string()], 1));
        assert!(o.leave() && o.inside == "walls/");
        assert!(o.leave() && o.inside.is_empty() && !o.leave());
        o.cubes.there = true;
        assert_eq!(names(&o), ["walls/", "cubes", "box"]);
    }

    #[test]
    fn a_model_follows_the_pointer_and_stays_where_it_is_placed() {
        let (w, m) = (ground(), model("box", [4.0, 2.0, 4.0]));
        let mut o = open(&[&m]);
        assert!(o.held_pose().is_none());
        o.pick(m.id);
        o.point(down(10.3, 20.7), &w);
        assert_eq!(o.held_pose().unwrap().position, Vec3::new(10.3, 1.0, 20.7), "beside every raster");
        click(&mut o, &w, 10.3, 20.7);
        o.raise(0.5);
        o.turn(Axis::Turn, 1.0, false);
        o.resize(2.0);
        o.rules.grid = true;
        click(&mut o, &w, 30.9, 41.0);
        let p = &o.pieces.list;
        assert_eq!((p.len(), o.pieces.models.len()), (2, 1));
        assert_eq!((p[1].pose.position, p[1].pose.scale, angles(p[1].pose.rotation)), (Vec3::new(32.0, 1.5, 40.0), 2.0, [15.0, 0.0, 0.0]));
        // One on the other.
        o.rules.grid = false;
        o.hand = Hand::default();
        click(&mut o, &w, 10.3, 20.0);
        assert_eq!(o.pieces.list[2].pose.position, Vec3::new(10.3, 3.0, 20.0));
        assert_eq!(o.can(), [true, false]);
        o.undo(true);
        o.undo(true);
        assert_eq!(o.pieces.list.len(), 1);
        o.undo(false);
        assert_eq!(o.pieces.list.len(), 2);
    }

    #[test]
    fn another_model_after_an_undo_is_shown_as_itself() {
        let w = ground();
        let all: Vec<_> = ["a", "b", "c"].iter().zip([4.0, 6.0, 2.0]).map(|(n, x)| model(n, [x; 3])).collect();
        let mut o = open(&all.iter().collect::<Vec<_>>());
        for (m, x) in all.iter().zip([0.0, 20.0]) {
            o.pick(m.id);
            click(&mut o, &w, x, 0.0);
        }
        o.undo(true);
        o.pick(all[2].id);
        click(&mut o, &w, 20.0, 0.0);
        let shown = |o: &OwnBlocks| o.pieces.list.iter().map(|p| o.shapes()[p.model].file.name.clone()).collect::<Vec<_>>();
        assert_eq!(shown(&o), ["a", "c"]);
        o.undo(true);
        o.undo(false);
        assert_eq!(shown(&o), ["a", "c"]);
    }

    #[test]
    fn it_leans_with_the_ground_only_when_asked() {
        let (w, m) = (ground(), model("box", [4.0, 2.0, 4.0]));
        let mut o = open(&[&m]);
        o.pick(m.id);
        o.point(down(150.0, 0.0), &w);
        assert_eq!(o.held_pose().unwrap().rotation, Quat::IDENTITY);
        o.rules.align = true;
        let up = o.held_pose().unwrap().rotation * Vec3::Y;
        assert!(up.distance(Vec3::new(-1.0, 1.0, 0.0).normalize()) < 1e-4, "{up}");
        o.hand.lift = 2.0;
        let p = o.held_pose().unwrap().position;
        assert!((p - Vec3::new(150.0, 51.0, 0.0) - up * 2.0).length() < 1e-3, "away from the slope");
        // On the grid it stays on the slope.
        (o.hand.lift, o.rules.grid) = (0.0, true);
        o.point(down(149.0, 1.0), &w);
        assert!(o.held_pose().unwrap().position.distance(Vec3::new(148.0, 49.0, 0.0)) < 1e-3);
    }

    #[test]
    fn select_move_copy_delete_and_back() {
        let (w, m) = (ground(), model("box", [4.0, 2.0, 4.0]));
        let mut o = open(&[&m]);
        o.pick(m.id);
        o.hand.lift = 0.25;
        click(&mut o, &w, 10.0, 10.0);
        o.escape();
        assert!(o.held.is_none() && o.open);
        click(&mut o, &w, 40.0, 40.0);
        assert!(o.selected.is_none(), "beside it");
        // Taken at its edge and not at its middle, it does not jump there.
        o.point(down(11.0, 11.5), &w);
        o.press(down(11.0, 11.5), &w);
        o.point(down(11.0, 11.5), &w);
        assert_eq!(o.pieces.list[0].pose.position, Vec3::new(10.0, 1.25, 10.0));
        o.point(down(31.0, -8.5), &w);
        o.release();
        assert_eq!(o.pieces.list[0].pose.position, Vec3::new(30.0, 1.25, -10.0), "its height over the ground stays");
        o.turn(Axis::Tilt, 2.0, false);
        o.turn(Axis::Turn, 3.0, true);
        o.set_ground(Ground::Scenery);
        let old = o.selected_piece().unwrap();
        assert_eq!(angles(old.pose.rotation), [3.0, 30.0, 0.0]);
        o.copy();
        o.paste();
        click(&mut o, &w, 60.0, 0.0);
        let new = o.pieces.list[1];
        assert_eq!((new.pose.rotation, new.ground, new.model), (old.pose.rotation, Ground::Scenery, 0));
        o.escape();
        click(&mut o, &w, 60.0, 0.0);
        assert_eq!(o.selected, Some(1));
        o.delete();
        assert_eq!((o.pieces.list.len(), o.selected), (1, None));
        o.undo(true);
        assert_eq!(o.pieces.list[1], new);
        o.point(down(60.0, 0.0), &w);
        o.press(down(60.0, 0.0), &w);
        o.point(down(0.0, 0.0), &w);
        o.escape();
        assert_eq!(o.pieces.list[1], new, "a drag that is given up");
    }

    #[test]
    fn the_track_gets_the_bytes_once_and_gives_them_back() {
        let (w, m) = (ground(), model("box", [4.0, 2.0, 4.0]));
        let mut o = open(&[&m, &model("other", [1.0, 1.0, 1.0])]);
        assert!(o.take_bytes().is_none() && !o.unsaved());
        o.pick(m.id);
        click(&mut o, &w, 1.0, 2.0);
        assert!(o.unsaved());
        assert_eq!(o.credit_of(&m), Some(String::new()));
        o.set_credit(m.id, "Ann, CC0".into(), true);
        let bytes = o.take_bytes().unwrap().unwrap();
        assert!(o.take_bytes().is_none());
        let back = OwnBlocks::begin(true, Ok(Some(&bytes)), None).unwrap();
        assert_eq!((&back.pieces.list, back.entries.len(), back.entries[0].name.as_str()), (&o.pieces.list, 1, "box"));
        assert!(!back.unsaved() && !back.open);
        assert_eq!((back.pieces.models[0].credit.as_deref(), back.credit_of(&m).as_deref()), (Some("Ann, CC0"), Some("Ann, CC0")));
        o.undo(true);
        assert_eq!(o.take_bytes(), Some(None));
        // The editors of the original show them and have no tools.
        let mut plain = OwnBlocks::begin(false, Ok(Some(&bytes)), None).unwrap();
        plain.show(true);
        assert!(!plain.open && plain.notice.is_none() && plain.pieces.list.len() == 1);
        assert!(OwnBlocks::begin(false, Ok(None), None).is_none());
        // Unreadable ones are left alone.
        let mut bad = OwnBlocks::begin(true, Ok(Some(b"opentmf-blocks\x09\x00")), None).unwrap();
        bad.show(true);
        assert!(bad.locked && !bad.open && bad.notice.is_some());
        bad.changed = true;
        assert!(bad.take_bytes().is_none());
    }

    #[test]
    fn a_file_that_goes_leaves_the_pieces_that_stand() {
        let (w, a, b) = (ground(), model("a", [4.0, 2.0, 4.0]), model("b", [2.0, 2.0, 4.0]));
        let mut o = open(&[&a, &b]);
        o.pick(a.id);
        click(&mut o, &w, 0.0, 0.0);
        o.take(News::Gone("a".into()));
        o.take(News::Gone("b".into()));
        assert_eq!(o.entries.iter().map(|e| (e.name.as_str(), e.path.is_some())).collect::<Vec<_>>(), [("a", false)]);
        assert_eq!((o.pieces.list.len(), o.held), (1, Some(a.id)));
        let why = Refusal::with(tmf_track3d::pieces::NOT_READABLE, "x");
        for _ in 0..2 {
            o.take(News::Found(Box::new(tmf_track3d::pieces::folder::Found { name: "c".into(), path: "c".into(), model: Err(why.clone()) })));
        }
        assert_eq!(o.bad.len(), 1, "told once");
    }

    #[test]
    fn what_does_not_fit_is_told_and_not_placed() {
        let (w, m) = (ground(), model("box", [4.0, 2.0, 4.0]));
        let mut o = open(&[&m]);
        o.pick(m.id);
        click(&mut o, &w, 0.0, 0.0);
        o.pieces.list = vec![o.pieces.list[0]; tmf_track3d::pieces::MAX_PIECES];
        click(&mut o, &w, 0.0, 0.0);
        assert!(o.notice.is_some());
        assert_eq!(o.pieces.list.len(), tmf_track3d::pieces::MAX_PIECES);
    }
}
