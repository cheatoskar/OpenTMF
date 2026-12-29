//! Scripted runs of plugins; there are none.

use winit::event_loop::ActiveEventLoop;

use crate::App;

pub enum PluginScript {}

impl PluginScript {
    pub fn from_env(_automated: bool) -> Option<PluginScript> {
        None
    }
}

impl App {
    pub(crate) fn run_plugin_script(&mut self, _: &ActiveEventLoop) {}
}
