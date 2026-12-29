//! Scripted runs (`--script <file>`): one command per line, `#` starts a comment.
//!
//! ```text
//! new <name>            open <path>          reopen               save
//! select <BlockName|none> cursor <x> <y> <z>   dir N|E|S|W          rotate [n]
//! place                 erase                undo                 redo
//! camera <yaw> <pitch> <distance>            look-cursor
//! wait-scene [s]        frames <n>           fps                  shot <png|jpg>
//! drive [max s]         end-drive            expect-complete      quit
//! drive-path <x,z> ...  (scripted race steering through cell centres; Solo > Puzzle records it)
//! drive-live (test drive in real time, accelerator held)   escape (Escape key)   race-click <ControlId>
//! expect-race menu|result|hud|none
//! key S (the save key: opens the save dialog)   save-name <text>   expect-saved <name>
//! editor-menu (opens the editor menu)   ask-value <text> (text of an open ask-string)   expect-comments <text>
//!                       rename <name>        latency              wait-cache [s]
//! skin-tool (paint bucket on the block under the cursor)   skin-pick <index|none>   expect-skin <path>
//! ui-click <ControlId>   click <x> <y>   type <text>   (original-interface dialogs; run `frames 3` after each)
//! terrain <type index> (chooses the terrain block, 0 grass/erase, 1 dirt, 2 water in Stadium)   expect-terrain <min count>
//! expect-blocks <n>   expect-grid on|off
//! (car painter: start with --painter)   pmove <x> <y>   pmove-tex <fx> <fy>   pdown   pup   (pointer; `frames 2` between)
//! painter-expect <fx> <fy> <r> <g> <b> [tol]   painter-save <name>   painter-expect-saved
//! mouse <x> <y>         (moves the cursor like the mouse at that window pixel)
//! alt-drag <dx> <dy> [move]   (Alt + right button [left button] + pointer move through the window-event path)
//! alt on|off   alt-to <x> <y>   button left|right down|up   wheel <lines>
//! cam-report [label]   (prints yaw, pitch, distance in degrees/m and where the target sits on screen)
//! pipette               (select the block under the cursor, like key I)
//! folder-up             grid [off]
//! erase-mode on|off    select-mode on|off (held left Ctrl)    test-mode on|off    key <up|down|left|right|rctrl|delete|backquote|comma|num4|num6>   pointer <x> <y> (window event)
//! objects on|off|<tool>|pick <n>|show <n>|list|at <x> <y> <z>   (objects of the modes: panel, tool, choice, camera, pointer in the world)
//! action <underground|freelook|zoom-in|zoom-out|validate|test>   panel <objectives|help|pad|off>
//! medals <gold> <silver> <bronze>
//! expect-validated [no]  build-mini [flip] (start + finish on a level free spot, any environment)
//! ```
//! Replay mode (`--replay`):
//! ```text
//! wait-ghost [s]        replay-time <s>      replay-play [on|off]     replay-preview on|off
//! replay-follow on|off  replay-select <track> <block>    replay-add <kind> [start] [len]
//! replay-tries <n> (the first n attempts on the track as ghosts)
//! replay-track          replay-key           replay-intro             replay-clear
//! replay-delete         replay-move <dt>     replay-undo              replay-redo
//! replay-save           replay-info          replay-expect-clip <tracks> <blocks>
//! replay-text <text> (text of the selected text block)
//! replay-expect-time <s> [tol]   replay-expect-selected <track> <block>
//! mt-click <ControlId>   (click on a control of the MediaTracker frame; run `frames 3` after it)
//! replay-film <file.mp4|folder> <from> <to> [w h fps]   (video of these seconds)
//! wait-film   (until the video started before is done; fails with it)
//! mt-set <EntryId> <text>   mt-menu <n>   (n-th entry of the open "insert block" menu)
//! ```
//! wait-file <path>   (holds the script until the file exists, then deletes it: lets an outside tool send real
//!                     window messages between two commands)   report   (prints blocks, cursor, plane, dialog, drive)
//! own-...               (own blocks, see `script_pieces.rs`)
//! press <name>          hover <name>   expect-button <name> [no]   (buttons of the added panel by their English names, `|Tools|Turn`)
//! tap [ctrl+][shift+]<KeyA|Escape|PageUp|...>   expect-tab blocks|area|objects|free   expect-objects <n>   expect-pieces <n>
//! `wait-scene` waits until every block of the map is shown, `wait-cache` until the block mesh
//! cache holds every catalog block, `latency` prints the edit-to-frame times so far.
//! A failing command is reported and makes the exit code 1; the script goes on.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::App;
use crate::state::EditorState;

pub enum Step {
    Continue,
    Done(i32),
}

pub struct Runner {
    lines: Vec<String>,
    pos: usize,
    frames_left: u32,
    failed: bool,
}

impl Runner {
    pub fn load(path: &Path) -> Result<Runner, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", crate::state::log_path(path)))?;
        Ok(Runner::from_text(&text))
    }

    pub fn from_text(text: &str) -> Runner {
        // Windows tools (PowerShell `-Encoding utf8`) start files with a byte order mark.
        let lines = text
            .trim_start_matches('\u{feff}')
            .lines()
            .map(|l| l.split('#').next().unwrap_or("").trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        WATCHED.set(true);
        Runner { lines, pos: 0, frames_left: 0, failed: false }
    }

    /// Runs commands until one needs rendered frames.
    pub fn step(&mut self, app: &mut App) -> Step {
        if self.frames_left > 0 {
            self.frames_left -= 1;
            return Step::Continue;
        }
        while let Some(line) = self.lines.get(self.pos).cloned() {
            self.pos += 1;
            let t0 = Instant::now();
            match run(app, &line) {
                Ok(Some(Flow::Frames(n))) => {
                    self.frames_left = n;
                    println!("> {line}");
                    return Step::Continue;
                }
                Ok(Some(Flow::Again)) => {
                    self.pos -= 1;
                    return Step::Continue;
                }
                Ok(Some(Flow::Quit)) => return Step::Done(i32::from(self.failed)),
                Ok(None) => println!("> {line} ({:.0} ms)", t0.elapsed().as_secs_f64() * 1e3),
                Err(e) => {
                    println!("> {line}: FAILED: {e}");
                    self.failed = true;
                }
            }
        }
        Step::Done(i32::from(self.failed))
    }
}

thread_local! {
    /// Buttons of the last frame by name: centre in window pixels.
    static SPOTS: std::cell::RefCell<std::collections::HashMap<String, [f32; 2]>> = std::cell::RefCell::default();
    static WATCHED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static MARK: std::cell::RefCell<Option<tmf_skin::Rgba8>> = const { std::cell::RefCell::new(None) };
}

/// Whether a script asks for the places of the buttons.
pub(crate) fn watched() -> bool {
    WATCHED.get()
}

pub(crate) fn clear_spots() {
    SPOTS.with_borrow_mut(|s| s.clear());
}

pub(crate) fn note_spot(name: &str, r: egui::Rect, ppp: f32) {
    if r.is_positive() {
        SPOTS.with_borrow_mut(|s| s.insert(name.into(), [r.center().x * ppp, r.center().y * ppp]));
    }
}

fn spot(name: &str) -> Result<[f32; 2], String> {
    SPOTS.with_borrow(|s| s.get(name).copied()).ok_or_else(|| {
        let mut all: Vec<String> = SPOTS.with_borrow(|s| s.keys().cloned().collect());
        all.sort();
        format!("no button {name}, there are {}", all.join(", "))
    })
}

/// A key by the name winit gives it.
fn key_named(name: &str) -> Option<winit::keyboard::KeyCode> {
    use winit::keyboard::KeyCode::*;
    let all = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ, Digit1, Digit2, Digit3, Digit4, Digit5,
        Digit6, Digit7, Digit8, Digit9, Space, Enter, Escape, Tab, Backquote, Delete, PageUp, PageDown, ControlRight, NumpadAdd, NumpadSubtract, F2, F5,
    ];
    all.into_iter().find(|k| format!("{k:?}") == name)
}

enum Flow {
    Frames(u32),
    /// Repeat this command next frame.
    Again,
    Quit,
}

fn num<T: std::str::FromStr>(a: Option<&str>, what: &str) -> Result<T, String> {
    a.ok_or(format!("missing {what}"))?.parse().map_err(|_| format!("bad {what}"))
}

fn wait_scene(app: &mut App, timeout: Duration) -> Result<(), String> {
    let t0 = Instant::now();
    loop {
        app.sync_scene();
        if app.scene_ready() {
            let s = &app.view.stats;
            println!("  scene: {} objects, compose {:.1} ms, model uploads {:.0} ms", s.objects, s.compose_ms, s.upload_ms);
            return Ok(());
        }
        if t0.elapsed() > timeout {
            return Err(format!("scene not complete after {:.0} s ({} blocks without meshes)", timeout.as_secs_f64(), app.view.stats.pending_blocks + app.view.stats.failed_blocks));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_sim(app: &mut App, timeout: Duration) -> Result<(), String> {
    app.request_sim();
    let t0 = Instant::now();
    while !app.sim.as_ref().is_some_and(|s| s.0 == app.state.revision) {
        if let Some(e) = &app.sim_error {
            return Err(format!("FV load failed: {e}"));
        }
        if t0.elapsed() > timeout {
            return Err(format!("no simulation after {:.0} s", timeout.as_secs_f64()));
        }
        app.pump_sim(Some(Duration::from_millis(100)));
    }
    Ok(())
}

fn run(app: &mut App, line: &str) -> Result<Option<Flow>, String> {
    let mut it = line.split_whitespace();
    let cmd = it.next().unwrap_or("");
    let rest: Vec<&str> = it.collect();
    let arg = |i: usize| rest.get(i).copied();
    match cmd {
        "new" => {
            let name = if rest.is_empty() { "Unnamed".to_string() } else { rest.join(" ") };
            let s = app.new_track(&name);
            app.replace_state(s);
        }
        "open" => {
            app.open_map(&PathBuf::from(rest.join(" ")))?;
        }
        "reopen" => {
            let p = app.state.path.clone().ok_or("nothing saved or opened")?;
            let mut before = app.state.map.blocks().to_vec();
            let s = EditorState::open(app.state.cat.clone(), &p)?;
            // Skin node numbers are bookkeeping of the file the track was read from.
            let mut after = s.map.blocks().to_vec();
            before.iter_mut().chain(after.iter_mut()).filter_map(|b| b.skin.as_mut()).for_each(|k| k.ordinal = 0);
            // Saving closes open sides with clip blocks, which only the file holds.
            let clip = |b: &tmf_editor::Block| s.cat.get(&b.name).is_some_and(|i| i.is_clip());
            before.retain(|b| !clip(b));
            after.retain(|b| !clip(b));
            let same = after == before;
            app.replace_state(s);
            println!(
                "  reopened \"{}\" ({} blocks, identical {same})",
                crate::state::display_name(&app.state.map.challenge.name),
                app.state.map.blocks().len()
            );
            if !same {
                return Err("reopened blocks differ".into());
            }
        }
        "save" => {
            let dir = crate::state::tracks_dir().ok_or("no data folder")?;
            app.grab_thumbnail();
            app.state.save(&dir)?;
            println!("  saved \"{}\"", crate::state::display_name(&app.state.map.challenge.name));
        }
        "select" => {
            let name = arg(0).ok_or("missing block name")?;
            if name == "none" {
                app.state.toolbar.block = None;
            } else if !app.state.toolbar.select_name(name) {
                return Err(format!("{name} is not in the toolbar"));
            }
            app.state.erase = false;
        }
        "cursor" => {
            let c = [num(arg(0), "x")?, num(arg(1), "y")?, num(arg(2), "z")?];
            app.state.set_cursor(c);
        }
        "dir" => {
            app.state.cursor.dir = match arg(0) {
                Some("N") => tmf_editor::Dir::North,
                Some("E") => tmf_editor::Dir::East,
                Some("S") => tmf_editor::Dir::South,
                Some("W") => tmf_editor::Dir::West,
                _ => return Err("dir N|E|S|W".into()),
            };
        }
        "rotate" => app.state.rotate(arg(0).map_or(Ok(1), |a| num(Some(a), "n"))?),
        "place" => {
            app.state.erase = false;
            app.state.place()?;
        }
        "erase" => {
            app.state.remove_at_cursor()?;
        }
        // A click at the cursor as the mouse gives it: a refusal opens the game's message box.
        "place-click" => {
            app.state.erase = false;
            if let Err(e) = app.state.place() {
                app.refused_click();
                app.state.status = e;
            }
        }
        // Marks a box: both corners; without them the tool only waits.
        "region" => {
            use crate::region_run::{Act, Mark};
            app.region_act(Act::Select);
            if arg(0).is_some() {
                let v: Vec<i32> = (0..6).map(|i| num(arg(i), "corner")).collect::<Result<_, _>>()?;
                app.region.mark = Mark::Done(crate::region::Cells::between([v[0], v[1], v[2]], [v[3], v[4], v[5]]));
            }
        }
        "region-do" => {
            use crate::region_run::Act;
            let t = std::time::Instant::now();
            app.region_act(match arg(0) {
                Some("fill") => Act::Fill,
                Some("replace") => Act::Replace,
                Some("replace-kind") => Act::ReplaceKind(num(arg(1), "n")?),
                Some("clear") => Act::Clear,
                Some("copy") => Act::Copy,
                Some("cut") => Act::Cut,
                Some("move") => Act::Move,
                Some("turn") => Act::Turn,
                Some("mirror") => Act::Mirror,
                Some("paste") => Act::Paste,
                _ => return Err("region-do fill|replace|replace-kind|clear|copy|cut|move|turn|mirror|paste".into()),
            });
            println!("  region-do {}: {} blocks, {:.0} ms", arg(0).unwrap_or(""), app.state.map.blocks().len(), t.elapsed().as_secs_f64() * 1e3);
        }
        "free-build" => app.state.free_build = arg(0) != Some("off"),
        "erase-mode" => app.state.erase = arg(0) != Some("off"),
        "select-mode" => app.select_mode = arg(0) != Some("off"),
        "test-mode" => app.test_mode = arg(0) != Some("off"),
        "key" if arg(0) == Some("S") => app.press_key(winit::keyboard::KeyCode::KeyS),
        "key" => {
            use winit::keyboard::KeyCode;
            let code = match arg(0) {
                Some("up") => KeyCode::ArrowUp,
                Some("down") => KeyCode::ArrowDown,
                Some("left") => KeyCode::ArrowLeft,
                Some("right") => KeyCode::ArrowRight,
                Some("rctrl") => KeyCode::ControlRight,
                Some("delete") => KeyCode::Delete,
                Some("backquote") => KeyCode::Backquote,
                Some("comma") => KeyCode::Comma,
                Some("num4") => KeyCode::Numpad4,
                Some("num6") => KeyCode::Numpad6,
                Some("S") => KeyCode::KeyS,
                Some("backspace") => KeyCode::Backspace,
                Some("escape") => KeyCode::Escape,
                _ => return Err("key up|down|left|right|rctrl|delete|backquote|comma|num4|num6|S|backspace|escape".into()),
            };
            app.on_key(code, true, false);
            app.on_key(code, false, false);
            println!("  cursor {:?} dir {:?}", app.state.cursor.cell, app.state.cursor.dir);
        }
        "pointer-cell" => app.pointer_to_cell([num(arg(0), "x")?, num(arg(1), "y")?, num(arg(2), "z")?])?,
        "expect-cursor" => {
            let c: [i32; 3] = [num(arg(0), "x")?, num(arg(1), "y")?, num(arg(2), "z")?];
            if app.state.cursor.cell != c {
                return Err(format!("cursor at {:?}, expected {c:?}", app.state.cursor.cell));
            }
        }
        "pointer" => app.simulate_pointer(num(arg(0), "x")?, num(arg(1), "y")?),
        "objects" => {
            use crate::placing::Act;
            let act = match arg(0).ok_or("objects on|off|<tool>|pick <n>|at <x> <y> <z>")? {
                "on" => Act::Open(true),
                "off" => Act::Open(false),
                "at" => {
                    let at = app.on_screen(glam::Vec3::new(num(arg(1), "x")?, num(arg(2), "y")?, num(arg(3), "z")?)).ok_or("not in the picture")?;
                    app.simulate_pointer(f64::from(at[0]), f64::from(at[1]));
                    return Ok(None);
                }
                "pick" => {
                    let n = num(arg(1), "n")?;
                    let p = app.placing.as_mut().filter(|p| n < p.placer.plan.items().len()).ok_or("no such object")?;
                    p.placer.set_tool(tmf_place::Tool::Select);
                    p.placer.selected = Some(n);
                    return Ok(None);
                }
                "show" => Act::Show(num(arg(1), "n")?),
                "list" => {
                    let p = app.placing.as_ref().ok_or("no objects here")?;
                    p.placer.plan.items().iter().enumerate().for_each(|(i, o)| println!("  {i}{}: {o:?}", if p.placer.selected == Some(i) { " (selected)" } else { "" }));
                    return Ok(None);
                }
                _ => {
                    let p = app.placing.as_ref().ok_or("no objects here")?;
                    let name = rest.join(" ");
                    let tool = p.tools.list().into_iter().find(|t| format!("{:?}", t).eq_ignore_ascii_case(&name)).ok_or_else(|| format!("unknown tool {name}"))?;
                    Act::Tool(tool)
                }
            };
            app.handle_action(crate::ui::UiAction::Objects(act));
        }
        "alt-drag" => {
            let (dx, dy) = (num::<f64>(arg(0), "dx")?, num::<f64>(arg(1), "dy")?);
            let (yaw, pitch) = (app.cam.yaw, app.cam.pitch);
            app.simulate_alt_drag(dx, dy, arg(2) != Some("move"));
            println!(
                "  camera yaw {:.2} -> {:.2} deg, pitch {:.2} -> {:.2} deg",
                yaw.to_degrees(),
                app.cam.yaw.to_degrees(),
                pitch.to_degrees(),
                app.cam.pitch.to_degrees()
            );
        }
        "alt" => app.simulate_alt(match arg(0) {
            Some("on") => true,
            Some("off") => false,
            _ => return Err("alt on|off".into()),
        }),
        "button" => {
            use winit::event::MouseButton;
            let b = match arg(0) {
                Some("left") => MouseButton::Left,
                Some("right") => MouseButton::Right,
                _ => return Err("button left|right down|up".into()),
            };
            app.simulate_button(b, arg(1) == Some("down"));
        }
        "wheel" => app.simulate_wheel(num(arg(0), "lines")?),
        "alt-to" => app.simulate_pointer(num(arg(0), "x")?, num(arg(1), "y")?),
        "cam-report" => {
            let (c, size) = (&app.cam, app.window_size());
            let cam = c.camera(size.0 as f32 / size.1.max(1) as f32);
            let clip = cam.proj * cam.view * c.target.extend(1.0);
            println!(
                "  {} yaw {:.2} deg, pitch {:.2} deg, distance {:.0} m, target {:.1} {:.1} {:.1} on screen at {:.1} {:.1} of {}x{}",
                arg(0).unwrap_or("cam"),
                c.yaw.to_degrees(),
                c.pitch.to_degrees(),
                c.distance,
                c.target.x,
                c.target.y,
                c.target.z,
                (clip.x / clip.w * 0.5 + 0.5) * size.0 as f32,
                (0.5 - clip.y / clip.w * 0.5) * size.1 as f32,
                size.0,
                size.1
            );
        }
        "pipette" => {
            let n = app.state.pipette()?;
            println!("  picked {n}");
        }
        "copy" => {
            let v: Vec<i32> = (0..6).map(|i| num(arg(i), "corner")).collect::<Result<_, _>>()?;
            let n = app.state.copy_box([v[0], v[1], v[2]], [v[3], v[4], v[5]]);
            println!("  copied {n} blocks");
        }
        "paste" => {
            let n = app.state.paste()?;
            println!("  pasted {n} blocks");
        }
        "undo" | "redo" => {
            let before = (app.state.revision, app.placing.as_ref().map(|p| p.can()), app.pieces.as_ref().map(|o| o.can()));
            app.undo_step(cmd == "undo");
            if before == (app.state.revision, app.placing.as_ref().map(|p| p.can()), app.pieces.as_ref().map(|o| o.can())) {
                return Err(format!("nothing to {cmd}"));
            }
        }
        "press" | "hover" => {
            let [x, y] = spot(&rest.join(" "))?;
            if cmd == "press" {
                app.click_px(f64::from(x), f64::from(y));
            } else {
                app.simulate_pointer(f64::from(x), f64::from(y));
            }
            // The click counts in the next frame, what it changes shows in the one after it.
            return Ok(Some(Flow::Frames(3)));
        }
        "expect-button" => {
            let no = rest.last() == Some(&"no");
            let name = rest[..rest.len() - usize::from(no)].join(" ");
            if spot(&name).is_ok() == no {
                return Err(if no { format!("there is a button {name}") } else { spot(&name).unwrap_err() });
            }
        }
        "tap" => {
            use winit::keyboard::ModifiersState as M;
            let mut mods = M::empty();
            let mut name = arg(0).ok_or("tap <key>")?;
            for (word, m) in [("ctrl+", M::CONTROL), ("shift+", M::SHIFT)] {
                if let Some(n) = name.strip_prefix(word) {
                    (name, mods) = (n, mods | m);
                }
            }
            let code = key_named(name).ok_or_else(|| format!("unknown key {name}"))?;
            app.on_window_event(&winit::event::WindowEvent::ModifiersChanged(mods.into()));
            app.press_key(code);
            app.on_window_event(&winit::event::WindowEvent::ModifiersChanged(M::empty().into()));
            return Ok(Some(Flow::Frames(2)));
        }
        // A file dropped onto the window.
        "drop" => {
            app.on_window_event(&winit::event::WindowEvent::DroppedFile(rest.join(" ").into()));
            return Ok(Some(Flow::Frames(2)));
        }
        "expect-tab" => {
            let got = format!("{:?}", app.tab());
            if !arg(0).is_some_and(|w| got.eq_ignore_ascii_case(w)) {
                return Err(format!("the open group is {got}"));
            }
        }
        "expect-objects" | "expect-pieces" => {
            let n = if cmd == "expect-objects" { app.placing.as_ref().map(|p| p.placer.plan.items().len()) } else { app.pieces.as_ref().map(|o| o.pieces.list.len()) };
            let want: usize = num(arg(0), "count")?;
            if n.unwrap_or(0) != want {
                return Err(format!("{n:?}, expected {want}"));
            }
        }
        "camera" => {
            app.cam.yaw = num::<f32>(arg(0), "yaw")?.to_radians();
            app.cam.pitch = num::<f32>(arg(1), "pitch")?.to_radians();
            app.cam.distance = num(arg(2), "distance")?;
        }
        "look-cursor" => app.cam.target = crate::cell_center(&app.state, app.state.cursor.cell),
        "wait-scene" => wait_scene(app, Duration::from_secs(arg(0).map_or(Ok(60), |a| num(Some(a), "seconds"))?))?,
        "frames" => {
            app.frame_times.clear();
            return Ok(Some(Flow::Frames(num(arg(0), "n")?)));
        }
        "fps" => {
            let t = &app.frame_times;
            let n = t.len().saturating_sub(1);
            if n == 0 {
                return Err("no frames measured".into());
            }
            let sum: f32 = t[1..].iter().sum();
            let mut sorted = t[1..].to_vec();
            sorted.sort_by(f32::total_cmp);
            let p99 = sorted[(n * 99 / 100).min(n - 1)];
            println!("  {n} frames, avg {:.0} fps ({:.2} ms), p99 {:.2} ms", n as f32 / sum, sum / n as f32 * 1e3, p99 * 1e3);
        }
        "shot" => {
            let p = PathBuf::from(arg(0).ok_or("missing path")?);
            app.screenshot(&p)?;
            println!("  wrote {}", crate::state::log_path(&p));
        }
        "drive" => {
            let max_s: u32 = arg(0).map_or(Ok(60), |a| num(Some(a), "seconds"))?;
            wait_sim(app, Duration::from_secs(60))?;
            app.drive_record = true;
            if !app.try_start_drive()? {
                return Err("no simulation for the current map".into());
            }
            let d = app.drive.as_mut().ok_or("drive did not start")?;
            let t0 = Instant::now();
            match d.full_throttle(max_s * 1000)? {
                Some(t) => println!(
                    "  FINISH {t} ms ({}), checkpoints {}/{}, simulated in {:.0} ms",
                    crate::ui::format_time(u64::from(t)),
                    d.snapshot().checkpoints_collected,
                    d.snapshot().checkpoints_total,
                    t0.elapsed().as_secs_f64() * 1e3
                ),
                None => return Err(format!("no finish within {max_s} s, car at {:?}", d.snapshot().car.position)),
            }
        }
        "drive-path" => {
            // drive-path <x,z> <x,z> ...: scripted race along cell centres (see `Drive::follow_path`).
            let path = rest
                .iter()
                .map(|p| {
                    let (x, z) = p.split_once(',').ok_or("cells as x,z")?;
                    let (x, z): (i32, i32) = (x.parse().map_err(|_| "x")?, z.parse().map_err(|_| "z")?);
                    Ok(crate::cell_center(&app.state, [x, 1, z]))
                })
                .collect::<Result<Vec<_>, &str>>()?;
            wait_sim(app, Duration::from_secs(60))?;
            app.drive_record = false;
            if !app.try_start_drive()? {
                return Err("no simulation for the current map".into());
            }
            let d = app.drive.as_mut().ok_or("drive did not start")?;
            match d.follow_path(&path, 12.0, 90_000)? {
                Some(t) => println!("  FINISH {t} ms ({})", crate::ui::format_time(u64::from(t))),
                None => return Err(format!("no finish, car at {:?}", d.snapshot().car.position)),
            }
        }
        "end-drive" => app.end_drive(),
        "drive-live" => {
            wait_sim(app, Duration::from_secs(60))?;
            app.drive_record = false;
            if !app.try_start_drive()? {
                return Err("no simulation for the current map".into());
            }
            let d = app.drive.as_mut().ok_or("drive did not start")?;
            d.push(tmf_scene::Input::Switch { action: tmf_scene::InputAction::Accelerate, pressed: true })?;
        }
        "escape" => app.press_key(winit::keyboard::KeyCode::Escape),
        "editor-menu" => app.ui_flags().ok_or("no window")?.dialog = Some(crate::dialogs::Kind::Menu),
        "ask-value" => {
            if !app.gfx.as_mut().ok_or("no window")?.overlay.set_dialog_value(&rest.join(" ")) {
                return Err("no ask-string dialog open".into());
            }
        }
        "editor-sequences" => app.ui_flags().ok_or("no window")?.dialog = Some(crate::dialogs::Kind::Sequences),
        "expect-music" => {
            let got = app.state.map.challenge.music().map(|m| m.path).unwrap_or_default();
            if got != rest.join(" ") {
                return Err(format!("music is {got:?}"));
            }
        }
        "expect-comments" => {
            let want = rest.join(" ");
            if app.state.map.challenge.comments != want {
                return Err(format!("comments {:?}, expected {want:?}", app.state.map.challenge.comments));
            }
        }
        "save-name" => {
            if !app.gfx.as_mut().ok_or("no window")?.overlay.set_save_name(&rest.join(" ")) {
                return Err("save dialog not open".into());
            }
        }
        "expect-saved" => {
            let name = rest.join(" ");
            let p = crate::state::tracks_dir().ok_or("no data folder")?.join(format!("{name}.Challenge.Gbx"));
            if !p.is_file() {
                return Err(format!("{name} not saved"));
            }
            println!("  saved {name}, track name {:?}", crate::state::display_name(&app.state.map.challenge.name));
        }
        "race-click" => {
            let id = arg(0).ok_or("control id")?;
            let [x, y] = app.gfx.as_ref().and_then(|g| g.overlay.race_control_px(id)).ok_or_else(|| format!("no control {id}"))?;
            app.click_px(f64::from(x), f64::from(y));
        }
        "expect-race" => {
            let race = app.gfx.as_ref().map(|g| (g.overlay.race.menu_open(), g.overlay.race.result_open()));
            let got = match (app.drive.is_some(), race) {
                (false, _) => "none",
                (true, Some((true, _))) => "menu",
                (true, Some((_, true))) => "result",
                _ => "hud",
            };
            println!("  race interface: {got}");
            if arg(0).is_some_and(|w| w != got) {
                return Err(format!("race interface is {got}"));
            }
        }
        "build-mini" => build_mini(app, arg(0) == Some("flip"))?,
        "expect-validated" => {
            let want = arg(0) != Some("no");
            let p = &app.state.map.challenge.parameters;
            println!(
                "  validated {}, author {} gold {} silver {} bronze {}",
                app.state.is_validated(),
                p.author_time,
                p.gold,
                p.silver,
                p.bronze
            );
            if app.state.is_validated() != want {
                return Err(format!("expected validated = {want}"));
            }
        }
        "skin-tool" => {
            if !app.state.skin_tool {
                app.handle_action(crate::ui::UiAction::ToggleSkin);
            }
            app.state.pick_skin_target()?;
            let i = app.state.skin_target.ok_or("no target")?;
            let name = &app.state.map.blocks()[i].name;
            let n = app.state.skin_rules.as_ref().map_or(0, |r| r.choices(name).len());
            println!("  {name} offers {n} pictures");
        }
        "skin-pick" => {
            let i = app.state.skin_target.ok_or("no skin target")?;
            let choice = match arg(0) {
                Some("none") => None,
                Some(n) => {
                    let name = app.state.map.blocks()[i].name.clone();
                    let list = app.state.skin_rules.as_ref().map(|r| r.choices(&name)).unwrap_or_default();
                    Some(list.get(num::<usize>(Some(n), "index")?).cloned().ok_or("no such picture")?)
                }
                None => return Err("skin-pick <index|none>".into()),
            };
            app.handle_action(crate::ui::UiAction::SkinPick(choice));
        }
        "expect-skin" => {
            let want = rest.join(" ");
            let i = app.state.skin_target.ok_or("no skin target")?;
            let got = app.state.map.blocks()[i].skin.as_ref().and_then(|s| s.pack_desc.as_ref()).map(|p| p.path.clone()).unwrap_or_default();
            if got != want {
                return Err(format!("skin is {got:?}, expected {want:?}"));
            }
        }
        "ui-click" => {
            let id = arg(0).ok_or("control id")?;
            let [x, y] = app.gfx.as_ref().and_then(|g| g.overlay.mt_center(id)).ok_or_else(|| format!("no control {id}"))?;
            app.click_px(f64::from(x), f64::from(y));
        }
        "click" => app.click_px(num(arg(0), "x")?, num(arg(1), "y")?),
        "clickf" => {
            let (w, h) = app.gfx.as_ref().map(|g| g.size()).ok_or("no window")?;
            app.click_px(num::<f64>(arg(0), "x")? * f64::from(w), num::<f64>(arg(1), "y")? * f64::from(h));
        }
        "terrain" => {
            // Chooses the terrain block of the strip's first page (0 grass, 1 dirt, 2 water).
            let n: usize = num(arg(0), "type index")?;
            app.state.select_terrain(n)?;
        }
        "expect-terrain" => {
            let want: usize = num(arg(0), "count")?;
            let n = app.state.map.blocks().iter().filter(|b| app.state.cat.get(&b.name).is_some_and(|i| i.is_terrain())).count();
            println!("  {n} terrain blocks");
            if n < want {
                return Err(format!("{n} terrain blocks, expected at least {want}"));
            }
        }
        "pmove" | "pmove-tex" => {
            let (a, b) = (num(arg(0), "x")?, num(arg(1), "y")?);
            let [x, y] = if cmd == "pmove" {
                [a, b]
            } else {
                let p = app.gfx.as_ref().and_then(|g| g.overlay.painter_point([a as f32, b as f32])).ok_or("painter not open")?;
                [f64::from(p[0]), f64::from(p[1])]
            };
            app.pointer_px(x, y, None);
        }
        "pdown" => app.pointer_px(f64::NAN, f64::NAN, Some(true)),
        "pup" => app.pointer_px(f64::NAN, f64::NAN, Some(false)),
        "painter-expect" => {
            let pm = app.painter.as_ref().ok_or("painter not open")?;
            let (fx, fy): (f32, f32) = (num(arg(0), "fx")?, num(arg(1), "fy")?);
            let want: Vec<i32> = (2..5).map(|i| num(arg(i), "rgb")).collect::<Result<_, _>>()?;
            let tol: i32 = arg(5).map_or(Ok(4), |a| num(Some(a), "tol"))?;
            let got = pm.pixel_at(fx, fy);
            if (0..3).any(|i| (i32::from(got[i]) - want[i]).abs() > tol) {
                return Err(format!("pixel is {:?}, expected {want:?}", &got[..3]));
            }
        }
        "painter-wait-3d" => {
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(30) {
                app.sync_painter_stage();
                if app.painter.as_ref().is_some_and(|p| p.stage_loaded) {
                    let has_3d = app.painter.as_ref().is_some_and(|p| p.car_target.is_some());
                    println!("  painter 3D stage ready (car_target={has_3d})");
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            return Err("timed out waiting for painter 3D stage".into());
        }
        "painter-expect-nonuniform" => {
            let pm = app.painter.as_ref().ok_or("painter not open")?;
            let want: Vec<i32> = (0..3).map(|i| num(arg(i), "rgb")).collect::<Result<_, _>>()?;
            let min_px: usize = num(arg(3), "min_pixels")?;
            let flat = pm.flattened();
            let diff = flat
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| (0..3).any(|c| (i32::from(p[c]) - want[c]).abs() > 15))
                .count();
            println!("  non-uniform texels vs {want:?}: {diff}");
            if diff < min_px {
                return Err(format!("only {diff} painted texels, expected at least {min_px}"));
            }
        }
        "painter-save" => {
            let pm = app.painter.as_mut().ok_or("painter not open")?;
            pm.name = rest.join(" ");
            let p = pm.save()?;
            println!("  saved {}", crate::state::log_path(&p));
        }
        "painter-expect-saved" => {
            let pm = app.painter.as_ref().ok_or("painter not open")?;
            let p = pm.saved.clone().ok_or("nothing saved")?;
            let z = tmf_skin::SkinZip::read(&p).map_err(|e| e.to_string())?;
            let want = pm.flattened();
            let diffs: Vec<i32> = z.diffuse.data.iter().zip(&want.data).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).collect();
            let (max, mean) = (diffs.iter().max().copied().unwrap_or(0), diffs.iter().sum::<i32>() as f64 / diffs.len().max(1) as f64);
            println!("  saved skin {}x{}, texel difference to the painted one: largest {max}/255, mean {mean:.2}", z.diffuse.width, z.diffuse.height);
            if mean > 2.5 {
                return Err(format!("saved skin differs by {mean:.2} on average"));
            }
        }
        "painter-race-skin" => {
            let car = arg(0).ok_or("car")?;
            let name = arg(1).ok_or("skin name")?;
            let path = tmf_skin::own_skins_root().ok_or("no data folder")?.join(car).join(format!("{name}.zip"));
            let zip = tmf_skin::SkinZip::read(&path).map_err(|e| e.to_string())?;
            wait_sim(app, Duration::from_secs(60))?;
            if !app.try_start_drive()? {
                return Err("no simulation for the current map".into());
            }
            if let Some(g) = app.gfx.as_mut() {
                g.set_car_skin(&zip.diffuse);
            }
            println!("  applied saved skin {}", crate::state::log_path(&path));
        }
        "type" => app.gfx.as_mut().ok_or("no window")?.overlay.type_text(&rest.join(" ")),
        "mouse" => {
            app.mouse_to([num(arg(0), "x")?, num(arg(1), "y")?]);
            println!("  cursor {:?}", app.state.cursor.cell);
        }
        "latency" => {
            let mut l = app.latencies.clone();
            if l.is_empty() {
                return Err("no edits measured".into());
            }
            l.sort_by(f64::total_cmp);
            let avg = l.iter().sum::<f64>() / l.len() as f64;
            println!("  edit->frame: {} edits, avg {avg:.1} ms, median {:.1} ms, max {:.1} ms", l.len(), l[l.len() / 2], l[l.len() - 1]);
        }
        "wait-cache" => {
            let timeout = Duration::from_secs(arg(0).map_or(Ok(600), |a| num(Some(a), "seconds"))?);
            let t0 = Instant::now();
            loop {
                app.sync_scene();
                if app.meshes.pending() == 0 {
                    break;
                }
                if t0.elapsed() > timeout {
                    return Err(format!("{} block meshes still loading", app.meshes.pending()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            println!("  block mesh cache: {} models after {:.1} s", app.meshes.len(), t0.elapsed().as_secs_f64());
        }
        "action" => {
            use crate::ui::UiAction as A;
            let a = match arg(0) {
                Some("underground") => A::Underground,
                Some("freelook") => A::Freelook,
                Some("zoom-in") => A::Zoom(0.8),
                Some("zoom-out") => A::Zoom(1.25),
                Some("validate") => A::Validate,
                Some("test") => A::TestDrive,
                Some("toggle-test") => A::ToggleTestMode,
                _ => return Err("action underground|freelook|zoom-in|zoom-out|validate|test|toggle-test".into()),
            };
            app.handle_action(a);
        }
        "compute-shadows" => {
            app.handle_action(crate::ui::UiAction::ComputeShadows);
            app.ui_flags().ok_or("no window")?.dialog = Some(crate::dialogs::Kind::Wait);
        }
        "wait-shadows" => {
            let timeout = Duration::from_secs(arg(0).map_or(Ok(120), |a| num(Some(a), "seconds"))?);
            let t0 = Instant::now();
            while app.lit.is_none() {
                app.pump_sim(None);
                app.pump_shadows();
                if app.ui_flags().is_some_and(|f| f.dialog == Some(crate::dialogs::Kind::ShadowsOff)) {
                    return Err("shadow computation failed (see the log line)".into());
                }
                if t0.elapsed() > timeout {
                    return Err(format!("no lightmap after {:.0} s", timeout.as_secs_f64()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        "expect-lit" => {
            if app.lit.is_none() {
                return Err("the lit scene is not shown".into());
            }
        }
        "panel" => {
            let which = arg(0).ok_or("panel objectives|menu|help|quit|pad|off")?;
            let f = app.ui_flags().ok_or("no window")?;
            use crate::dialogs::Kind;
            f.objectives = which == "objectives";
            f.camera_pad = which == "pad";
            f.dialog = match which {
                "menu" => Some(Kind::Menu),
                "help" => Some(Kind::Help),
                "quit" => Some(Kind::Quit),
                _ => None,
            };
        }
        "medals" => {
            app.state.set_medals(num(arg(0), "gold")?, num(arg(1), "silver")?, num(arg(2), "bronze")?)?;
        }
        "cost" => {
            let cat = app.state.cat.clone();
            let keep = |b: &tmf_editor::Block| cat.get(&b.name).is_some_and(|i| !i.is_terrain());
            let bl = app.state.map.blocks();
            let v = app.meshes.track_cost(bl, keep, |p| p.mesh.vertices.len() as u64);
            let t = app.meshes.track_cost(bl, keep, |p| p.mesh.indices.len() as u64 / 3);
            let n = bl.iter().filter(|b| keep(b)).count();
            println!("  cost verts {v:?} tris {t:?} blocks {n} (file: {})", app.state.map.challenge.info.cost);
        }
        "counts" => {
            use std::io::Write;
            let mut m: std::collections::BTreeMap<String, (u32, i64, i64, i64)> = Default::default();
            for b in app.state.map.blocks() {
                let k = crate::blockmesh::Key::of(b);
                let (v, t, p) = match app.meshes.get(&k) {
                    crate::blockmesh::State::Ready(model) => (
                        model.parts.iter().map(|p| p.mesh.vertices.len() as i64).sum(),
                        model.parts.iter().map(|p| p.mesh.indices.len() as i64 / 3).sum(),
                        model.parts.len() as i64,
                    ),
                    _ => (-1, -1, -1),
                };
                let e = m.entry(format!("{}|{}|{}", k.name, k.variant, k.ground)).or_insert((0, v, t, p));
                e.0 += 1;
            }
            let line = m.iter().map(|(k, (c, v, t, p))| format!("{k}={c}:{v}:{t}:{p}")).collect::<Vec<_>>().join(",");
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(arg(0).ok_or("file")?).map_err(|e| e.to_string())?;
            writeln!(f, "{};{};{}", app.state.map.challenge.info.cost, app.state.map.challenge.environment(), line).map_err(|e| e.to_string())?;
        }
        "vertcounts" => {
            let mut out = String::new();
            for k in crate::blockmesh::all_keys(&app.state.cat) {
                if let crate::blockmesh::State::Ready(m) = app.meshes.get(&k) {
                    let v: usize = m.parts.iter().map(|p| p.mesh.vertices.len()).sum();
                    let t: usize = m.parts.iter().map(|p| p.mesh.indices.len() / 3).sum();
                    out += &format!("{};{};{};{v};{t};{}
", k.name, k.variant, k.ground, m.parts.len());
                }
            }
            std::fs::write(arg(0).ok_or("file")?, out).map_err(|e| e.to_string())?;
        }
        "expect-slot" => {
            let want: usize = num(arg(0), "slot")?;
            let got = app.state.simple_slot().map(|i| i + 1);
            if got != Some(want) {
                return Err(format!("slot {got:?} chosen, expected {want}"));
            }
        }
        "expect-thumbnail" => {
            let t = app.state.map.challenge.thumbnail.as_ref().ok_or("no thumbnail")?;
            let img = image::load_from_memory(&t.jpeg).map_err(|e| e.to_string())?;
            println!("  thumbnail {}x{}, {} bytes", img.width(), img.height(), t.jpeg.len());
            if (img.width(), img.height()) != (256, 256) {
                return Err("thumbnail is not 256x256".into());
            }
            if let Some(p) = arg(0) {
                std::fs::write(p, &t.jpeg).map_err(|e| e.to_string())?;
            }
        }
        "slot" => {
            let n = num::<usize>(arg(0), "slot")?.saturating_sub(1);
            if app.state.puzzle.is_some() {
                app.handle_action(crate::ui::UiAction::PuzzleSlot(n));
                return Ok(None);
            }
            if app.state.simple.is_none() {
                return Err("slot needs --simple or a puzzle track".into());
            }
            app.handle_action(crate::ui::UiAction::SimpleSlot(n));
        }
        "folder-up" => app.state.toolbar.up(),
        "folder-open" => {
            // folder-open <category> [<sub-folder path>]: opens a level of the block strip by name.
            let tb = &mut app.state.toolbar;
            let c = tb.categories.iter().position(|c| Some(c.name.as_str()) == arg(0)).ok_or("no such category")?;
            tb.select_category(c);
            if let Some(f) = arg(1) {
                let i = tb.categories[c].folders.iter().position(|x| x.path.trim_end_matches('/') == f).ok_or("no such folder")?;
                tb.select_folder(i);
            }
            let names: Vec<String> = tb.categories.iter().map(|c| c.name.clone()).collect();
            println!("  categories {names:?}");
        }
        "grid" => app.show_grid = arg(0) != Some("off"),
        "rename" => app.handle_action(crate::ui::UiAction::Rename(rest.join(" "))),
        "expect-blocks" => {
            let (want, n): (usize, usize) = (num(arg(0), "count")?, app.state.map.blocks().len());
            if n != want {
                return Err(format!("{n} blocks, expected {want}"));
            }
        }
        "expect-grid" => {
            if app.show_grid != (arg(0) == Some("on")) {
                return Err(format!("helpers shown: {}", app.show_grid));
            }
        }
        "expect-complete" => {
            if !app.state.map.is_complete(&app.state.cat) {
                return Err(format!("incomplete: {:?}", app.state.map.completeness(&app.state.cat)));
            }
        }
        "painter-mark" => {
            let pm = app.painter.as_ref().ok_or("painter not open")?;
            MARK.with(|m| *m.borrow_mut() = Some(pm.flattened()));
        }
        "painter-report" => {
            let pm = app.painter.as_ref().ok_or("painter not open")?;
            let now = pm.flattened();
            let (mut n, mut sx, mut sy) = (0u64, 0f64, 0f64);
            MARK.with(|m| {
                if let Some(old) = m.borrow().as_ref().filter(|o| o.data.len() == now.data.len()) {
                    for (i, (a, b)) in now.data.chunks_exact(4).zip(old.data.chunks_exact(4)).enumerate() {
                        if a != b {
                            n += 1;
                            sx += (i as u32 % now.width) as f64 / f64::from(now.width);
                            sy += (i as u32 / now.width) as f64 / f64::from(now.height);
                        }
                    }
                }
            });
            let c = if n > 0 { format!("{:.3} {:.3}", sx / n as f64, sy / n as f64) } else { "none".into() };
            println!("  {} painter-report: changed texels {n} centroid {c} hover uv {:?}", arg(0).unwrap_or(""), pm.hover_uv());
        }
        "wait-file" => {
            let p = PathBuf::from(arg(0).ok_or("missing path")?);
            if !p.exists() {
                return Ok(Some(Flow::Again));
            }
            let _ = std::fs::remove_file(&p);
        }
        "report" => {
            let dialog = app.gfx.as_ref().and_then(|g| g.overlay.view.dialog);
            println!(
                "  {} report: blocks {} cursor {:?} plane_y {} dialog {:?} drive {} painter {} area {} cells {}",
                arg(0).unwrap_or(""),
                app.state.map.blocks().len(),
                app.state.cursor.cell,
                app.plane_y,
                dialog,
                app.drive.is_some(),
                app.painter.is_some(),
                app.state.area.is_some(),
                app.state.map.blocks().iter().take(60).map(|b| format!("{}@{},{},{}", b.name.trim_start_matches("Stadium"), b.pos[0], b.pos[1], b.pos[2])).collect::<Vec<_>>().join(" ")
            );
        }
        "quit" => return Ok(Some(Flow::Quit)),
        "wait-film" if app.filming() => return Ok(Some(Flow::Again)),
        "wait-film" => {
            app.take_film_result().ok_or("no video was made")??;
        }
        "replay-film" => {
            let mut p = tmf_video::VideoParams::default();
            for (id, v) in ["EntryResX", "EntryResY", "EntryFps"].into_iter().zip(rest.iter().skip(3)) {
                p.set_entry(id, num(Some(*v), "number")?);
            }
            let range = (num(arg(1), "from")?, num(arg(2), "to")?);
            let out = PathBuf::from(arg(0).ok_or("missing path")?);
            app.shoot_video(p, &tmf_video::VideoPrefs::default(), Some(out), Some(range))?;
        }
        c if c == "wait-ghost" || c.starts_with("replay-") || c.starts_with("mt-") => replay_command(app, c, &rest)?,
        c if c.starts_with("own-") => crate::script_pieces::run(app, c, &rest)?,
        other => return Err(format!("unknown command {other}")),
    }
    Ok(None)
}

/// Places the environment's start and finish next to each other on the first spot where both fit
/// on level terrain; leaves the cursor two cells beside the start.
fn build_mini(app: &mut App, flip_finish: bool) -> Result<(), String> {
    use tmf_editor::catalog::WaypointType;
    use tmf_editor::challenge::Dir;
    let st = &mut app.state;
    let pick = |w: WaypointType| {
        st.cat.blocks.values().filter(|i| i.waypoint == w && i.has_ground()).map(|i| i.name.clone()).min()
    };
    let start = pick(WaypointType::Start).ok_or("no start block")?;
    let finish = pick(WaypointType::Finish).ok_or("no finish block")?;
    let heights = st.map.terrain_heights(&st.cat);
    let base = st.ground_y;
    let h = |x: i32, z: i32| heights.get(&(x, z)).copied().unwrap_or(base);
    let size = st.size();
    let mid = [size[0] / 2, size[2] / 2];
    let mut spots: Vec<[i32; 2]> = (2..size[2] - 2).flat_map(|z| (2..size[0] - 4).map(move |x| [x, z])).collect();
    spots.sort_by_key(|p| (p[0] - mid[0]).abs() + (p[1] - mid[1]).abs());
    for [x, z] in spots {
        let y0 = h(x, z);
        if (-1..3).any(|d| h(x + d, z) != y0) {
            continue;
        }
        for y in [y0, y0 - 1] {
            st.cursor.dir = Dir::West;
            st.toolbar.select_name(&start);
            st.set_cursor([x, y, z]);
            if st.place().is_err() {
                continue;
            }
            st.toolbar.select_name(&finish);
            if flip_finish {
                st.rotate(2);
            }
            st.set_cursor([x + 1, y, z]);
            if st.place().is_ok() {
                st.set_cursor([x, y, z + 2]);
                println!("  built {start} + {finish} at [{x}, {y}, {z}]");
                return Ok(());
            }
            st.undo();
        }
    }
    Err("no free level spot for start and finish".into())
}


fn on_off(a: Option<&&str>) -> Result<bool, String> {
    match a.copied() {
        None | Some("on") => Ok(true),
        Some("off") => Ok(false),
        Some(x) => Err(format!("expected on|off, got {x}")),
    }
}

fn replay_command(app: &mut App, cmd: &str, rest: &[&str]) -> Result<(), String> {
    use tmf_media::edit::BlockKind;
    if cmd == "wait-ghost" {
        let timeout = Duration::from_secs(rest.first().map_or(Ok(120), |a| a.parse::<u64>().map_err(|_| "bad seconds"))?);
        let t0 = Instant::now();
        app.request_sim();
        loop {
            app.sync_scene();
            app.pump_sim(Some(Duration::from_millis(20)));
            let car = app.car_model.is_some();
            let rm = app.replay.as_mut().ok_or("not in replay mode")?;
            rm.poll();
            if rm.ghost.is_some() && car {
                println!("  {}", rm.load_note);
                return Ok(());
            }
            if !rm.loading() && rm.ghost.is_none() {
                return Err(rm.load_note.clone());
            }
            if let Some(e) = &app.sim_error {
                return Err(format!("car model: {e}"));
            }
            if t0.elapsed() > timeout {
                return Err(format!("ghost or car not ready after {} s", timeout.as_secs()));
            }
        }
    }
    let rm = app.replay.as_mut().ok_or("not in replay mode")?;
    let arg = |i: usize| rest.get(i).copied();
    match cmd {
        "replay-time" => rm.t = num(arg(0), "seconds")?,
        "replay-tries" => println!("  {} attempts joined", rm.import_tries_now(num(arg(0), "count")?)),
        "replay-play" => rm.playing = on_off(rest.first())?,
        "replay-preview" => rm.preview_camera = on_off(rest.first())?,
        "replay-follow" => rm.follow_car = on_off(rest.first())?,
        "replay-select" => {
            let (t, b): (usize, usize) = (num(arg(0), "track")?, num(arg(1), "block")?);
            if rm.clip.tracks.get(t).is_none_or(|x| b >= x.blocks.len()) {
                return Err("no such block".into());
            }
            rm.selected = Some((t, b));
            rm.track_sel = t;
        }
        "replay-track" => rm.add_track(),
        "replay-add" => {
            let name = arg(0).ok_or("missing block kind")?;
            let kind = BlockKind::ALL
                .iter()
                .find(|k| k.name().replace(' ', "-").eq_ignore_ascii_case(name))
                .copied()
                .ok_or_else(|| format!("unknown kind {name}; one of {}", BlockKind::ALL.map(|k| k.name().replace(' ', "-")).join(", ")))?;
            if let Some(a) = arg(1) {
                rm.t = a.parse().map_err(|_| "bad start")?;
            }
            rm.add_block(kind);
            if let (Some(len), Some((t, b))) = (arg(2), rm.selected) {
                let len: f32 = len.parse().map_err(|_| "bad length")?;
                if let Some(blk) = rm.clip.tracks.get_mut(t).and_then(|x| x.blocks.get_mut(b)) {
                    let (a, _) = blk.range();
                    tmf_media::edit::retime(blk, a, a + len);
                }
            }
        }
        "replay-text" => {
            let (t, b) = rm.selected.ok_or("nothing selected")?;
            match rm.clip.tracks.get_mut(t).and_then(|x| x.blocks.get_mut(b)) {
                Some(tmf_gbx::mediatracker::Block::Text { text, .. }) => *text = rest.join(" "),
                _ => return Err("the selected block is not a text block".into()),
            }
        }
        // ButInsertKey: into the chosen track's block under the cursor.
        "replay-key" => {
            let tr = rm.track_sel;
            rm.insert_key(tr).ok_or("no key inserted")?;
        }
        "replay-intro" => rm.use_track_intro(),
        "replay-clear" => rm.clear_clip(),
        "replay-delete" => rm.delete_selected(),
        "replay-move" => {
            let dt: f32 = num(arg(0), "seconds")?;
            let (t, b) = rm.selected.ok_or("nothing selected")?;
            if let Some(i) = tmf_media::edit::move_block(&mut rm.clip, t, b, dt) {
                rm.selected = Some((t, i));
            }
        }
        "replay-undo" => rm.undo(),
        "replay-redo" => rm.redo(),
        "replay-save" => {
            let p = rm.save()?;
            println!("  saved {}", crate::state::log_path(&p));
        }
        "replay-info" => {
            for t in tmf_media::overview::tracks(&rm.clip) {
                println!("  track \"{}\"{}", t.name, if t.keep_playing { " (keep)" } else { "" });
                for b in &t.blocks {
                    println!("    {} {:.2}..{:.2} s, {} keys {}", b.kind, b.start, b.end, b.keys, b.detail);
                }
            }
        }
        "replay-expect-time" => {
            let (t, tol): (f32, f32) = (num(arg(0), "seconds")?, rest.get(1).map_or(Ok(0.05), |a| a.parse().map_err(|_| "bad tolerance"))?);
            if (rm.t - t).abs() > tol {
                return Err(format!("playhead at {:.3} s, expected {t}", rm.t));
            }
        }
        "replay-expect-selected" => {
            let (t, b): (usize, usize) = (num(arg(0), "track")?, num(arg(1), "block")?);
            if rm.selected != Some((t, b)) {
                return Err(format!("selected {:?}", rm.selected));
            }
        }
        "mt-click" | "mt-set" | "mt-menu" | "mt-where" => {
            // `#` starts a comment in scripts: grid cards are written `GridContainer.3`.
            let id = rest.first().copied().ok_or("control id")?.replace('.', "#");
            let id = id.as_str();
            let g = app.gfx.as_mut().ok_or("no window")?;
            match cmd {
                "mt-click" => {
                    let [x, y] = g.overlay.mt_center(id).ok_or_else(|| format!("no control {id}"))?;
                    app.click_px(f64::from(x), f64::from(y));
                }
                // For tests that click with real window messages.
                "mt-where" => {
                    let [x, y] = g.overlay.mt_center(id).ok_or_else(|| format!("no control {id}"))?;
                    println!("  where {id} {} {}", x.round(), y.round());
                }
                "mt-set" => {
                    let text = rest[1..].join(" ");
                    if !g.overlay.mt_set(rm, id, &text) {
                        return Err("MediaTracker interface not loaded".into());
                    }
                }
                _ => g.overlay.mt_pick_block(num(Some(id), "index")?),
            }
        }
        "replay-expect-clip" => {
            let (tracks, blocks): (usize, usize) = (num(arg(0), "tracks")?, num(arg(1), "blocks")?);
            let n = rm.clip.tracks.iter().map(|t| t.blocks.len()).sum::<usize>();
            if rm.clip.tracks.len() != tracks || n != blocks {
                return Err(format!("clip has {} tracks, {n} blocks", rm.clip.tracks.len()));
            }
        }
        other => return Err(format!("unknown command {other}")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let r = Runner::from_text("# head\n\nnew Track # name\n  place  \n");
        assert_eq!(r.lines, ["new Track", "place"]);
    }
}
