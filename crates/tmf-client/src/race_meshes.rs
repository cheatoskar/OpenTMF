//! What a race keeps in the renderer besides the track: cars and the shapes of the modes, the cups and the portal gun.
//! [`Gfx::load_track`](crate::gfx::Gfx::load_track) drops all of it, also when it reloads the track in the middle of a
//! race for an own lightmap. Whatever holds a mesh id for longer than a frame gets it here.

use tmf_render::{CarHandle, SceneRenderer};
use tmf_scene::CarModel;

use crate::ghost::Ghost;
use crate::gfx::TrackGpu;
use crate::skin_files::CAR_SLOTS;

pub type SlotModels = [Option<CarModel>; CAR_SLOTS];

/// Everything that holds mesh ids of the race.
pub struct Holders<'a> {
    pub gpu: &'a mut TrackGpu,
    pub models: &'a SlotModels,
    /// The slots of `models` are players 2.. who are no [`crate::split::Rider`]s (hot seat, recorded race).
    pub slot_players: bool,
    /// Of a race alone; a split screen race has its own.
    pub modes: Option<&'a mut crate::modes::Modes>,
    pub split: Option<&'a mut crate::split::Match>,
    pub played: Option<&'a mut crate::mod_play::Played>,
    pub net: Option<&'a mut crate::net_play::NetPlay>,
    pub split_cup: &'a mut crate::split_cup::SplitCup,
    pub sicht: &'a mut crate::sicht::Sicht,
}

/// After every load of the track. The cars of ghosts follow with [`ghost_cars`], those of network players are player 1's.
pub fn register(h: Holders, scene: &mut SceneRenderer) {
    if h.slot_players {
        for (car, m) in h.gpu.ghost_cars.iter_mut().zip(h.models) {
            *car = player_car(m.as_ref(), scene);
        }
    }
    if let Some(m) = h.modes {
        m.load_shapes(scene);
    }
    let mut cup = false;
    if let Some(m) = h.split {
        // Each further player drives their profile's skin in a ghost slot (`skin::player_cars`; automated runs: the
        // track's ghost skins, `skin::ghost_cars`); a car without a body (wheel-only mods) leaves player 1's car.
        for (r, model) in m.riders.iter_mut().zip(h.models) {
            r.car = player_car(model.as_ref(), scene);
        }
        if let Some(g) = m.modes.as_mut() {
            g.load_shapes(scene);
        }
        cup = m.setup.mode.mode == crate::split_mode::Mode::Cup;
    }
    if let Some((m, _)) = h.played.and_then(|p| p.modes.as_mut()) {
        m.load_shapes(scene);
    }
    if let Some(n) = h.net {
        n.load_shapes(scene);
    }
    h.split_cup.load_shapes(cup, scene);
    h.sicht.load_shapes(scene);
}

fn player_car(model: Option<&CarModel>, scene: &mut SceneRenderer) -> Option<CarHandle> {
    add(model.filter(|m| crate::split::has_body(m))?, scene)
}

fn add(model: &CarModel, scene: &mut SceneRenderer) -> Option<CarHandle> {
    Some(scene.add_car_model(model)).filter(|h| h.part_count() > 0)
}

/// Cars of the medal ghosts that are about to show and have none yet, in a frame of the race.
pub fn ghost_cars<'a>(gpu: &mut TrackGpu, models: &SlotModels, ghosts: impl Iterator<Item = &'a Ghost>, scene: &mut SceneRenderer) {
    medal_cars(gpu, models, ghosts.filter(|g| !g.own).filter_map(|g| g.car_slot), scene);
}

fn medal_cars(gpu: &mut TrackGpu, models: &SlotModels, slots: impl Iterator<Item = usize>, scene: &mut SceneRenderer) {
    for slot in slots {
        if gpu.ghost_cars[slot].is_none()
            && let Some(m) = &models[slot]
        {
            gpu.ghost_cars[slot] = add(m, scene);
        }
    }
}

/// Cars of the ghosts from ordinary replays, with the skin stored there. One per call: eight at once would hold the
/// picture before the start.
#[cfg(feature = "fv")]
pub fn replay_cars<'a>(gpu: &mut TrackGpu, ghosts: impl Iterator<Item = &'a Ghost>, build: impl Fn(&std::path::Path) -> CarModel, scene: &mut SceneRenderer) {
    for g in ghosts.filter(|g| g.has_recorded_skin()) {
        if !gpu.replay_cars.iter().any(|(p, _)| *p == g.source) {
            let car = add(&build(&g.source), scene);
            gpu.replay_cars.push((g.source.clone(), car));
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tmf_render::DynamicObject;
    use tmf_render::synth;
    use tmf_scene::{CarPart, CarState, RenderScene, RenderSceneExtras};

    use super::*;
    use crate::gfx::load_into;
    use crate::lightmap::TrackLightmap;
    use crate::sim_thread::SimThread;
    use crate::split::{Device, Match, Rider, Setup};

    const SIDE: u32 = 96;
    /// Clear of the scene.
    const ABOVE: glam::Vec3 = glam::Vec3::new(0.0, 500.0, 0.0);

    #[derive(Clone, Copy, PartialEq)]
    enum Look {
        Plain,
        Improved,
        /// A pack in the hdr slot that drives the TMVS chain.
        Tmvs,
    }

    fn tmvs_pack() -> tmf_render::ActivePack {
        let dir = std::env::temp_dir().join(format!("tmf-race-meshes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shader = "@group(1) @binding(0) var scene_tex: texture_2d<f32>;\n@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    return textureSampleLevel(scene_tex, samp, in.uv, 0.0);\n}\n";
        std::fs::write(dir.join("p.wgsl"), shader).unwrap();
        let keys = ["ShadowStrength", "LongShadows", "VolumetricLight", "GlobalIllumination", "GameHdr", "GameMaterials"];
        let hosted: Vec<String> = keys.iter().map(|k| format!(r#"{{"name":"{k}","type":"float","default":1,"min":0,"max":1,"host":"tmvs.{k}"}}"#)).collect();
        let json = format!(
            r#"{{"id":"t","name":"t","version":"1.0.0","kind":"shader","abi":1,"games":["opentmf"],"permissions":["shader"],
            "shader":{{"slot":"hdr","needs":["depth"],"passes":[{{"name":"p","shader":"p.wgsl","inputs":["scene"],"output":"scene"}}],
            "params":[{}]}}}}"#,
            hosted.join(",")
        );
        std::fs::write(dir.join("plugin.json"), json).unwrap();
        let pack = tmf_render::shaderpack::Pack::load(&dir, None).unwrap();
        tmf_render::ActivePack { state: pack.default_state(), pack: Arc::new(pack) }
    }

    fn renderer(look: Look) -> SceneRenderer {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: tmf_render::wanted_features(&adapter),
            required_limits: tmf_render::wanted_limits(&adapter),
            ..Default::default()
        }))
        .unwrap();
        let mut r = SceneRenderer::new(&device, &queue, tmf_render::OFFSCREEN_FORMAT, Default::default(), Some(&adapter));
        r.resize(SIDE, SIDE);
        r.set_time(Some(100.0));
        match look {
            Look::Plain => {}
            Look::Improved => r.set_improved(tmf_render::IMPROVED_ALL),
            Look::Tmvs => assert_eq!(r.set_shader_packs(vec![tmvs_pack()]), Vec::new()),
        }
        r
    }

    /// A car of `n` balls, each finer than the one before: no two players share a part of the same size.
    fn car(n: u32) -> CarModel {
        let part = |i: u32| CarPart {
            mesh: i,
            material: 0,
            wheel: None,
            spins: false,
            transform: glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, i as f32)).to_cols_array_2d(),
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
            name: "1Body".into(),
            body: true,
        };
        CarModel {
            meshes: (0..n).map(|i| synth::sphere_mesh(6 + n, 8 + i)).collect(),
            materials: Vec::new(),
            parts: (0..n).map(part).collect(),
            wheels: Default::default(),
            mesh_uv1: Vec::new(),
            body_pivot: [0.0; 3],
        }
    }

    fn objects(car: &CarHandle) -> Vec<DynamicObject> {
        let mut out = Vec::new();
        car.objects(&CarState { position: ABOVE.to_array(), rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() }, None, [1.0; 4], &mut out);
        out
    }

    struct Race {
        scene: SceneRenderer,
        track: RenderScene,
        extras: Option<RenderSceneExtras>,
        gpu: TrackGpu,
        models: SlotModels,
        slot_players: bool,
        split: Option<Match>,
        ghosts: Vec<usize>,
        cup: crate::split_cup::SplitCup,
        sicht: crate::sicht::Sicht,
    }

    impl Race {
        fn load(&mut self, lm: Option<&TrackLightmap>, planned: Option<&tmf_render::SceneExtras>) {
            let textures = Arc::new(synth::SynthTextures { delay: Default::default() });
            let (gpu, err) = load_into(&mut self.scene, &self.track, self.extras.as_ref(), lm, None, textures, Some(&car(1)), planned);
            assert_eq!(err, None);
            self.gpu = gpu;
            let split = self.split.as_mut();
            let (gpu, models) = (&mut self.gpu, &self.models);
            register(
                Holders { gpu, models, slot_players: self.slot_players, modes: None, split, played: None, net: None, split_cup: &mut self.cup, sicht: &mut self.sicht },
                &mut self.scene,
            );
            medal_cars(&mut self.gpu, &self.models, self.ghosts.iter().copied(), &mut self.scene);
        }

        /// The car of player 1, then those of the others.
        fn cars(&self) -> Vec<&CarHandle> {
            let riders = self.split.iter().flat_map(|m| m.riders.iter().map(|r| r.car.as_ref()));
            let slots = self.gpu.ghost_cars.iter().filter(|c| c.is_some()).map(Option::as_ref);
            std::iter::once(self.gpu.car.as_ref()).chain(riders).chain(slots).flatten().collect()
        }
    }

    impl Race {
        /// Index count of each part each car draws; nothing for a part whose id is gone.
        fn parts(&self) -> Vec<Vec<Option<u32>>> {
            self.cars().into_iter().map(|c| objects(c).iter().map(|o| self.scene.dynamic_mesh_indices(o.mesh)).collect()).collect()
        }

        /// Every car alone changes the picture.
        fn assert_seen(&mut self) {
            let cam = tmf_render::Camera::look_at(ABOVE + glam::Vec3::new(6.0, 4.0, 2.0), ABOVE + glam::Vec3::Z * 2.0, 1.0, 1.0, 0.1, 500.0);
            let cars: Vec<_> = self.cars().into_iter().map(objects).collect();
            let empty = self.scene.capture(&cam, &[]).unwrap().2;
            for (k, car) in cars.iter().enumerate() {
                let with = self.scene.capture(&cam, car).unwrap().2;
                let n = empty.chunks_exact(4).zip(with.chunks_exact(4)).filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 24)).count();
                assert!(n > 100, "car {k}: {n} pixels");
            }
        }
    }

    /// A track with the UVs it is loaded with and its lightmap.
    struct World {
        track: RenderScene,
        extras: Option<RenderSceneExtras>,
        planned: Arc<tmf_render::SceneExtras>,
        lm: TrackLightmap,
    }

    fn made_up() -> World {
        let track = synth::scene(synth::SynthParams { meshes: 40, instances: 200, materials: 20, ..Default::default() });
        let (extras, data) = synth::lightmap(&track);
        World { track, extras: None, planned: Arc::new(tmf_render::SceneExtras { mesh_uv1: extras.mesh_uv1.clone() }), lm: TrackLightmap { extras, data } }
    }

    /// A campaign track of the installed game with a bake of its own, planned and baked the way a race does it.
    #[cfg(feature = "fv")]
    fn baked(track: &str) -> World {
        use tmf_scene::Simulation;
        let own = std::env::temp_dir().join(format!("tmf-race-meshes-bake-{}", std::process::id()));
        // SAFETY: the GPU tests run one at a time.
        unsafe { std::env::set_var("TMF_DATA_DIR", &own) };
        let packs = tmf_paths::find_packs(None).expect("installed game");
        let file = tmf_paths::game_dir_of(&packs).join("GameData/Tracks/Campaigns/Nations").join(track);
        let bytes = std::fs::read(&file).unwrap();
        let (_, mood, _) = tmf_mood::read::read_mood_for_file(&tmf_pak::PackSet::open(&packs).unwrap(), &bytes).unwrap();
        let sim = tmf_physics::ForeverSimulation::open(&packs, &file, tmf_scene::Mode::Live).unwrap();
        let (track, extras) = (sim.render_scene().unwrap(), sim.render_scene_extras().unwrap());
        let ident = tmf_lightmap::map_ident(&bytes).unwrap();
        let mut job = crate::bake::start_if_missing(Some(ident), &track, extras.as_ref(), Some(&mood), false, crate::session::start_textures(Some(packs))).unwrap();
        let lm = loop {
            match job.poll() {
                Some(r) => break r.unwrap().0,
                None => std::thread::sleep(std::time::Duration::from_millis(50)),
            }
        };
        std::fs::remove_dir_all(own).ok();
        World { track, extras, planned: job.uvs.clone().unwrap(), lm }
    }

    fn check(players: usize, slot_players: bool, ghosts: Vec<usize>, look: Look) {
        check_on(made_up(), players, slot_players, ghosts, look);
    }

    fn check_on(world: World, players: usize, slot_players: bool, ghosts: Vec<usize>, look: Look) {
        let cars = players + ghosts.len();
        let split = (players > 1 && !slot_players).then(|| {
            let setup = Setup {
                layout: Default::default(),
                devices: vec![Device::Keyboard; players],
                names: Vec::new(),
                mode: Default::default(),
                extra: Default::default(),
                stagger_ms: 0,
            };
            let rider = |_| Rider::new(Device::Keyboard, SimThread::spawn(Box::new(crate::mock::MockSimulation::new(true))).unwrap(), None, crate::camera::CamMode::Chase, None);
            let track = crate::match_rules::TrackInfo { is_lap_race: false, nb_laps: 1, author_time_ms: 0 };
            Match::new(setup, (1..players).map(rider).collect(), track)
        });
        let World { track, extras, planned, lm } = world;
        // What `Gfx::has_uvs_of` asks before it takes the atlas alone.
        assert!(crate::gfx::uv_hash(&planned) == crate::gfx::uv_hash(&lm.extras), "planned UVs");
        let models = std::array::from_fn(|k| (k + 1 < players.max(ghosts.iter().max().map_or(0, |g| g + 2))).then(|| car(k as u32 + 2)));
        // Replaced by the first load.
        let gpu = TrackGpu { car: None, sphere: tmf_render::DynamicMeshId(0), ghost_cars: Default::default(), replay_cars: Vec::new() };
        let mut r = Race { scene: renderer(look), track, extras, gpu, models, slot_players, split, ghosts, cup: Default::default(), sicht: Default::default() };

        r.load(None, Some(&planned));
        let before = r.parts();
        assert_eq!(before.len(), cars);
        assert!(before.iter().enumerate().all(|(k, c)| c.len() == k + 1 && c.iter().all(Option::is_some)), "{before:?}");
        r.assert_seen();

        // Only the atlas, made on another thread.
        let maker = r.scene.lightmap_maker();
        let ready = std::thread::scope(|s| s.spawn(|| maker.make(&lm.data)).join().unwrap()).unwrap();
        r.scene.show_lightmap(Some(ready));
        assert_eq!(r.parts(), before, "atlas only");
        r.assert_seen();

        r.load(Some(&lm), None);
        assert_eq!(r.parts(), before, "full reload");
        r.assert_seen();
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn cars_survive_the_lightmap_swap_in_split_screen() {
        check(2, false, Vec::new(), Look::Plain);
        check(4, false, Vec::new(), Look::Plain);
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn cars_survive_the_lightmap_swap_in_hot_seat_and_with_ghosts() {
        check(3, true, Vec::new(), Look::Plain);
        check(1, false, vec![0, 1], Look::Plain);
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn cars_survive_the_lightmap_swap_with_other_looks() {
        check(2, false, Vec::new(), Look::Improved);
        check(2, false, Vec::new(), Look::Tmvs);
    }

    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs a GPU and the installed game"]
    fn cars_survive_the_lightmap_swap_on_a_track_of_the_game() {
        check_on(baked("Blue/C15-Speed.Challenge.Gbx"), 2, false, Vec::new(), Look::Improved);
    }
}
