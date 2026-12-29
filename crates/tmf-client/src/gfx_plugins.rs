//! The plugin host's part of a frame: its ImGui over everything, the pictures and GPU times plugins ask for.

use super::Gfx;

impl Gfx {
    /// The plugin host's painter, created on first use.
    pub fn plugin_painter(&mut self) -> &mut crate::plugin_gfx::ImGuiPainter {
        let (device, queue, format) = (&self.device, &self.queue, self.config.format);
        self.plugins.get_or_insert_with(|| crate::plugin_gfx::ImGuiPainter::new(device, queue, format))
    }

    /// Creates what the plugin host needs beside the painter, so that opening its menu compiles nothing.
    pub fn plugin_view(&mut self) -> &mut crate::plugin_view::PluginView {
        if self.plugin_view.is_none() {
            self.allow_raw_views();
        }
        let (device, queue, format) = (&self.device, &self.queue, self.config.format);
        self.plugin_view.get_or_insert_with(|| {
            tmf_plugins::gfx::set_gpu_times_supported(device.features().contains(wgpu::Features::TIMESTAMP_QUERY));
            crate::plugin_view::PluginView::new(device, queue, format)
        })
    }

    /// Lets the swapchain images be drawn on without the sRGB conversion, for the plugin ImGui. Vulkan on Android cannot:
    /// there the frame goes through the plugin view's own target while plugins draw.
    fn allow_raw_views(&mut self) {
        let plain = self.config.format.remove_srgb_suffix();
        // `TMF_NO_RAW_VIEWS=1`: the way without them on any device, for tests.
        let can = self.adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS)
            && std::env::var_os("TMF_NO_RAW_VIEWS").is_none();
        if can && plain != self.config.format && !self.config.view_formats.contains(&plain) {
            self.pending = None;
            self.config.view_formats.push(plain);
            self.configure();
        }
    }

    /// The window's image (or a screenshot's, made with the same `view_formats`) without the sRGB conversion.
    pub(super) fn raw_view(&self, tex: &wgpu::Texture) -> Option<wgpu::TextureView> {
        let plain = self.config.format.remove_srgb_suffix();
        (plain == self.config.format || self.config.view_formats.contains(&plain))
            .then(|| tex.create_view(&wgpu::TextureViewDescriptor { format: Some(plain), ..Default::default() }))
    }

    /// `Some`: the frame goes into this target first and [`Self::end_plugin_view`] brings it to the window.
    /// `scene`: the frame shows the 3D view. `raw`: the window has a [`Self::raw_view`].
    pub(super) fn begin_plugin_view(&mut self, scene: bool, raw: bool) -> Option<(wgpu::Texture, wgpu::TextureView)> {
        let size = (self.config.width, self.config.height);
        let pv = self.plugin_view.as_mut()?;
        if !scene {
            for r in tmf_plugins::gfx::take_view_requests() {
                tmf_plugins::gfx::finish_view(r.id, Err(tmf_plugins::abi::ERR_WRONG_STATE));
            }
        }
        let painter = self.plugins.as_mut().filter(|p| p.draws());
        let blur = painter.as_ref().is_some_and(|p| p.wants_blur());
        if !blur && (raw || painter.is_none()) && !tmf_plugins::gfx::view_wanted() {
            pv.idle();
            return None;
        }
        let target = pv.begin(size);
        if !blur {
            pv.drop_glass();
        } else if let Some(p) = painter
            && let Some(blurred) = pv.ensure_glass()
        {
            p.set_view(tmf_plugins::gfx::MENU_BLUR_TEXTURE, &blurred);
        }
        Some(target)
    }

    /// The 3D view is drawn, menus and HUD are not: pictures for plugins.
    pub(super) fn shoot_plugin_views(&mut self, enc: &mut wgpu::CommandEncoder) {
        if let Some(pv) = self.plugin_view.as_mut() {
            for r in tmf_plugins::gfx::take_view_requests() {
                pv.shoot(enc, r);
            }
        }
    }

    /// End of a frame, after its submit: finished pictures to their plugins.
    pub fn deliver_plugin_views(&mut self) {
        if let Some(pv) = self.plugin_view.as_mut() {
            pv.deliver();
        }
    }

    /// The plugin ImGui on top of the frame, which is in the own target (`own`) or in the window.
    pub(super) fn end_plugin_view(&self, enc: &mut wgpu::CommandEncoder, own: bool, window: &wgpu::TextureView, raw: Option<&wgpu::TextureView>) {
        match self.plugin_view.as_ref().filter(|_| own) {
            Some(pv) => {
                pv.draw_glass(enc);
                if let (Some(p), Some(target)) = (&self.plugins, pv.paint()) {
                    p.render(enc, target);
                }
                pv.to_window(enc, window);
            }
            None => {
                if let (Some(p), Some(raw)) = (&self.plugins, raw) {
                    p.render(enc, raw);
                }
            }
        }
    }

    /// Measures only while a plugin asks (`gpu_times`).
    pub(super) fn poll_plugin_times(&mut self) {
        if self.plugin_view.is_none() {
            return;
        }
        let on = tmf_plugins::gfx::gpu_times_wanted();
        if on != self.plugin_times.is_some() {
            self.scene.set_gpu_timing(on || self.scene.settings().gpu_timing);
            self.scene.set_tmvs_timing(on);
            self.plugin_times = on.then(crate::plugin_times::PluginTimes::new);
        }
        let scene = &mut self.scene;
        if let Some(passes) = self.plugin_times.as_mut().and_then(|p| p.take(|| scene.take_tmvs_timings())) {
            tmf_plugins::gfx::set_gpu_times(&passes);
        }
    }

    pub(super) fn note_plugin_times(&mut self, t: &tmf_render::GpuTimings) {
        if let Some(p) = self.plugin_times.as_mut() {
            p.add(t);
        }
    }
}
