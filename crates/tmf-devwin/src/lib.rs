//! Window placement: automated runs open on the right-hand monitor without focus so they never cover
//! the user's main screen. Override with `TMF_WINDOW=primary|right|left|default`.
//! Any process started from Claude Code (`CLAUDECODE` set) counts as automated, whatever its flags.

mod console;
pub use console::attach_parent_console;

use winit::dpi::{PhysicalPosition, PhysicalSize, Size};
use winit::event_loop::ActiveEventLoop;
use winit::monitor::MonitorHandle;
use winit::window::WindowAttributes;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Default,
    Primary,
    Right,
    Left,
}

pub fn is_agent_run() -> bool {
    std::env::var_os("CLAUDECODE").is_some()
}

pub fn placement(automated: bool) -> Placement {
    let automated = automated || is_agent_run();
    match std::env::var("TMF_WINDOW").ok().as_deref().map(str::trim) {
        Some("primary") => Placement::Primary,
        Some("right") => Placement::Right,
        Some("left") => Placement::Left,
        Some("default") => Placement::Default,
        _ if automated => Placement::Right,
        _ => Placement::Default,
    }
}

pub fn place(el: &ActiveEventLoop, attrs: WindowAttributes, automated: bool) -> WindowAttributes {
    let automated = automated || is_agent_run();
    let attrs = if automated { attrs.with_active(false).with_fullscreen(None).with_maximized(false) } else { attrs };
    let monitor = match placement(automated) {
        // The game window opens centred on the main screen, never at the OS default position.
        Placement::Default => {
            return match el.primary_monitor().or_else(|| el.available_monitors().next()) {
                Some(m) => center(attrs, &m),
                None => attrs,
            };
        }
        Placement::Primary => el.primary_monitor(),
        Placement::Right => el.available_monitors().max_by_key(|m| m.position().x + m.size().width as i32),
        Placement::Left => el.available_monitors().min_by_key(|m| m.position().x),
    };
    match monitor {
        Some(m) => fit(attrs, &m),
        None => attrs,
    }
}

// The right monitor is portrait (1080x1920), so shrink the requested size while keeping its aspect ratio.
fn fit(attrs: WindowAttributes, m: &MonitorHandle) -> WindowAttributes {
    let want: PhysicalSize<u32> = match attrs.inner_size {
        Some(Size::Physical(s)) => s,
        Some(Size::Logical(s)) => s.to_physical(m.scale_factor()),
        None => PhysicalSize::new(1280, 720),
    };
    let (mw, mh) = (m.size().width.saturating_sub(80).max(320), m.size().height.saturating_sub(120).max(240));
    let k = (mw as f64 / want.width as f64).min(mh as f64 / want.height as f64).min(1.0);
    let size = PhysicalSize::new((want.width as f64 * k) as u32, (want.height as f64 * k) as u32);
    let pos = PhysicalPosition::new(m.position().x + 40, m.position().y + 60);
    attrs.with_inner_size(size).with_position(pos)
}

// Leaves room for the title bar and taskbar so a window at the monitor's full resolution stays fully visible.
fn center(attrs: WindowAttributes, m: &MonitorHandle) -> WindowAttributes {
    if attrs.fullscreen.is_some() {
        return attrs;
    }
    let want: PhysicalSize<u32> = match attrs.inner_size {
        Some(Size::Physical(s)) => s,
        Some(Size::Logical(s)) => s.to_physical(m.scale_factor()),
        None => PhysicalSize::new(1280, 720),
    };
    let (mw, mh) = (m.size().width.max(320), m.size().height.saturating_sub(100).max(240));
    let k = (mw as f64 / want.width as f64).min(mh as f64 / want.height as f64).min(1.0);
    let size = PhysicalSize::new((want.width as f64 * k) as u32, (want.height as f64 * k) as u32);
    let x = m.position().x + (m.size().width.saturating_sub(size.width) / 2) as i32;
    let y = m.position().y + (mh.saturating_sub(size.height) / 2) as i32;
    attrs.with_inner_size(size).with_position(PhysicalPosition::new(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automated_runs_default_to_right() {
        if std::env::var("TMF_WINDOW").is_err() && !is_agent_run() {
            assert_eq!(placement(true), Placement::Right);
            assert_eq!(placement(false), Placement::Default);
        }
    }
}
