use std::fmt::Write;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use glam::Vec3;
use serde_json::{Value, json};
use tmf_editor::catalog::{BlockCatalog, BlockInfo};
use tmf_editor::challenge::{Block, Dir};
use tmf_editor::map::{Convention, ground_flag, placed_units, world_side};
use tmf_physics::ForeverSimulation;
use tmf_scene::Mode;

use crate::game::{Clock, Game};
use crate::recipe::{self, Built, Recipe};
use crate::{help, own, proof};

pub const INSTRUCTIONS: &str = "Builds tracks for TrackMania Nations/United Forever (Stadium). Way of working: recipe_help for the \
text formats, search_blocks for the pieces, check_track while writing, build_track to save, drive_track to see that it can be driven, \
view_track to look at it, prove_track at the end: falls, ways around the track, medals. What the track looks like and how it drives \
is up to you.";

const END: &str = ".Challenge.Gbx";
const MAX_TRACK: u64 = 16 * 1024 * 1024;
const LISTED: usize = 40;
const MAX_CHEATS: usize = 24;
/// The longest a single drive may take, and all those of a proof together.
const DRIVE: Duration = Duration::from_secs(300);
const PROOF: Duration = Duration::from_secs(1200);

pub fn list() -> Value {
    let recipe = json!({"type": "string", "description": "the recipe text, see recipe_help"});
    let file = json!({"type": "string", "description": "name of the track in the work folder, without folder and ending"});
    let plan = json!({"type": "string", "description": "the plan text, see recipe_help plan"});
    let cars = json!({"type": "integer", "minimum": 1, "maximum": 4, "description": "default: as the plan (`car 1`, `car 2`) or `players` of the recipe say"});
    let reach = json!({"type": "integer", "minimum": 0, "maximum": 1000, "description": "how far a portal shot goes in metres; default: as `reach` of the recipe says, else as far as one sees"});
    let camera = json!({"type": "string", "enum": ["behind", "close", "inside"], "description": "a race camera of the car, in place of eye and target"});
    let car = json!({"type": "integer", "minimum": 1, "maximum": 4, "description": "whose camera, default 1"});
    let fov = json!({"type": "number", "description": "vertical angle of a free camera in degrees, 10 to 120, default 60"});
    let width = json!({"type": "integer", "minimum": 160, "maximum": 1920, "description": "default 960"});
    let height = json!({"type": "integer", "minimum": 90, "maximum": 1080, "description": "default 540"});
    let point = |what: &str| json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": what});
    json!([
        {"name": "recipe_help", "description": "The formats of track recipes and driving plans, the grid and the directions, by topic: recipe (default), objects (portals, gates, lifts, plates, cubes ...), own (own .glb models, freely turned blocks, openings, tunnels), plan (driving, falls, cheats).",
         "inputSchema": {"type": "object", "properties": {"topic": {"type": "string", "enum": help::TOPICS}}}},
        {"name": "search_blocks", "description": "Blocks of the Stadium: name, size in cells, variants, waypoint, open sides (connections). Every word of the query has to occur in the name or the editor folder.",
         "inputSchema": {"type": "object", "properties": {
            "query": {"type": "string", "description": "e.g. `road curve`; empty: all"},
            "waypoint": {"type": "string", "enum": ["start", "finish", "checkpoint", "startfinish"]},
            "direction": {"type": "string", "enum": ["N", "E", "S", "W"], "description": "the direction for which the open sides are given; default N"},
            "limit": {"type": "integer", "minimum": 1, "maximum": 200, "description": "default 30"},
            "offset": {"type": "integer", "minimum": 0}}}},
        {"name": "check_track", "description": "Checks a recipe without saving: mistakes with their line, unknown blocks, overlaps, start, finish, checkpoints, open ends, and whether the original game can load it.",
         "inputSchema": {"type": "object", "properties": {"recipe": recipe}, "required": ["recipe"]}},
        {"name": "build_track", "description": "Checks a recipe and saves it as <file>.Challenge.Gbx in the work folder, the recipe beside it as <file>.track. Replaces what was built under that name before, no other track.",
         "inputSchema": {"type": "object", "properties": {"recipe": recipe, "file": file}, "required": ["recipe", "file"]}},
        {"name": "drive_track", "description": "Drives a built track by a plan in the game itself: original physics, portals, gates, lifts, plates, cubes, towers, gravity, own blocks; one car or two at once. Tells the time at the finish, or where and why it went wrong, and shows what is to be seen at any time of the drive.",
         "inputSchema": {"type": "object", "properties": {"file": file, "plan": plan, "cars": cars, "reach": reach,
            "trace": {"type": "number", "description": "seconds between two lines of the course of the drive; default 1, 0: none"},
            "pictures": {"type": "array", "maxItems": 8, "description": "pictures at times of the drive, by a race camera or a free one", "items": {"type": "object", "properties": {
                "at": {"description": "race time in seconds, or `end`: where the drive ends or fails; without it before the start"},
                "camera": camera, "car": car, "eye": point("place of a free camera, metres [x, y, z]"), "target": point("where it looks to, metres"), "fov": fov}}},
            "width": width, "height": height}, "required": ["file", "plan"]}},
        {"name": "view_track", "description": "A picture (PNG) of a built track as the game draws it, with portals' surfaces, gates, lifts, plates, cubes, own blocks and the cars at the start: from any place (`eye`, `target`) or by a race camera. The light is neutral, without computed shadows of the ground (lightmap).",
         "inputSchema": {"type": "object", "properties": {"file": file, "eye": point("place of the camera, metres [x, y, z]"), "target": point("where it looks to, metres"), "fov": fov,
            "camera": camera, "car": car, "gates": {"type": "number", "minimum": 0, "maximum": 1, "description": "how far all gates and lifts are open: 0 shut, 0.5 half, 1 open; without it as at the start"},
            "style": {"type": "string", "enum": ["game", "shapes"], "description": "default game; shapes: only what a car can hit, coloured by surface, fast and without a graphics card"},
            "width": width, "height": height}, "required": ["file"]}},
        {"name": "prove_track", "description": "Whether a track is fit for others: the plan gets to the finish, every fall leads back to the track, the ways around its idea fail, the medals can be reached by people, the editor changes nothing. PROVEN saves the plans and the recorded run beside the track.",
         "inputSchema": {"type": "object", "properties": {"file": file, "plan": plan, "cars": cars, "reach": reach,
            "falls": {"type": "string", "description": "a plan that falls after the start and after every checkpoint and still finishes, see recipe_help plan"},
            "cheats": {"type": "string", "description": "ways around the idea of the track that have to fail, an empty line between them, see recipe_help plan"},
            "medals": {"type": "string", "enum": ["check", "set"], "description": "set: writes fitting medals into the track and its recipe if they do not fit and all else is proven; default check"}}, "required": ["file", "plan"]}}
    ])
}

pub struct Server {
    folder: PathBuf,
    packs: Option<PathBuf>,
    catalog: Option<BlockCatalog>,
    game: Game,
}

type Answer = Result<Value, String>;

/// First argument of this program when it only tries whether the physics loads a track (`--packs`, `--client`: the track).
pub const LOADS: &str = "loads";
/// Before the words with which the physics refuses.
const REFUSED: &str = "refused: ";

pub fn loads_here(packs: Option<PathBuf>, track: Option<PathBuf>) -> i32 {
    let (Some(packs), Some(track)) = (packs, track) else { return 2 };
    match ForeverSimulation::open(&packs, &track, Mode::Live) {
        Ok(_) => 0,
        Err(e) => {
            println!("{REFUSED}{}", e.to_string().replace(['\r', '\n'], " "));
            1
        }
    }
}

/// The physics is not written in Rust: a track that ends it must not end the server.
fn loads(packs: &Path, track: &Path) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let done = Command::new(program).arg(LOADS).arg("--packs").arg(packs).arg("--client").arg(track).stdin(Stdio::null()).stderr(Stdio::null()).output();
    let done = done.map_err(|e| format!("the physics does not start: {e}"))?;
    if done.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&done.stdout);
    Err(said.lines().find_map(|l| l.strip_prefix(REFUSED)).unwrap_or("it ends on this track").to_string())
}

fn text(t: String) -> Answer {
    Ok(json!([{"type": "text", "text": t}]))
}

fn string<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    let s = args.get(key).and_then(Value::as_str).ok_or_else(|| format!("`{key}` is missing"))?;
    if s.len() > recipe::MAX_BYTES { Err(format!("`{key}` has at most {} bytes", recipe::MAX_BYTES)) } else { Ok(s) }
}

fn point(args: &Value, key: &str) -> Result<Vec3, String> {
    let list = args.get(key).and_then(Value::as_array).filter(|a| a.len() == 3);
    let v: Option<Vec<f32>> = list.and_then(|a| a.iter().map(|v| v.as_f64().map(|v| v as f32).filter(|v| v.abs() < 1.0e5)).collect());
    v.map(|v| Vec3::from_slice(&v)).ok_or_else(|| format!("`{key}` has to be three numbers in metres"))
}

impl Server {
    pub fn new(folder: PathBuf, packs: Option<PathBuf>, client: Option<PathBuf>) -> Server {
        let game = Game::new(client, &std::path::absolute(&folder).unwrap_or_else(|_| folder.clone()));
        Server { folder, packs, catalog: None, game }
    }

    pub fn call(&mut self, name: &str, args: &Value) -> Answer {
        match name {
            "recipe_help" => {
                let topic = args.get("topic").and_then(Value::as_str).unwrap_or("recipe");
                text(help::of(topic).ok_or_else(|| format!("the topics are {}", help::TOPICS.join(", ")))?.into())
            }
            "search_blocks" => self.search(args),
            "check_track" => {
                let built = self.make(string(args, "recipe")?)?;
                text(report(&built, None))
            }
            "build_track" => self.build(args),
            "drive_track" => self.drive(args),
            "view_track" => self.view(args),
            "prove_track" => self.prove(args),
            _ => Err("there is no such tool".into()),
        }
    }

    fn packs(&self) -> Result<PathBuf, String> {
        tmf_paths::find_packs(self.packs.as_deref()).ok_or_else(|| "the game data is not found; start the server with --packs <folder>".into())
    }

    fn catalog(&mut self) -> Result<&BlockCatalog, String> {
        if self.catalog.is_none() {
            let set = tmf_pak::PackSet::open(&self.packs()?).map_err(|e| format!("game data: {e}"))?;
            self.catalog = Some(BlockCatalog::load(&set, Some("Stadium")).map_err(|e| format!("block catalog: {e}"))?);
        }
        self.catalog.as_ref().ok_or_else(|| "no block catalog".into())
    }

    /// A place in the work folder. Only plain names: no folders, no drives, no streams, no links.
    fn place(&self, args: &Value, end: &str) -> Result<PathBuf, String> {
        let name = string(args, "file")?;
        let name = name.strip_suffix(END).unwrap_or(name);
        let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'));
        if name.is_empty() || name.len() > 80 || !plain || name.trim() != name {
            return Err("`file` is a plain name of letters, digits, spaces, - and _, at most 80".into());
        }
        let upper = name.to_ascii_uppercase();
        let device = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str()) || upper.len() == 4 && (upper.starts_with("COM") || upper.starts_with("LPT"));
        if device {
            return Err("this name belongs to the system".into());
        }
        let path = self.folder.join(format!("{name}{end}"));
        if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
            return Err(format!("{name}{end} is no plain file"));
        }
        Ok(path)
    }

    fn existing(&self, args: &Value) -> Result<PathBuf, String> {
        let path = self.place(args, END)?;
        match std::fs::metadata(&path) {
            Ok(m) if m.len() <= MAX_TRACK => Ok(path),
            Ok(_) => Err("the track file is too large".into()),
            Err(_) => Err("there is no such track in the work folder; build_track first".into()),
        }
    }

    fn make(&mut self, recipe: &str) -> Result<Built, String> {
        let (r, errors) = Recipe::parse(recipe);
        let (packs, folder) = (self.packs()?, self.folder.clone());
        let mut built = r.build(self.catalog()?, &packs, &|name| model(&folder, name));
        if !errors.is_empty() {
            built.file = None;
            built.errors.splice(0..0, errors);
        }
        Ok(built)
    }

    fn build(&mut self, args: &Value) -> Answer {
        let (path, source) = (self.place(args, END)?, self.place(args, ".track")?);
        if path.exists() && !source.exists() {
            return Err("a track of that name is there that was not built here; take another `file`".into());
        }
        let recipe = string(args, "recipe")?;
        let built = self.make(recipe)?;
        let Some(bytes) = &built.file else { return Err(report(&built, None)) };
        write(&path, bytes)?;
        write(&source, recipe.as_bytes())?;
        let mut out = report(&built, path.file_name().and_then(|n| n.to_str()));
        match loads(&self.packs()?, &path) {
            Ok(()) => out += "the physics loads it\n",
            Err(e) => {
                let _ = writeln!(out, "BUT the physics cannot load it, so it cannot be driven: {e}");
            }
        }
        text(out)
    }

    fn search(&mut self, args: &Value) -> Answer {
        let words: Vec<String> = args.get("query").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase().split_whitespace().take(8).map(String::from).collect();
        let waypoint = args.get("waypoint").and_then(Value::as_str);
        let dir = args.get("direction").and_then(Value::as_str).filter(|d| d.len() == 1).and_then(|d| "NESW".find(d)).unwrap_or(0);
        let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(30).clamp(1, 200) as usize;
        let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0).min(100_000) as usize;
        let found: Vec<&BlockInfo> = self
            .catalog()?
            .blocks
            .values()
            .filter(|b| !b.is_clip() && !b.is_terrain())
            .filter(|b| {
                let all = format!("{} {}", b.name, b.folder).to_ascii_lowercase();
                words.iter().all(|w| all.contains(w)) && waypoint.is_none_or(|w| format!("{:?}", b.waypoint).eq_ignore_ascii_case(w))
            })
            .collect();
        let mut out = format!("{} blocks found, shown from {offset}. Open sides are given for direction {}: [cell from the lowest corner] side.\n", found.len(), ["N", "E", "S", "W"][dir]);
        for b in found.iter().skip(offset).take(limit) {
            let _ = writeln!(out, "{}", line_of(b, Dir::from_u8(dir as u8)));
        }
        text(out)
    }

    /// The recipe a track was built from, for what the track file does not say.
    fn recipe_of(&self, args: &Value) -> Option<(PathBuf, String)> {
        let path = self.place(args, ".track").ok()?;
        let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= recipe::MAX_BYTES as u64);
        let text = small.then(|| std::fs::read_to_string(&path).ok()).flatten()?;
        Some((path, text))
    }

    /// How far portal shots go and how many cars drive: as asked for, else as the recipe says.
    fn rules(&self, args: &Value) -> (u64, Option<usize>) {
        let recipe = self.recipe_of(args).map(|r| Recipe::parse(&r.1).0);
        let reach = args.get("reach").and_then(Value::as_u64).unwrap_or_else(|| recipe.as_ref().map_or(0, |r| u64::from(r.reach))).min(1000);
        let cars = args.get("cars").and_then(Value::as_u64).map(|n| n.min(99) as usize);
        (reach, cars.or_else(|| recipe.and_then(|r| r.players)))
    }

    fn ask(&mut self, track: &Path, plan: &str, (reach, cars): (u64, Option<usize>), more: Value, limit: Duration) -> Result<Value, String> {
        let mut request = json!({"track": std::path::absolute(track).map_err(|e| e.to_string())?, "packs": self.packs()?, "plan": plan, "reach": reach});
        if let (Some(r), Some(more)) = (request.as_object_mut(), more.as_object()) {
            r.extend(more.clone());
            if let Some(n) = cars {
                r.insert("cars".into(), json!(n));
            }
        }
        self.game.ask(&request, limit)
    }

    fn drive(&mut self, args: &Value) -> Answer {
        let path = self.existing(args)?;
        let plan = string(args, "plan")?;
        if plan.trim().is_empty() {
            return Err("the plan is empty; view_track makes pictures without a drive".into());
        }
        let every = (args.get("trace").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.0, 60.0) * 100.0) as u64;
        let pictures = args.get("pictures").cloned().unwrap_or_else(|| json!([]));
        let more = json!({"every": every, "pictures": pictures, "size": size(args)});
        let done = self.ask(&path, plan, self.rules(args), more, DRIVE)?;
        let (_, headline) = result(&done);
        let mut out = vec![json!({"type": "text", "text": format!("{headline}\n{}", course(&done))})];
        out.extend(images(&done));
        Ok(Value::Array(out))
    }

    fn view(&mut self, args: &Value) -> Answer {
        let path = self.existing(args)?;
        if args.get("style").and_then(Value::as_str) == Some("shapes") {
            return self.shapes(&path, args);
        }
        let mut picture = json!({});
        for (from, to) in [("eye", "eye"), ("target", "target"), ("fov", "fov"), ("camera", "camera"), ("car", "car"), ("gates", "open")] {
            if let Some(v) = args.get(from) {
                picture[to] = v.clone();
            }
        }
        let done = self.ask(&path, "", self.rules(args), json!({"pictures": [picture], "size": size(args)}), DRIVE)?;
        Ok(Value::Array(images(&done)))
    }

    fn shapes(&mut self, path: &Path, args: &Value) -> Answer {
        let (mut eye, target) = (point(args, "eye")?, point(args, "target")?);
        if eye.distance(target) < 0.01 {
            return Err("`eye` and `target` are the same place".into());
        }
        // Straight up or down has no upper edge of the picture; a trace beside it has.
        if (target - eye).normalize().y.abs() > 0.99999 {
            eye.z -= eye.distance(target) * 0.005;
        }
        let fov = args.get("fov").and_then(Value::as_f64).unwrap_or(60.0).clamp(10.0, 120.0) as f32;
        loads(&self.packs()?, path).map_err(|e| format!("the physics cannot load the track: {e}"))?;
        let sim = ForeverSimulation::open(&self.packs()?, path, Mode::Live).map_err(|e| format!("the physics cannot load the track: {e}"))?;
        let triangles = sim.collision_triangles().map_err(|e| e.to_string())?;
        let [w, h] = size(args);
        let rgb = crate::view::draw(triangles.iter().map(|t| (t.corners, t.surface)), eye, target, fov.to_radians(), w, h);
        let mut png = std::io::Cursor::new(Vec::new());
        image::write_buffer_with_format(&mut png, &rgb, w, h, image::ExtendedColorType::Rgb8, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok(json!([
            {"type": "image", "data": base64(png.get_ref()), "mimeType": "image/png"},
            {"type": "text", "text": format!("seen from {eye} to {target}")}
        ]))
    }

    fn prove(&mut self, args: &Value) -> Answer {
        let path = self.existing(args)?;
        let plan = string(args, "plan")?;
        let [falls, cheats] = ["falls", "cheats"].map(|k| args.get(k).map(|_| string(args, k)));
        let (falls, cheats) = (falls.transpose()?, cheats.transpose()?);
        let ways = proof::cheats(cheats.unwrap_or(""));
        if ways.len() > MAX_CHEATS {
            return Err(format!("at most {MAX_CHEATS} cheats at once"));
        }
        let set = match args.get("medals").and_then(Value::as_str) {
            None | Some("check") => false,
            Some("set") => true,
            Some(_) => return Err("`medals` is check or set".into()),
        };
        let file = std::fs::read(&path).map_err(|e| e.to_string())?;
        let (rules, clock) = (self.rules(args), Clock::of(PROOF));
        let (mut out, mut open) = (String::new(), Vec::new());
        let quiet = || json!({"every": 0});

        let done = self.ask(&path, plan, rules, quiet(), clock.left().min(DRIVE))?;
        let (ms, headline) = result(&done);
        let _ = writeln!(out, "DRIVE: {headline}");
        let runs: Vec<String> = cars(&done).iter().map(|c| c["run"].as_str().unwrap_or("").to_string()).collect();
        if ms.is_none() {
            open.push("the plan does not get to the finish");
        }

        match falls {
            None => {
                out += "FALLS: not looked at, there is no plan `falls`\n";
                open.push("no falls were driven");
            }
            Some(falls) => {
                let done = self.ask(&path, falls, rules, quiet(), clock.left().min(DRIVE))?;
                let (ms, headline) = result(&done);
                let count: u64 = cars(&done).iter().filter_map(|c| c["falls"].as_u64()).sum();
                let needed = cars(&done).first().and_then(|c| c["checkpoints_total"].as_u64()).unwrap_or(0) + 1;
                let _ = writeln!(out, "FALLS: {count} falls, {needed} are needed (after the start and after every checkpoint). {headline}");
                if ms.is_none() || count < needed {
                    open.push("not every fall is proven to lead back to the track");
                }
            }
        }

        if ways.is_empty() {
            out += "CHEATS: not looked at, there is no plan `cheats`\n";
            open.push("no ways around the track were tried");
        }
        for (i, way) in ways.iter().enumerate() {
            let done = self.ask(&path, way, rules, quiet(), clock.left().min(DRIVE));
            let verdict = done.and_then(|d| cheat(way, &d));
            let _ = match &verdict {
                Ok(how) => writeln!(out, "CHEAT {}: does not work, as wanted: {how}", i + 1),
                Err(e) => writeln!(out, "CHEAT {}: {e}", i + 1),
            };
            if verdict.is_err() && !open.contains(&"a way around the track works or was not tried rightly") {
                open.push("a way around the track works or was not tried rightly");
            }
        }

        let cat = self.catalog()?;
        match proof::editor_keeps(&file, cat) {
            Ok(n) => {
                let _ = writeln!(out, "EDITOR: opening and saving changes nothing, {n} blocks");
            }
            Err(e) => {
                let _ = writeln!(out, "EDITOR: {e}");
                open.push("the editor changes the track");
            }
        }

        if let Some(ms) = ms {
            let is = proof::medals_of(&file)?;
            let wrong = proof::wrong_medals(is, ms);
            if wrong.is_empty() {
                let _ = writeln!(out, "MEDALS: {is:?} (bronze, silver, gold, author) fit the driven time {ms}");
            } else if set && open.is_empty() {
                let new = proof::medals(ms);
                self.set_medals(args, &path, &file, new)?;
                let _ = writeln!(out, "MEDALS: set to {new:?} (bronze, silver, gold, author) from the driven time {ms}, in the track and in its recipe");
            } else {
                let _ = writeln!(out, "MEDALS: {}. Fitting: {:?} (bronze, silver, gold, author); {}", wrong.join("; "), proof::medals(ms), if set { "they are set when all else is proven" } else { "`medals`: `set` writes them" });
                open.push("the medals do not fit");
            }
        }

        if open.is_empty() {
            let mut saved = vec![(".plan".to_string(), plan), (".falls".into(), falls.unwrap_or("")), (".cheats".into(), cheats.unwrap_or(""))];
            let several = runs.len() > 1;
            saved.extend(runs.iter().enumerate().map(|(k, r)| (if several { format!(".{}.run", k + 1) } else { ".run".into() }, r.as_str())));
            for (end, text) in &saved {
                write(&self.place(args, end)?, text.as_bytes())?;
            }
            out = format!("PROVEN\n{out}saved beside the track: {}\n", saved.iter().map(|s| s.0.as_str()).collect::<Vec<_>>().join(" "));
        } else {
            out = format!("NOT PROVEN: {}\n{out}", open.join("; "));
        }
        text(out)
    }

    /// Builds the track again from its recipe with other medals. Nothing is written if it would become another track.
    fn set_medals(&mut self, args: &Value, path: &Path, file: &[u8], medals: proof::Medals) -> Result<(), String> {
        let (source, recipe) = self.recipe_of(args).ok_or("the medals cannot be set: the recipe (.track) of this track is not in the work folder")?;
        let recipe = proof::with_medals(&recipe, medals, &proof::uid_of(file)?);
        let built = self.make(&recipe)?;
        let new = built.file.ok_or_else(|| format!("the medals cannot be set, the recipe no longer builds: {}", built.errors.join("; ")))?;
        if !proof::same_track(file, &new)? {
            return Err("the medals cannot be set: the recipe in the work folder gives another track than the one that was driven; build_track first".into());
        }
        write(path, &new)?;
        write(&source, recipe.as_bytes())
    }
}

fn size(args: &Value) -> [u32; 2] {
    let side = |key: &str, usual: u64, least: u64, most: u64| args.get(key).and_then(Value::as_u64).unwrap_or(usual).clamp(least, most) as u32;
    [side("width", 960, 160, 1920), side("height", 540, 90, 1080)]
}

fn cars(done: &Value) -> &[Value] {
    done.get("cars").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// The time of the last one if all are at the finish, and in words what came of the drive.
fn result(done: &Value) -> (Option<i32>, String) {
    let cars = cars(done);
    let times: Vec<Option<i64>> = cars.iter().map(|c| c["finish_ms"].as_i64()).collect();
    if let (false, Some(all)) = (times.is_empty(), times.iter().copied().collect::<Option<Vec<_>>>()) {
        let last = all.iter().max().copied().unwrap_or(0);
        let each = if all.len() > 1 { format!(" (each car: {all:?})") } else { String::new() };
        return (i32::try_from(last).ok(), format!("FINISHED in {last} ms{each}"));
    }
    let whose = |k: usize| if cars.len() > 1 { format!("car {}: ", k + 1) } else { String::new() };
    let failed: Vec<String> = cars.iter().enumerate().filter_map(|(k, c)| Some(format!("FAILED at {}{}", whose(k), c["failed"].as_str()?))).collect();
    let words = if !failed.is_empty() {
        failed.join("\n")
    } else if done["timeout"] == true {
        "NOT FINISHED: the longest drive is over, 10 minutes".into()
    } else {
        "NOT FINISHED: the plan ends before the finish".into()
    };
    (None, words)
}

/// `Ok`: how far this way around the track got. `Err`: it works, or it does not show anything.
fn cheat(way: &str, done: &Value) -> Result<String, String> {
    let tries = way.lines().any(|l| l.split('#').next().unwrap_or("").trim() == "try");
    let (mut out, words) = (Vec::new(), result(done).1);
    for (k, c) in cars(done).iter().enumerate() {
        let before = match c["tried"].as_u64() {
            Some(n) => n,
            None if tries => return Err(format!("it does not even get to its `try`: {words}")),
            None => 0,
        };
        let now = c["checkpoints"].as_u64().unwrap_or(0);
        if let Some(ms) = c["finish_ms"].as_u64() {
            return Err(format!("IT WORKS: car {} is at the finish after {ms} ms", k + 1));
        }
        if now > before {
            return Err(format!("IT WORKS: car {} gets from checkpoint {before} to {now}", k + 1));
        }
        out.push(format!("car {} stays at checkpoint {before}", k + 1));
    }
    Ok(format!("{}. {}", out.join(", "), words.replace('\n', " ")))
}

/// The course of a drive.
fn course(done: &Value) -> String {
    let mut out = String::new();
    let cars = cars(done);
    for (k, c) in cars.iter().enumerate() {
        if cars.len() > 1 {
            let _ = writeln!(out, "CAR {}", k + 1);
        }
        let _ = writeln!(out, "{}", c["trace"].as_str().unwrap_or(""));
        let _ = writeln!(out, "checkpoints {} of {}, {} respawns", c["checkpoints"], c["checkpoints_total"], c["respawns"]);
    }
    let log: Vec<&str> = done["log"].as_array().map_or(Vec::new(), |l| l.iter().filter_map(Value::as_str).collect());
    if !log.is_empty() {
        let _ = writeln!(out, "WHAT THE TRACK DID (seconds since the plan began)\n{}", log.join("\n"));
    }
    out
}

/// The pictures as an agent sees them, each with its words.
fn images(done: &Value) -> Vec<Value> {
    let all = done["pictures"].as_array().map_or(&[][..], Vec::as_slice);
    let several = all.len() > 1;
    all.iter().enumerate().flat_map(|(i, p)| {
        let words = format!("{}{}", if several { format!("picture {}: ", i + 1) } else { String::new() }, p["text"].as_str().unwrap_or(""));
        let png = p["png"].as_str().map(|d| json!({"type": "image", "data": d, "mimeType": "image/png"}));
        png.into_iter().chain([json!({"type": "text", "text": words})])
    }).collect()
}

/// A model of the work folder. The recipe has checked the name already; here once more, whoever asks.
fn model(folder: &Path, name: &str) -> Result<Vec<u8>, String> {
    if !own::is_file_name(name) {
        return Err("this is no name of a model".into());
    }
    let path = folder.join(format!("{name}.glb"));
    let most = tmf_track3d::pieces::MAX_MODEL_BYTES as u64;
    match std::fs::symlink_metadata(&path) {
        Ok(m) if !m.is_file() => Err(format!("{name}.glb is no plain file")),
        Ok(m) if m.len() > most => Err(format!("{name}.glb is larger than {} MB", most >> 20)),
        Ok(_) => {
            let mut bytes = Vec::new();
            let read = std::fs::File::open(&path).and_then(|f| f.take(most + 1).read_to_end(&mut bytes));
            read.map(|_| bytes).map_err(|e| format!("{name}.glb: {e}"))
        }
        Err(_) => Err(format!("there is no {name}.glb in the work folder")),
    }
}

/// First beside it, then in its place: a file is whole or the old one.
fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let beside = path.with_extension(format!("tmp{}", std::process::id()));
    let done = std::fs::OpenOptions::new().write(true).create_new(true).open(&beside).and_then(|mut f| f.write_all(bytes)).and_then(|()| std::fs::rename(&beside, path));
    done.map_err(|e| {
        let _ = std::fs::remove_file(&beside);
        format!("cannot be saved: {e}")
    })
}

fn line_of(b: &BlockInfo, dir: Dir) -> String {
    let size = |ground: bool| b.size(ground).map(|v| v.to_string()).join("x");
    let mut out = format!("{} [{}]", b.name, b.folder.trim_end_matches('/'));
    if b.has_ground() {
        let _ = write!(out, " ground {}", size(true));
    }
    if b.has_air() {
        let _ = write!(out, " air {}", size(false));
    }
    if b.waypoint != tmf_editor::WaypointType::None {
        let _ = write!(out, " waypoint {:?}", b.waypoint);
    }
    let side = |i: usize| match world_side(i, dir, Convention::GAME) {
        (0, 1) => "+z",
        (0, _) => "-z",
        (1, _) => "+x",
        _ => "-x",
    };
    let stone = Block::new(&b.name, [0; 3], dir, ground_flag(b.has_ground()));
    let sides: Vec<String> = placed_units(b, &stone, Convention::GAME)
        .iter()
        .flat_map(|u| u.unit.clips.iter().enumerate().filter_map(|(i, c)| Some(format!("{:?} {} {}", u.cell, side(i), c.as_ref()?))).collect::<Vec<_>>())
        .collect();
    let more = sides.len().saturating_sub(12);
    let _ = write!(out, " connects: {}", if sides.is_empty() { "-".into() } else { sides[..sides.len() - more].join("; ") });
    if more > 0 {
        let _ = write!(out, "; {more} more");
    }
    out
}

fn report(b: &Built, saved: Option<&str>) -> String {
    let mut out = match (saved, b.errors.is_empty()) {
        (Some(f), _) => format!("SAVED as {f}\n"),
        (None, true) => "OK, it can be built\n".into(),
        (None, false) => format!("{} MISTAKES, nothing saved\n", b.errors.len()),
    };
    let _ = writeln!(out, "`{}`, {} blocks, {} checkpoints, uid {}", b.name, b.blocks, b.checkpoints, b.uid);
    let _ = match b.only_opentmf.as_slice() {
        [] => writeln!(out, "runs in: the original game and OpenTMF (nothing of OpenTMF's own is in it)"),
        why => writeln!(out, "runs in: OpenTMF only, because {}", why.join("; ")),
    };
    for (title, list) in [("mistakes", &b.errors), ("own blocks", &b.notes), ("warnings", &b.warnings), ("open ends (allowed; a jump or a border also counts)", &b.open_ends)] {
        if !list.is_empty() {
            let _ = writeln!(out, "{title}:");
            list.iter().take(LISTED).for_each(|e| {
                let _ = writeln!(out, "  {e}");
            });
            if list.len() > LISTED {
                let _ = writeln!(out, "  and {} more", list.len() - LISTED);
            }
        }
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tmf-map-mcp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names_stay_in_the_work_folder() {
        let d = folder("names");
        let s = Server::new(d.clone(), None, None);
        let place = |name: &str| s.place(&json!({"file": name}), END);
        assert_eq!(place("My track-1_b").unwrap(), d.join("My track-1_b.Challenge.Gbx"));
        for bad in ["", " a", "a ", "..", "../a", "a/b", "a\\b", "C:a", "C:/a", "a.b", "a:b", "nul", "Com1", "\u{e4}", "a\0", &"a".repeat(81)] {
            assert!(place(bad).is_err(), "{bad:?}");
        }
        std::fs::create_dir(d.join("dir.Challenge.Gbx")).unwrap();
        assert!(place("dir").is_err(), "a folder of that name");
        for bad in ["", "..", "../a", "a/b", "a b", "a.glb", "C:a"] {
            assert!(model(&d, bad).is_err(), "{bad:?}");
        }
        std::fs::create_dir(d.join("dir.glb")).unwrap();
        assert!(model(&d, "dir").is_err() && model(&d, "none").is_err());
        std::fs::write(d.join("a.glb"), b"abc").unwrap();
        assert_eq!(model(&d, "a").unwrap(), b"abc");
        std::fs::File::create(d.join("big.glb")).unwrap().set_len(tmf_track3d::pieces::MAX_MODEL_BYTES as u64 + 1).unwrap();
        assert!(model(&d, "big").unwrap_err().contains("larger"));
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Out of the folder by a link, where the system lets the test make one.
    #[test]
    fn links_are_not_followed() {
        let (d, other) = (folder("links"), folder("other"));
        std::fs::write(other.join("secret.glb"), b"abc").unwrap();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(other.join("secret.glb"), d.join("a.glb")).is_ok() && std::os::windows::fs::symlink_file(other.join("x"), d.join("a.Challenge.Gbx")).is_ok();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(other.join("secret.glb"), d.join("a.glb")).is_ok() && std::os::unix::fs::symlink(other.join("x"), d.join("a.Challenge.Gbx")).is_ok();
        if made {
            assert!(model(&d, "a").unwrap_err().contains("plain file"));
            assert!(Server::new(d.clone(), None, None).place(&json!({"file": "a"}), END).is_err());
        } else {
            println!("this system lets nobody make links here");
        }
        [d, other].iter().for_each(|d| std::fs::remove_dir_all(d).unwrap());
    }

    #[test]
    fn a_track_from_elsewhere_is_not_replaced() {
        let d = folder("foreign");
        let mut s = Server::new(d.clone(), Some(d.clone()), Some(d.join("no-game")));
        let track = d.join("Mine.Challenge.Gbx");
        std::fs::write(&track, b"mine").unwrap();
        let args = json!({"file": "Mine", "recipe": "name Mine"});
        assert!(s.call("build_track", &args).unwrap_err().contains("not built here"));
        std::fs::write(d.join("Mine.track"), b"name Mine").unwrap();
        assert!(!s.call("build_track", &args).unwrap_err().contains("not built here"), "its own are");
        assert_eq!(std::fs::read(&track).unwrap(), b"mine");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn verdicts_on_ways_around_a_track() {
        let car = |tried: Value, checkpoints: u64, finish: Value| json!({"tried": tried, "checkpoints": checkpoints, "finish_ms": finish, "failed": null});
        let of = |cars: Vec<Value>| json!({"cars": cars});
        assert!(cheat("gas 1", &of(vec![car(json!(null), 0, json!(null))])).is_ok());
        assert!(cheat("gas 1", &of(vec![car(json!(null), 1, json!(null))])).unwrap_err().contains("WORKS"));
        assert!(cheat("gas 1\ntry # now\ngas 0", &of(vec![car(json!(null), 0, json!(null))])).unwrap_err().contains("`try`"));
        assert!(cheat("try", &of(vec![car(json!(2), 2, json!(null)), car(json!(1), 1, json!(null))])).is_ok());
        assert!(cheat("try", &of(vec![car(json!(2), 2, json!(null)), car(json!(1), 1, json!(9000))])).unwrap_err().contains("finish"));
    }

    #[test]
    fn a_drive_is_finished_when_all_are() {
        let of = |a: Value, b: Value| result(&json!({"cars": [{"finish_ms": a}, {"finish_ms": b, "failed": "line 3"}]}));
        assert_eq!(of(json!(1000), json!(2000)).0, Some(2000));
        let (ms, words) = of(json!(1000), json!(null));
        assert!(ms.is_none() && words.contains("car 2: line 3"), "{words}");
        assert_eq!(result(&json!({})).0, None);
    }

    #[test]
    fn every_tool_is_listed_with_a_schema_and_known() {
        let d = folder("tools");
        let mut s = Server::new(d.clone(), Some(d.clone()), Some(d.join("no-game")));
        for t in list().as_array().unwrap() {
            assert_eq!(t["inputSchema"]["type"], "object", "{t}");
            let answer = s.call(t["name"].as_str().unwrap(), &json!({}));
            assert!(answer.err().is_none_or(|e| e != "there is no such tool"), "{t}");
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}
