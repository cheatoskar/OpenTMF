//! The `/singleinst` hand-over (docs/PLUGIN-API.md 13.2): a later start gives its file to the running client of its edition.

/// `/singleinst` with a file and a client already running: hand it over. `true` = this start is done.
pub fn hand_over(args: &crate::args::Args) -> bool {
    if args.automated() || !args.shell.single_instance {
        return false;
    }
    let (Some(file), Some(data)) = (args.replay.clone(), tmf_paths::data_dir()) else { return false };
    let file = std::path::absolute(&file).unwrap_or(file);
    let ok = tmf_shell::instance::forward(&data, &tmf_shell::instance::Handoff { file, live: args.live });
    if ok {
        println!("Handed to the running OpenTMF.");
    }
    ok
}

/// The running client's end of `/singleinst`; `None` for automated runs.
pub fn listen(args: &crate::args::Args) -> Option<tmf_shell::instance::Listener> {
    if args.automated() {
        return None;
    }
    let data = tmf_paths::data_dir()?;
    tmf_shell::instance::Listener::start(&data).map_err(|e| eprintln!("single instance: {e}")).ok()
}

/// docs/PLUGIN-API.md 12: writes `install.json` for the TM Horizon launcher when started from a real install without it (the launcher keeps it current). Never for
/// automated runs or build folders. `--managed-by tm-horizon` marks the install and rewrites the file.
pub fn write_install_json(args: &crate::args::Args) {
    if args.automated() {
        return;
    }
    let (Some(dir), Some(data_dir), Some(file)) =
        (tmf_shell::install::install_dir_of_current_exe(), tmf_paths::shared_dir(), tmf_paths::install_file())
    else {
        return;
    };
    let managed = args.managed_by.as_deref().is_some_and(|m| m.eq_ignore_ascii_case("tm-horizon"));
    let info = tmf_shell::install::InstallInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        dir,
        data_dir,
        packs: crate::packs::find(args.packs.as_deref()),
        managed_by_horizon: managed,
    };
    if let Err(e) = tmf_shell::install::refresh(&file, &info, !managed) {
        eprintln!("install.json not written: {e}");
    }
}

impl crate::App {
    /// Opens files handed over by later starts: a track is driven, a replay watched (`live`: driven against).
    pub(crate) fn poll_hand_over(&mut self) {
        let Some(l) = self.instance.as_ref() else { return };
        let handoffs = l.poll();
        for h in handoffs {
            if matches!(self.phase, crate::Phase::Editor(_) | crate::Phase::Workshop(_)) {
                eprintln!("{}: not opened while the editor runs", h.file.display());
                continue;
            }
            let challenge = crate::sim_factory::is_challenge(&h.file);
            let live = challenge || h.live;
            let req = crate::sim_factory::TrackRequest {
                path: Some(h.file.clone()),
                mode: Some(if live { tmf_scene::Mode::Live } else { tmf_scene::Mode::Replay }),
                packs: self.packs.clone(),
                mock: false,
                autopilot: false,
                record: live,
                match_run: false,
            };
            let ghost = (!challenge && h.live).then(|| crate::ghost::GhostSource::from(h.file.clone()));
            self.hotseat = None;
            self.start_load(req, ghost, false);
            if let Some(g) = self.gfx.as_ref() {
                g.window.focus_window();
            }
        }
    }
}
