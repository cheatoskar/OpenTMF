//! Script commands for the own blocks (`script.rs`):
//!
//! ```text
//! own-make               (writes three models into the folder: ramp, tower, sign)
//! own-open   own-close   own-wait <name> (until the folder's thread has read it)
//! own-pick <name>        own-rules lean|grid on|off [metres]     own-turn <degrees of a step>
//! own-hand <yaw> <pitch> <roll> <lift> <size> [ground]           own-place <x> <y> <z> (puts the foot there)
//! own-select <n>         own-key <KeyQ ...> [shift|ctrl]          own-at <x> <y> <z> (pointer over this point of the world)
//! own-expect <n>         own-report
//! own-block <name> [ground] (a block of the game into the hand)
//! own-cubes (opens the folder of the player's Minecraft blocks)   own-cube <name> [half] (into the hand)
//! own-cut <x> <y> <z> <nx> <ny> <nz> (opening where the block of the track has this point and normal)   own-cut piece <n>
//! own-opening square|arch|round <width> <height> [side up turn tilt [depth]]   own-cut-out   own-cut-close   own-cut-cancel
//! own-cut change <n>     own-gate none|slide|roll|iris [front|middle|back] [channel <n> | opens <across> <before> <behind> <conditions>]   own-gates <n> (so many stand in openings)
//! own-tunnel tool|straight|more|less|change|close|wait|report     own-tunnel point <n>
//! own-tunnel form square|arch|round <width> <height> [round]   own-tunnel set <n> <x> <y> <z> <turn> <rise> <roll>
//! own-tunnel gate first|last none|slide|roll|iris              own-tunnel fails (it cannot be cut like this)
//! own-look <x> <y> <z> (the camera turns about this point)      own-click <x> <y> <z> (this point of the world)
//! own-tunnel drag middle|high|turn <n> <x> <y> <z>
//! ```

use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use tmf_track3d::glb_write::write;
use tmf_track3d::model::{ImageData, Model, ModelMaterial, Part};
use tmf_track3d::pieces::{Ground, Pose, angles, folder::Ready, from_angles};
use tmf_track3d::surface::Surface;
use winit::keyboard::{KeyCode, ModifiersState};

use crate::pieces::Act;
use crate::{App, icons::Icon};

/// A box between two corners whose upper side may rise along +Z.
fn slab(material: usize, lo: [f32; 3], hi: [f32; 3], front: f32) -> Part {
    let mut p = Part { material, ..Default::default() };
    let at = |k: usize| {
        let y = if k & 2 == 0 { lo[1] } else if k & 4 == 0 { front } else { hi[1] };
        [if k & 1 == 0 { lo[0] } else { hi[0] }, y, if k & 4 == 0 { lo[2] } else { hi[2] }]
    };
    for q in [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]] {
        let n = p.positions.len() as u32;
        p.positions.extend(q.map(at));
        p.uvs.extend([[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]);
        p.triangles.extend([[n, n + 1, n + 2], [n, n + 2, n + 3]]);
    }
    p
}

fn painted(name: &str, color: [f32; 4]) -> ModelMaterial {
    ModelMaterial { color, ..ModelMaterial::named(name) }
}

/// Models made here: a ramp with a chequered top, a tower of coloured blocks, a sign.
pub(crate) fn examples() -> [(&'static str, Model); 3] {
    let pixels = (0..64 * 64).flat_map(|i| if (i % 64 / 8 + i / 64 / 8) % 2 == 0 { [235, 235, 235, 255] } else { [200, 40, 30, 255] }).collect();
    let chequered = ModelMaterial { image: Some(0), ..ModelMaterial::named("road_chequered") };
    let ramp = Model {
        materials: vec![chequered, painted("wood", [0.35, 0.2, 0.1, 1.0])],
        images: vec![ImageData::Rgba { width: 64, height: 64, pixels }],
        parts: vec![slab(0, [0.0, 0.0, 0.0], [12.0, 4.0, 20.0], 0.15), slab(1, [-0.4, 0.0, 0.0], [0.0, 4.6, 20.0], 0.75), slab(1, [12.0, 0.0, 0.0], [12.4, 4.6, 20.0], 0.75)],
        ..Default::default()
    };
    let colours = [[0.1, 0.3, 0.8, 1.0], [0.9, 0.6, 0.05, 1.0], [0.1, 0.55, 0.2, 1.0]];
    let tower = Model {
        materials: colours.iter().enumerate().map(|(i, c)| painted(&format!("stone{i}"), *c)).collect(),
        parts: (0..3).map(|i| slab(i, [i as f32, i as f32 * 4.0, i as f32], [8.0 - i as f32, i as f32 * 4.0 + 4.0, 8.0 - i as f32], i as f32 * 4.0 + 4.0)).collect(),
        ..Default::default()
    };
    let sign = Model {
        materials: vec![painted("metal", [0.5, 0.5, 0.55, 1.0]), painted("glass", [0.2, 0.7, 1.0, 1.0])],
        parts: vec![slab(0, [0.0, 0.0, 0.0], [0.4, 5.0, 0.4], 5.0), slab(0, [7.6, 0.0, 0.0], [8.0, 5.0, 0.4], 5.0), slab(1, [0.0, 5.0, 0.0], [8.0, 8.0, 0.4], 8.0)],
        ..Default::default()
    };
    [("Ramp", ramp), ("Tower", tower), ("Sign", sign)]
}

fn cut(app: &mut App, cmd: &str, rest: &[&str], number: &dyn Fn(usize, &str) -> Result<f32, String>) -> Result<(), String> {
    use crate::cutting::{Act as Cut, Wish};
    use tmf_modes::doorway::Opens;
    use tmf_modes::objects::GateKind;
    use tmf_track3d::pieces::cut::Form;
    use tmf_track3d::pieces::doors::Seat;
    let wait = Duration::from_secs(60);
    let steps = |app: &App| app.pieces.as_ref().map(|o| o.steps());
    match cmd {
        "own-cut" if rest.first() == Some(&"piece") => {
            let n = number(1, "n")? as usize;
            app.pieces.as_mut().ok_or("no own blocks here")?.cut_piece(n, Vec3::ZERO, Vec3::NEG_Z);
            app.cut_wait(wait)
        }
        "own-cut" if rest.first() == Some(&"change") => {
            let n = number(1, "n")? as usize;
            app.pieces_act(Act::Opening(Cut::Change(n)));
            app.cut_wait(wait)
        }
        "own-gate" => {
            let kind = rest.first().copied().unwrap_or("");
            let kind = GateKind::ALL.into_iter().find(|k| k.word() == kind && k.moves());
            if kind.is_none() && rest.first() != Some(&"none") {
                return Err("none, slide, roll or iris".into());
            }
            app.pieces_act(Act::Opening(Cut::Gate(kind)));
            let w = app.pieces.as_mut().and_then(|o| o.work_mut()).ok_or("no block is being cut")?;
            if let Some(g) = &mut w.wish.gate {
                g.seat = match rest.get(1) {
                    Some(&"front") => Seat::Front,
                    Some(&"back") => Seat::Back,
                    _ => Seat::Middle,
                };
                match rest.get(2) {
                    Some(&"channel") => (g.channel, g.opens) = (number(3, "channel")? as u8, None),
                    Some(&"opens") => g.opens = Some(Opens::parse(&mut rest[3..].iter().copied())?),
                    _ => {}
                }
            }
            Ok(())
        }
        "own-cut" => {
            let v = |i: usize| Ok::<_, String>(Vec3::new(number(i, "x")?, number(i + 1, "y")?, number(i + 2, "z")?));
            app.cut_block(v(0)?, v(3)?);
            app.cut_wait(wait)
        }
        "own-opening" => {
            let form = match rest.first() {
                Some(&"square") => Form::Square,
                Some(&"arch") => Form::Arch,
                Some(&"round") => Form::Round,
                _ => return Err("square, arch or round".into()),
            };
            let w = app.pieces.as_mut().and_then(|o| o.work_mut()).ok_or("no block is being cut")?;
            w.wish = Wish { form, width: number(1, "width")?, height: number(2, "height")?, depth: None, ..w.wish };
            if rest.len() > 3 {
                w.wish = Wish { side: number(3, "side")?, up: number(4, "up")?, turn: number(5, "turn")?, tilt: number(6, "tilt")?, depth: number(7, "depth").ok(), ..w.wish };
            }
            app.cut_wait(wait)
        }
        "own-cut-out" | "own-cut-close" => {
            let before = steps(app);
            app.pieces_act(Act::Opening(if cmd == "own-cut-out" { Cut::Done } else { Cut::Close }));
            if steps(app) == before { Err(format!("nothing changed: {:?}", app.pieces.as_ref().map(|o| &o.notice))) } else { Ok(()) }
        }
        "own-cut-cancel" => {
            app.cut_leave();
            Ok(())
        }
        other => Err(format!("unknown command {other}")),
    }
}

fn tunnel(app: &mut App, rest: &[&str], number: &dyn Fn(usize, &str) -> Result<f32, String>) -> Result<(), String> {
    use crate::tunneling::{Act as Tunnel, Grip};
    use tmf_track3d::pieces::cut::Form;
    let act = |app: &mut App, a| app.pieces_act(Act::Opening(crate::cutting::Act::Tunnel(a)));
    let word = rest.get(1).copied().unwrap_or("");
    let steps = |app: &App| app.pieces.as_ref().map(|o| o.steps());
    match rest.first().copied().unwrap_or("") {
        "tool" => act(app, Tunnel::Tool),
        "straight" => act(app, Tunnel::Straight),
        "more" => act(app, Tunnel::More),
        "less" => act(app, Tunnel::Less),
        "change" => act(app, Tunnel::Change),
        "close" => {
            let before = steps(app);
            act(app, Tunnel::Close);
            if steps(app) == before {
                return Err("nothing changed".into());
            }
            return Ok(());
        }
        "point" => act(app, Tunnel::Point(number(1, "n")? as usize)),
        "form" => {
            let form = Form::of(word).ok_or("square, arch or round")?;
            act(app, Tunnel::Form(form));
            let w = app.pieces.as_mut().and_then(|o| o.tunnel_mut()).ok_or("no tunnel is being made")?;
            (w.plan.width, w.plan.height) = (number(2, "width")?, number(3, "height")?);
            w.plan.round = number(4, "round").unwrap_or(w.plan.round);
        }
        "set" => {
            let w = app.pieces.as_mut().and_then(|o| o.tunnel_mut()).ok_or("no tunnel is being made")?;
            let n = w.plan.nodes.get_mut(number(1, "n")? as usize).ok_or("no such point")?;
            n.at = Vec3::new(number(2, "x")?, number(3, "y")?, number(4, "z")?);
            (n.turn, n.tilt, n.roll) = (number(5, "turn")?, -number(6, "rise")?, number(7, "roll")?);
        }
        "gate" => {
            let kind = tmf_modes::objects::GateKind::ALL.into_iter().find(|k| Some(&k.word()) == rest.get(2));
            act(app, Tunnel::Gate(usize::from(word == "last"), kind));
        }
        "drag" => {
            let grip = match word {
                "middle" => Grip::Middle,
                "high" => Grip::High,
                "turn" => Grip::Turn,
                _ => return Err("middle, high or turn".into()),
            };
            let node = number(2, "n")? as usize;
            app.tunnel_frame();
            let marks = app.pieces.as_ref().and_then(|o| o.tunnel()).map_or(Vec::new(), |w| w.marks.clone());
            let m = marks.iter().find(|m| m.node == node && m.grip == grip).ok_or("no such handle in view")?;
            let to = app.on_screen(Vec3::new(number(3, "x")?, number(4, "y")?, number(5, "z")?)).ok_or("not in view")?;
            app.simulate_pointer(m.at[0].into(), m.at[1].into());
            app.simulate_button(winit::event::MouseButton::Left, true);
            for k in 1..=8 {
                let s = k as f32 / 8.0;
                app.simulate_pointer((m.at[0] + (to[0] - m.at[0]) * s).into(), (m.at[1] + (to[1] - m.at[1]) * s).into());
                app.pieces_frame();
            }
            app.simulate_button(winit::event::MouseButton::Left, false);
        }
        "wait" => return app.tunnel_wait(Duration::from_secs(60)),
        "fails" => {
            return match app.tunnel_wait(Duration::from_secs(60)) {
                Err(e) => {
                    println!("  refused: {e}");
                    Ok(())
                }
                Ok(()) => Err("it was cut".into()),
            };
        }
        "report" => {
            let w = app.pieces.as_ref().and_then(|o| o.tunnel()).ok_or("no tunnel is being made")?;
            println!("  {:?} {:?} {} x {} m, leads {:?}", w.stage, w.plan.form, w.plan.width, w.plan.height, w.plan.way().map(|w| w.lead));
            w.plan.nodes.iter().for_each(|n| println!("  {n:?}"));
            if let Some(d) = &w.made {
                println!("  {} blocks ({} of the track), {:.1} m, whole {:.1?}, {} in the way", d.blocks, d.track.len(), d.length, d.whole, d.in_the_way);
            }
        }
        _ => return Err("unknown word".into()),
    }
    Ok(())
}

/// Picture on the folder of the own blocks.
pub(crate) fn folder_icon() -> Option<Icon> {
    let [_, (name, tower), _] = examples();
    let file = tmf_track3d::pieces::ModelFile::new(name, write(&tower).ok()?).ok()?;
    let r = Ready::of(Arc::new(file)).ok()?;
    let side = tmf_track3d::pieces::folder::ICON_SIDE;
    Some(Icon { width: side, height: side, rgba: r.icon.to_vec() })
}

pub(crate) fn run(app: &mut App, cmd: &str, rest: &[&str]) -> Result<(), String> {
    let number = |i: usize, what: &str| rest.get(i).ok_or(format!("missing {what}"))?.parse::<f32>().map_err(|_| format!("bad {what}"));
    if cmd == "own-make" {
        let dir = tmf_paths::models_dir().ok_or("no data folder")?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for (name, m) in examples() {
            std::fs::write(dir.join(format!("{name}.glb")), write(&m)?).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    if cmd == "own-open" || cmd == "own-close" {
        app.pieces_act(Act::Open(cmd == "own-open"));
        return if app.pieces_open() == (cmd == "own-open") { Ok(()) } else { Err("the own blocks are not offered".into()) };
    }
    if cmd == "own-list" {
        app.pieces_act(Act::List(rest.first() != Some(&"off")));
        return Ok(());
    }
    if cmd == "own-key" {
        let code = match rest.first().copied().unwrap_or("") {
            "KeyQ" => KeyCode::KeyQ,
            "KeyE" => KeyCode::KeyE,
            "KeyI" => KeyCode::KeyI,
            "KeyJ" => KeyCode::KeyJ,
            "KeyN" => KeyCode::KeyN,
            "KeyB" => KeyCode::KeyB,
            "KeyH" => KeyCode::KeyH,
            "KeyP" => KeyCode::KeyP,
            "KeyC" => KeyCode::KeyC,
            "KeyV" => KeyCode::KeyV,
            "KeyZ" => KeyCode::KeyZ,
            "KeyY" => KeyCode::KeyY,
            "PageUp" => KeyCode::PageUp,
            "Plus" => KeyCode::NumpadAdd,
            "Delete" => KeyCode::Delete,
            "Escape" => KeyCode::Escape,
            k => return Err(format!("key {k}")),
        };
        app.mods = match rest.get(1) {
            Some(&"shift") => ModifiersState::SHIFT,
            Some(&"ctrl") => ModifiersState::CONTROL,
            _ => ModifiersState::empty(),
        };
        app.press_key(code);
        app.mods = ModifiersState::empty();
        return Ok(());
    }
    if cmd == "own-at" {
        let [x, y] = app.on_screen(Vec3::new(number(0, "x")?, number(1, "y")?, number(2, "z")?)).ok_or("not in view")?;
        app.simulate_pointer(x.into(), y.into());
        return Ok(());
    }
    if cmd == "own-look" {
        app.cam.target = Vec3::new(number(0, "x")?, number(1, "y")?, number(2, "z")?);
        return Ok(());
    }
    if cmd == "own-click" {
        let [x, y] = app.on_screen(Vec3::new(number(0, "x")?, number(1, "y")?, number(2, "z")?)).ok_or("not in view")?;
        app.simulate_pointer(x.into(), y.into());
        app.pieces_frame();
        app.simulate_button(winit::event::MouseButton::Left, true);
        app.simulate_button(winit::event::MouseButton::Left, false);
        return Ok(());
    }
    if cmd == "own-tunnel" {
        return tunnel(app, rest, &number);
    }
    if cmd.starts_with("own-cut") || cmd == "own-opening" || cmd == "own-gate" {
        return cut(app, cmd, rest, &number);
    }
    let named = |n: &str| match n {
        "named" => Some(Ground::Named),
        "scenery" => Some(Ground::Scenery),
        s => Surface::from_name(s).map(Ground::All),
    };
    let o = app.pieces.as_mut().ok_or("no own blocks here")?;
    match cmd {
        "own-wait" => {
            let name = rest.join(" ");
            if !o.wait_for(&name, Duration::from_secs(30)) {
                return Err(format!("{name} does not come; not usable: {:?}", o.bad.iter().map(|b| format!("{}: {}", b.0, b.2)).collect::<Vec<_>>()));
            }
            app.pieces_act(Act::CloseNotice);
        }
        "own-pick" => {
            let name = rest.join(" ");
            let id = o.entries.iter().find(|e| e.name == name).map(|e| e.id()).ok_or("no such model")?;
            o.held = None;
            o.pick(id);
        }
        "own-rules" => {
            let on = rest.get(1) == Some(&"on");
            match rest.first() {
                Some(&"lean") => o.rules.align = on,
                Some(&"grid") => (o.rules.grid, o.rules.step) = (on, number(2, "metres").unwrap_or(o.rules.step)),
                _ => return Err("lean or grid".into()),
            }
        }
        "own-turn" => o.rules.turn = number(0, "degrees")?,
        "own-hand" => {
            o.hand_angles([number(0, "yaw")?, number(1, "pitch")?, number(2, "roll")?]);
            (o.hand.lift, o.hand.scale) = (number(3, "lift")?, number(4, "size")?);
            if let Some(g) = rest.get(5) {
                o.hand.ground = named(g).ok_or("no such ground")?;
            }
        }
        "own-place" => {
            let position = Vec3::new(number(0, "x")?, number(1, "y")?, number(2, "z")?);
            let n = o.pieces.list.len();
            o.place(Pose { position, rotation: from_angles(angles(o.hand.rotation)), scale: o.hand.scale });
            if o.pieces.list.len() == n {
                return Err(format!("not placed: {:?}", o.notice));
            }
        }
        "own-select" => {
            o.held = None;
            o.selected = Some(number(0, "n")? as usize).filter(|i| *i < o.pieces.list.len());
        }
        "own-block" => {
            let name = rest.first().ok_or("block name")?.to_string();
            let b = tmf_track3d::pieces::GameBlock { environment: "Stadium".into(), name, variant: 0, ground: rest.get(1) == Some(&"ground") };
            o.take_block(&b);
            let end = std::time::Instant::now() + Duration::from_secs(60);
            while o.is_reading() && std::time::Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
                o.poll();
            }
            if o.held.is_none() {
                return Err(format!("no block: {:?}", o.notice));
            }
            app.pieces_act(Act::CloseNotice);
        }
        "own-cubes" => {
            o.show_cubes(true);
            let end = std::time::Instant::now() + Duration::from_secs(60);
            while o.cubes.is_reading() && std::time::Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
                o.cubes.poll();
            }
            println!("  {} cubes", o.cubes.all.len());
            app.pieces_act(Act::CloseNotice);
        }
        "own-cube" => {
            let name = rest.first().ok_or("block name")?.to_string();
            o.hold_cube(&tmf_track3d::pieces::cube::Cube { name, half: rest.get(1) == Some(&"half") });
            app.pieces_act(Act::CloseNotice);
        }
        "own-expect" => {
            let (want, n) = (number(0, "n")? as usize, o.pieces.list.len());
            if n != want {
                return Err(format!("{n} own blocks, expected {want}"));
            }
        }
        "own-report" => {
            println!("  {} models offered, {} not usable, {} placed, held {}, selected {:?}, undo {:?}", o.entries.len(), o.bad.len(), o.pieces.list.len(), o.held.is_some(), o.selected, o.can());
            for (i, p) in o.pieces.list.iter().enumerate().take(12) {
                println!("  {i}: {} at {:.2}, angles {:?}, size {:.2}, {:?}", o.pieces.models[p.model].name, p.pose.position, angles(p.pose.rotation), p.pose.scale, p.ground);
            }
        }
        "own-gates" => {
            let (n, all) = (number(0, "n")? as usize, app.placing.as_ref().map_or(&[][..], |p| p.doors()));
            all.iter().for_each(|d| println!("  {d}"));
            if all.len() != n {
                return Err(format!("{} gates in openings", all.len()));
            }
        }
        other => return Err(format!("unknown command {other}")),
    }
    Ok(())
}
