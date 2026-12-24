//! Shader packs (docs/PLUGIN-API.md 8): the plugin host's running packs to the renderer, failures back.

use crate::{App, Phase};

const PREPARING: [&str; 2] = ["|Menu|Preparing shaders", "|Menu|The picture changes when they are ready."];

/// `--shader-pack`: after the plugin host started.
pub fn force(spec: Option<&str>) {
    let Some(spec) = spec else { return };
    match tmf_plugins::shader::force(spec) {
        Ok(()) => println!("Shader pack {spec} on"),
        Err(e) => eprintln!("--shader-pack {spec}: {e}"),
    }
}

impl App {
    pub(crate) fn shader_pack_frame(&mut self) {
        if !tmf_plugins::active() {
            if let Some(gfx) = self.gfx.as_mut() {
                gfx.scene.look_frame();
            }
            return;
        }
        let update = tmf_plugins::shader::take_update().map(|l| l.into_iter().map(|(pack, state)| tmf_render::ActivePack { pack, state }).collect());
        let update = self.photo_packs(update);
        let Some(gfx) = self.gfx.as_mut() else { return };
        // frame.mode.x: 0 race, 1 replay, 4 menu; the track editor counts as race (no replay-only effects).
        let mode = match &self.phase {
            Phase::Menu | Phase::Loading { .. } => 4,
            Phase::Race(r) if r.mode == tmf_scene::Mode::Replay || r.watching => 1,
            _ => 0,
        };
        gfx.scene.set_shader_frame_mode(mode);
        tmf_plugins::shader::set_mood(gfx.scene.shader_mood());
        if let Some(list) = update {
            gfx.scene.request_shader_packs(list);
            // A pack brings its own shadows, glow, haze and grade; both together only wash the picture out.
            gfx.set_improved(self.applied.as_ref().is_some_and(|g| g.improved_look));
        }
        for (id, why) in gfx.scene.look_frame() {
            tmf_plugins::shader::report_failed(&id, &why);
        }
        // Behind the loading screen nobody waits for the picture to change.
        let long = gfx.scene.look_takes_long() && !matches!(&self.phase, Phase::Loading { .. }) && !matches!(&self.phase, Phase::Race(r) if r.settle.is_some());
        if long && !self.look_told {
            let tr = |t: &str| self.menu.as_ref().map_or_else(|| t.rsplit('|').next().unwrap_or(t).to_string(), |m| m.translate(t));
            tmf_plugins::shader::toast_preparing(&tr(PREPARING[0]), &tr(PREPARING[1]));
        }
        self.look_told = long;
        for (id, why) in gfx.scene.take_shader_pack_failures() {
            tmf_plugins::shader::report_failed(&id, &why);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_notice_has_german_words() {
        assert!(super::PREPARING.iter().all(|t| tmf_menu::screens::has_own_text("de", t)));
    }
}
