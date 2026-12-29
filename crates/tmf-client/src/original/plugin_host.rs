//! There is no plugin host: no foreign library and no script is ever looked for or loaded.

use std::path::Path;
use std::time::Instant;

use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;

use crate::App;

#[derive(Default)]
pub struct PluginHost;

impl PluginHost {
    pub fn start(_: Option<&Path>, _safe_mode: bool, _automated: bool) -> PluginHost {
        PluginHost
    }

    pub fn own_cursor(&self) -> bool {
        false
    }

    pub fn menu_open(&self) -> bool {
        false
    }

    pub fn menu_takes_input(&self) -> bool {
        false
    }

    pub fn menu_blurs(&self) -> bool {
        false
    }

    pub fn can_open_menu(&self) -> bool {
        false
    }

    pub fn open_menu(&mut self) {}

    pub fn window_event(&mut self, _: &WindowEvent) -> bool {
        false
    }
}

pub fn remember_replay_inputs(_: &Path, _: impl IntoIterator<Item = (i32, u8, u8, i32)>) {}

pub fn replay_saved(_: &Path) {}

pub fn remember_run_inputs(_: &[(u64, tmf_scene::Input)]) {}

pub fn remember_run_replay(_: Option<&[u8]>) {}

impl App {
    pub(crate) fn poll_plugin_controls(&mut self, _: &ActiveEventLoop) {}

    pub(crate) fn plugin_frame(&mut self, _: Instant) {}
}
