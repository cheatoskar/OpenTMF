//! The server as an agent uses it, with the game behind it. Needs the installed game; builds `tmf-client-mods` itself, so that no
//! older one is asked: `cargo test -p tmf-map-mcp --test whole -- --ignored`.
//! What was said, the tracks and the pictures stay in `target/map-mcp/<test>`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Instant;

use serde_json::{Value, json};
use tmf_track3d::model::{Model, ModelMaterial, Part};

const PROGRAM: &str = env!("CARGO_BIN_EXE_opentmf-map-mcp");

struct Agent {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    folder: PathBuf,
    said: std::fs::File,
    calls: usize,
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn build_the_game() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        let mut args = vec!["build", "-q", "-p", "tmf-client-mods", "--features", "fv"];
        if !cfg!(debug_assertions) {
            args.push("--release");
        }
        let built = Command::new(env!("CARGO")).args(args).current_dir(env!("CARGO_MANIFEST_DIR")).stderr(Stdio::null()).status().unwrap();
        assert!(built.success(), "tmf-client-mods does not build");
    });
}

impl Agent {
    fn new(name: &str) -> Agent {
        build_the_game();
        let folder = Path::new(PROGRAM).ancestors().nth(2).unwrap().join("map-mcp").join(name);
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut child = Command::new(PROGRAM).arg(&folder).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (input, output) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let said = std::fs::File::create(folder.join("protocol.txt")).unwrap();
        let mut a = Agent { child, input, output, folder, said, calls: 0 };
        a.ask("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}));
        a
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        writeln!(self.input, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})).unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"].take()
    }

    /// The words of an answer and whether it is a mistake; pictures become files.
    fn call(&mut self, tool: &str, args: Value) -> (bool, String) {
        self.calls += 1;
        let begun = Instant::now();
        let shown: String = args.as_object().unwrap().iter().map(|(k, v)| match v.as_str() {
            Some(s) if s.contains('\n') => format!("{k}:\n    {}\n", s.trim_end().replace('\n', "\n    ")),
            _ => format!("{k}: {v}\n"),
        }).collect();
        let r = self.ask("tools/call", json!({"name": tool, "arguments": args}));
        let mut words = String::new();
        for (i, c) in r["content"].as_array().unwrap().iter().enumerate() {
            if let Some(data) = c["data"].as_str() {
                let name = format!("{:02}-{tool}-{i}.png", self.calls);
                std::fs::write(self.folder.join(&name), unbase64(data)).unwrap();
                words += &format!("[picture {name}]\n");
            } else {
                words += &format!("{}\n", c["text"].as_str().unwrap());
            }
        }
        let bad = r["isError"] == true;
        let said = format!("=== {}. {tool}\n{shown}--- {} after {:.1} s\n{words}\n", self.calls, if bad { "refused" } else { "answer" }, begun.elapsed().as_secs_f32());
        self.said.write_all(said.as_bytes()).unwrap();
        println!("{said}");
        (bad, words)
    }
}

fn unbase64(text: &str) -> Vec<u8> {
    const SIGNS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut bits, mut n) = (Vec::new(), 0u32, 0);
    for b in text.bytes().filter(|b| *b != b'=') {
        bits = bits << 6 | SIGNS.iter().position(|s| *s == b).unwrap() as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    out
}

/// A deck of 12 x 64 m that rises by 2 m towards its middle, with a rail on both sides.
fn bridge() -> Vec<u8> {
    let mut parts = [Part::default(), Part { material: 1, ..Default::default() }];
    let mut face = |k: usize, c: [[f32; 3]; 4]| {
        let p: &mut Part = &mut parts[k];
        let [a, b, d] = [glam::Vec3::from(c[0]), glam::Vec3::from(c[1]), glam::Vec3::from(c[3])];
        let normal = (b - a).cross(d - a).normalize().to_array();
        let first = p.positions.len() as u32;
        p.positions.extend(c);
        p.normals.extend([normal; 4]);
        p.uvs.extend([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        p.colors.extend([[1.0; 4]; 4]);
        p.triangles.extend([[first, first + 1, first + 2], [first, first + 2, first + 3]]);
    };
    let mut boxed = |k: usize, x: [f32; 2], z: [f32; 2], low: [f32; 2], high: [f32; 2]| {
        let p = |i: usize, j: usize, up: bool| [x[i], if up { high[j] } else { low[j] }, z[j]];
        face(k, [p(0, 0, true), p(0, 1, true), p(1, 1, true), p(1, 0, true)]);
        face(k, [p(0, 0, false), p(1, 0, false), p(1, 1, false), p(0, 1, false)]);
        face(k, [p(0, 0, false), p(0, 1, false), p(0, 1, true), p(0, 0, true)]);
        face(k, [p(1, 0, false), p(1, 0, true), p(1, 1, true), p(1, 1, false)]);
        face(k, [p(0, 0, false), p(0, 0, true), p(1, 0, true), p(1, 0, false)]);
        face(k, [p(0, 1, false), p(1, 1, false), p(1, 1, true), p(0, 1, true)]);
    };
    const STEPS: usize = 16;
    let top = |i: usize| 1.0 + (std::f32::consts::PI * i as f32 / STEPS as f32).sin().powi(2) * 2.0;
    for i in 0..STEPS {
        let z = [i, i + 1].map(|i| i as f32 * 4.0 - 32.0);
        let high = [top(i), top(i + 1)];
        boxed(0, [-6.0, 6.0], z, [0.0; 2], high);
        for x in [[-6.4, -6.0], [6.0, 6.4]] {
            boxed(1, x, z, [0.0; 2], high.map(|h| h + 0.8));
        }
    }
    let material = |name: &str, color| ModelMaterial { color, ..ModelMaterial::named(name) };
    let materials = vec![material("deck", [0.12, 0.12, 0.13, 1.0]), material("rail", [0.7, 0.12, 0.05, 1.0])];
    tmf_track3d::glb_write::write(&Model { materials, parts: parts.into(), ..Default::default() }).unwrap()
}

/// A new track with portals, a gate, a plate, a cube, an own model and a tunnel, from nothing but calls.
#[test]
#[ignore = "needs the installed game and a graphics card"]
fn an_agent_makes_a_whole_track() {
    let mut a = Agent::new("probe");
    let (track, plan, falls, cheats) = (include_str!("probe/probe.track"), include_str!("probe/probe.plan"), include_str!("probe/probe.falls"), include_str!("probe/probe.cheats"));
    let mut wrong = Vec::new();
    let mut want = |what: &str, ok: bool| if !ok { wrong.push(what.to_string()) };
    for topic in ["recipe", "objects", "own", "plan"] {
        want("help", !a.call("recipe_help", json!({"topic": topic})).0);
    }
    a.call("search_blocks", json!({"query": "platform checkpoint"}));
    let (_, words) = a.call("check_track", json!({"recipe": track}));
    want("a missing model is told", words.contains("bridge.glb"));
    std::fs::write(a.folder.join("bridge.glb"), bridge()).unwrap();
    a.call("check_track", json!({"recipe": track}));
    let (_, words) = a.call("build_track", json!({"recipe": track, "file": "probe"}));
    assert!(words.contains("SAVED"), "{words}");
    for args in [
        json!({"eye": [700, 190, 60], "target": [540, 40, 400], "fov": 60}),
        json!({"eye": [640, 90, 420], "target": [530, 40, 560], "fov": 60, "gates": 1}),
        json!({"eye": [585, 70, 640], "target": [600, 40, 860], "fov": 70}),
        json!({"camera": "behind"}),
        json!({"eye": [640, 90, 420], "target": [530, 40, 560], "style": "shapes"}),
    ] {
        let mut args = args;
        args["file"] = json!("probe");
        want("view", a.call("view_track", args).1.contains("[picture"));
    }
    let pictures = json!([
        {"at": 14, "camera": "close"}, {"at": 16.4, "eye": [540, 62, 230], "target": [505, 40, 310]}, {"at": 23, "camera": "behind"}, {"at": 28.4, "camera": "behind"},
        {"at": 34.4, "camera": "inside"}, {"at": 38, "camera": "inside"}, {"at": 47.6, "camera": "behind"}, {"at": 48.9, "eye": [585, 58, 860], "target": [624, 41, 925]}
    ]);
    let (_, words) = a.call("drive_track", json!({"file": "probe", "plan": plan, "pictures": pictures}));
    want("drive", words.contains("FINISHED"));
    let (_, words) = a.call("prove_track", json!({"file": "probe", "plan": plan, "falls": falls, "cheats": cheats, "medals": "set"}));
    want("proof", words.starts_with("PROVEN"));
    let (_, words) = a.call("prove_track", json!({"file": "probe", "plan": plan, "falls": falls, "cheats": cheats}));
    want("proof of what was written", words.starts_with("PROVEN") && words.contains("fit the driven time"));
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The recipes, plans, falls and ways around of the campaigns, through the server.
fn campaign(folder: &str, numbers: std::ops::RangeInclusive<u32>) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmf-client/assets/campaigns").join(folder).join("src");
    let mut a = Agent::new(&format!("{folder}-{}", numbers.start()));
    let mut wrong = Vec::new();
    for n in numbers {
        let read = |end: &str| std::fs::read_to_string(source.join(format!("{n}.{end}"))).unwrap();
        let file = format!("track{n}");
        a.call("build_track", json!({"recipe": read("track"), "file": file}));
        let (_, words) = a.call("prove_track", json!({"file": file, "plan": read("plan"), "falls": read("falls"), "cheats": read("cheats"), "medals": "set"}));
        if !words.starts_with("PROVEN") {
            wrong.push(format!("{n}: {}", words.lines().next().unwrap_or("")));
            continue;
        }
        // On the computer that made the run that ships it is the same to the tick; the last bits of sines differ elsewhere.
        for end in ["run", "1.run", "2.run"] {
            if let Ok(run) = std::fs::read_to_string(source.join(format!("{n}.{end}"))) {
                let ours = std::fs::read_to_string(a.folder.join(format!("{file}.{end}"))).unwrap_or_default();
                println!("{n}.{end} is {}", if ours.lines().eq(run.lines()) { "the run that ships" } else { "ANOTHER RUN" });
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

macro_rules! campaigns {
    ($($name:ident $folder:literal $numbers:expr;)*) => {$(
        #[test]
        #[ignore = "needs the installed game"]
        fn $name() {
            campaign($folder, $numbers);
        }
    )*};
}

campaigns! {
    portal_a "portal" 1..=3;
    portal_b "portal" 4..=6;
    portal_c "portal" 7..=9;
    portal_d "portal" 10..=11;
    portal_e "portal" 12..=13;
    coop "portal-coop" 1..=2;
}
