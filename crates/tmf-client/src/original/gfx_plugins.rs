//! There are no plugins: every frame goes straight to the window.

use super::Gfx;

impl Gfx {
    pub(super) fn raw_view(&self, _: &wgpu::Texture) -> Option<wgpu::TextureView> {
        None
    }

    pub(super) fn begin_plugin_view(&mut self, _scene: bool, _raw: bool) -> Option<(wgpu::Texture, wgpu::TextureView)> {
        None
    }

    pub(super) fn shoot_plugin_views(&mut self, _: &mut wgpu::CommandEncoder) {}

    pub(super) fn end_plugin_view(&self, _: &mut wgpu::CommandEncoder, _own: bool, _window: &wgpu::TextureView, _raw: Option<&wgpu::TextureView>) {}

    pub(super) fn poll_plugin_times(&mut self) {}

    pub(super) fn note_plugin_times(&mut self, _: &tmf_render::GpuTimings) {}
}
