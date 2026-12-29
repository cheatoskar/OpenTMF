//! Standalone editor: window and command line around the library's [`App`].

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use tmf_editor_app::{App, Args, Status, environment_id};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

fn parse_args() -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut val = || it.next().ok_or(format!("{k} needs a value"));
        match k.as_str() {
            "--open" => a.open = Some(val()?.into()),
            "--new" => {
                let v = val()?;
                a.new_env = Some(environment_id(&v).ok_or_else(|| format!("--new: unknown environment {v}"))?);
            }
            "--simple" => a.simple = true,
            "--opentmf" => a.objects = tmf_editor_app::placing::Tools::ALL,
            // The add-ons by the names of their modes, separated by commas; an empty list for none.
            "--opentmf-with" => {
                let list = val()?;
                a.objects = tmf_editor_app::placing::Tools::unlocked(|m| list.split(',').any(|w| w == m));
            }
            "--solo-puzzle" => a.solo_puzzle = true,
            "--name" => a.name = val()?,
            "--author" => a.author = Some(val()?),
            "--decoration" => {
                let v = val()?;
                if !["Sunrise", "Day", "Sunset", "Night"].contains(&v.as_str()) {
                    return Err(format!("--decoration: Sunrise, Day, Sunset or Night, got {v}"));
                }
                a.decoration = Some(v);
            }
            "--open-ground" => {
                a.open_ground = Some(tmf_editor_app::open_ground(&val()?)?);
            }
            "--mod" => a.mod_pack = Some(val()?),
            "--script" => a.script = Some(val()?.into()),
            "--packs" => a.packs = Some(val()?.into()),
            "--replay" => a.replay = Some(val()?.into()),
            "--painter" => {
                let v = val()?;
                a.painter = Some(environment_id(&v).ok_or_else(|| format!("--painter: unknown environment {v}"))?);
            }
            "--painter-skin" => a.painter_skin = Some(val()?.into()),
            "--msaa" => a.msaa = val()?.parse().map_err(|e| format!("--msaa: {e}"))?,
            "--size" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or("--size WxH")?;
                a.size = (w.parse().map_err(|_| "--size WxH")?, h.parse().map_err(|_| "--size WxH")?);
            }
            "--no-vsync" => a.vsync = false,
            "-h" | "--help" => {
                println!(
                    "tmf-editor-app [--simple] [--solo-puzzle] [--new <environment> [--decoration <mood>] [--open-ground <cells>] [--mod <Skins\\Env\\Mod\\x.zip>] | --open <map>] [--name <name>] [--replay <file> | --painter <environment> [--painter-skin <zip>]] [--script <file>] [--packs <dir>] [--size WxH] [--msaa N] [--no-vsync]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if a.replay.is_some() && (a.open.is_some() || a.new_env.is_some()) {
        return Err("--replay excludes --new and --open".into());
    }
    if a.painter.is_some() && (a.replay.is_some() || a.open.is_some() || a.new_env.is_some()) {
        return Err("--painter excludes --replay, --new and --open".into());
    }
    if a.open.is_some() && a.new_env.is_some() {
        return Err("--new and --open exclude each other".into());
    }
    Ok(a)
}

/// Frame cap without vsync, as tmf-client's `MENU_FPS_LIMIT` for its menus and the editor.
const FPS_LIMIT: u32 = 144;

struct Standalone {
    app: App,
    size: (u32, u32),
    automated: bool,
    vsync: bool,
    next_frame: Instant,
}

impl ApplicationHandler for Standalone {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.app.has_gpu() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("TMNF-Rust track editor")
            .with_inner_size(winit::dpi::PhysicalSize::new(self.size.0, self.size.1));
        let window = match el.create_window(tmf_devwin::place(el, attrs, self.automated)) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                eprintln!("window: {e}");
                el.exit();
                return;
            }
        };
        // Measurement (`TMF_MEASURE_SIZE=1`, as in tmf-client): keep the `--size` that `place` shrank to the portrait
        // monitor; the part past its edge stays off screen.
        if std::env::var_os("TMF_MEASURE_SIZE").is_some() {
            let _ = window.request_inner_size(winit::dpi::PhysicalSize::new(self.size.0, self.size.1));
        }
        if let Err(e) = self.app.attach_window(window) {
            eprintln!("graphics: {e}");
            self.app.exit_code = 1;
            el.exit();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if self.app.on_window_event(&event) == Status::Exit {
            el.exit();
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(w) = self.app.window() else { return };
        if self.vsync {
            w.request_redraw();
            return;
        }
        let now = Instant::now();
        if now >= self.next_frame {
            let period = Duration::from_secs_f64(1.0 / f64::from(FPS_LIMIT));
            // Behind by more than a frame (a slow frame): restart the schedule instead of catching up.
            self.next_frame = (self.next_frame + period).max(now);
            el.set_control_flow(ControlFlow::Poll);
            w.request_redraw();
        } else {
            el.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
        }
    }
}

fn main() {
    tmf_devwin::attach_parent_console();
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let (size, automated, vsync) = (args.size, args.script.is_some(), args.vsync);
    let app = match App::new(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let el = match EventLoop::new() {
        Ok(el) => el,
        Err(e) => {
            eprintln!("event loop: {e}");
            std::process::exit(1);
        }
    };
    el.set_control_flow(ControlFlow::Poll);
    let mut host = Standalone { app, size, automated, vsync, next_frame: Instant::now() };
    if let Err(e) = el.run_app(&mut host) {
        eprintln!("{e}");
        host.app.exit_code = 1;
    }
    exit(host.app.exit_code);
}

/// Ends the process without the C++ static destructors: the loader threads (block meshes, preview) are detached and may
/// still be inside ForeverValidator or the graphics driver. Windows ends them before it runs any destructor, Unix does
/// not, and the destructors then free what the threads still use (#21).
fn exit(code: i32) -> ! {
    #[cfg(unix)]
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        // SAFETY: `_exit` has no preconditions; nothing has to run after it.
        unsafe { libc::_exit(code) }
    }
    #[cfg(not(unix))]
    std::process::exit(code)
}
