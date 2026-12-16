//! Loads the sounds of one environment from the packs and `GameData`.

use std::collections::HashMap;
use std::sync::Arc;

use tmf_pak::PackSet;

use crate::desc::{
    self, CLASS_SOUND, CLASS_SOUND_ENGINE, CLASS_SOUND_MULTI, CLASS_SOUND_SURFACE, Component, ENGINE_RULE,
    Entry, SURFACE_RULE, SurfaceDesc,
};
use crate::pcm::{self, Pcm};

const SOUND_DIR: &str = "Vehicles\\Media\\Audio\\Sound\\";
const INTERFACE_DIR: &str = "Interface\\Media\\Audio\\Sound\\Wav\\";
const INTERFACE_SOUND_DIR: &str = "Interface\\Media\\Audio\\Sound\\";
const WIND_ENGINE: &str = "Interface\\Media\\Audio\\Sound\\RaceListenerWind.Sound.gbx";
const CHECKPOINT_MULTI: &str = "Interface\\Media\\Audio\\Sound\\RaceCheckPoint.Sound.gbx";
pub(crate) const LOOP_FADE_S: f32 = 0.03;
const FALLBACK_ENGINE: &str = "Vehicles\\Media\\Audio\\Sound\\HighlandCarEngine.SoundEngine.Gbx";
const FALLBACK_WHEELS: &str = "Vehicles\\Media\\Audio\\Sound\\HighlandCarWheels.SoundSurface.Gbx";
const FALLBACK_BODY: &str = "Vehicles\\Media\\Audio\\Sound\\HighlandCarBody.SoundSurface.Gbx";

#[derive(Clone, Debug)]
pub struct Layer {
    pub comp: Component,
    pub pcm: Arc<Pcm>,
}

#[derive(Clone, Debug, Default)]
pub struct SurfaceLoops {
    pub texture: Option<Layer>,
    pub skid: Option<Layer>,
}

/// Playback volume of the one-shots as stored in their `CPlugSound` files; the defaults are the
/// values of the Stadium install, used when a file is missing.
#[derive(Clone, Debug, PartialEq)]
pub struct ShotVolumes {
    pub checkpoint: f32,
    pub finish: f32,
    pub respawn: f32,
    pub turbo: f32,
    pub roar: f32,
    /// `*CarHorn.wav` (CPlugSound volume 0.6 Speed, 0.95 elsewhere).
    pub horn: f32,
    /// 3, 2, 1, go.
    pub countdown: [f32; 4],
    pub lap: f32,
    /// `CPlugSoundMulti` of the car's gear changes.
    pub gear_change: f32,
    /// `CarBrakes.wav`.
    pub brakes: f32,
}

impl Default for ShotVolumes {
    fn default() -> Self {
        Self {
            checkpoint: 0.35,
            finish: 0.754,
            respawn: 0.33,
            turbo: 0.8,
            roar: 0.35,
            horn: 0.95,
            countdown: [0.098, 0.098, 0.098, 0.5],
            lap: 0.7,
            gear_change: 0.3,
            brakes: 0.1,
        }
    }
}

/// Volume of the sound description a loop or one-shot belongs to (the `CPlugSound` base of the
/// engine, wheel and body files); it multiplies the volume of the single components. Defaults are
/// the Stadium values.
#[derive(Clone, Debug, PartialEq)]
pub struct BaseLevels {
    pub engine: f32,
    pub vibration: f32,
    pub wheels: f32,
    pub wheels_front: f32,
    pub body: f32,
    pub wind: f32,
}

impl Default for BaseLevels {
    fn default() -> Self {
        Self { engine: 0.55, vibration: 0.5, wheels: 0.8, wheels_front: 0.8, body: 0.608, wind: 1.0 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SoundBank {
    pub environment: String,
    pub engine: Vec<Layer>,
    pub max_rpm: f32,
    pub vibration: Option<Arc<Pcm>>,
    /// Fade and pitch of the vibration loop over the car speed in km/h.
    pub vibration_comp: Option<Component>,
    pub wind: Option<Arc<Pcm>>,
    /// Component of `RaceListenerWind.Sound.gbx`: the wind's fade over speed.
    pub wind_comp: Option<Component>,
    pub brakes: Option<Arc<Pcm>>,
    pub surfaces: Vec<SurfaceLoops>,
    /// Skid loops of the front wheels (`...CarWheelsFront` description) by surface slot; the
    /// `surfaces[..].skid` loops belong to the rear wheels.
    pub skid_front: Vec<Option<Layer>>,
    pub impact: Vec<[Option<Arc<Pcm>>; 2]>,
    pub landing: [Option<Arc<Pcm>>; 2],
    pub checkpoint: Option<Arc<Pcm>>,
    /// Variants of the checkpoint sound (`RaceCheckPointAhead/Late`); only the `CPlugSoundMulti` default has them.
    pub checkpoint_ahead: Option<Arc<Pcm>>,
    pub checkpoint_late: Option<Arc<Pcm>>,
    pub lap: Option<Arc<Pcm>>,
    pub finish: Option<Arc<Pcm>>,
    pub respawn: Option<Arc<Pcm>>,
    pub turbo: Option<Arc<Pcm>>,
    pub roar: Option<Arc<Pcm>>,
    /// The environment's car horn (one shot, 0.26 to 1.75 s).
    pub horn: Option<Arc<Pcm>>,
    /// 3, 2, 1, go.
    pub countdown: [Option<Arc<Pcm>>; 4],
    pub gear_change: Vec<Arc<Pcm>>,
    pub volumes: ShotVolumes,
    pub levels: BaseLevels,
    /// What came from fallbacks or could not be read.
    pub notes: Vec<String>,
}

/// Engine defaults per sample role: the Highland values (the only clean description on disk),
/// used where a pak copy is unreadable or implausible.
fn default_component(role: Role) -> Component {
    let (volume, fade, pitch, range) = match role {
        Role::Idle => (0.8, [0.0, 0.0, 813.0, 3020.0], [0.5, 1.0], [0.0, 3000.0]),
        Role::Low => (0.9, [300.0, 1500.0, 5000.0, 12000.0], [1.0, 1.3], [400.0, 8000.0]),
        Role::Mid => (0.8, [2000.0, 4000.0, 11000.0, 15000.0], [0.5, 2.1], [3500.0, 10000.0]),
        Role::Fast => (1.0, [5000.0, 8000.0, 13000.0, 18000.0], [0.8, 1.5], [7000.0, 11000.0]),
        Role::Rev => (0.7, [0.0, -2000.0, -10000.0, -15000.0], [0.5, 2.0], [-1000.0, -9000.0]),
        Role::Rev2 => (0.7, [0.0, -2000.0, -8000.0, -10000.0], [0.5, 2.0], [-1000.0, -9000.0]),
    };
    Component {
        sample: None,
        flags: 0,
        volume,
        fade,
        pitch,
        pitch_range: range,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Idle,
    Low,
    Mid,
    Fast,
    Rev,
    Rev2,
}

pub(crate) fn role_of(sample: &str) -> Option<Role> {
    let stem = sample
        .rsplit(['\\', '/'])
        .next()?
        .rsplit_once('.')
        .map_or(sample, |(s, _)| s)
        .to_ascii_lowercase();
    [
        ("rev2", Role::Rev2),
        ("rev", Role::Rev),
        ("idle", Role::Idle),
        ("low", Role::Low),
        ("mid", Role::Mid),
        ("fast", Role::Fast),
    ]
    .into_iter()
    .find(|(suffix, _)| stem.ends_with(suffix))
    .map(|(_, r)| r)
}

/// The description files of one environment's car, found by their class and references.
#[derive(Debug, Default)]
pub struct EnvFiles {
    pub engine: Option<String>,
    pub vibration: Option<String>,
    pub wheels: Option<String>,
    /// Front wheels: only reception and skid sounds.
    pub front: Option<String>,
    pub body: Option<String>,
    /// `CPlugSoundMulti` with the gear change samples.
    pub gear: Option<String>,
    pub sounds: Vec<(String, String)>,
}

pub fn find_env_files(set: &PackSet, env: &str) -> EnvFiles {
    let mut out = EnvFiles::default();
    for f in set.list() {
        if !f.pack.eq_ignore_ascii_case(env) {
            continue;
        }
        let relevant = matches!(
            f.class_id,
            CLASS_SOUND | CLASS_SOUND_ENGINE | CLASS_SOUND_SURFACE | CLASS_SOUND_MULTI
        );
        if !relevant {
            continue;
        }
        let path = format!("{}:{}", f.pack, f.path);
        let Ok((_, refs)) = desc::header_refs(set, &path) else {
            continue;
        };
        let has = |needle: &str| refs.iter().any(|r| r.contains(needle));
        match f.class_id {
            CLASS_SOUND_ENGINE if has("Vibrations") => out.vibration = Some(path),
            CLASS_SOUND_ENGINE if refs.len() >= 3 => out.engine = Some(path),
            CLASS_SOUND_SURFACE if has("Texture") => out.wheels = Some(path),
            CLASS_SOUND_SURFACE if has("Impact") => out.body = Some(path),
            CLASS_SOUND_SURFACE if has("ReceptionFront") => out.front = Some(path),
            CLASS_SOUND_MULTI if has("GearChange") => out.gear = Some(path),
            CLASS_SOUND => {
                if let Some(r) = refs.first() {
                    out.sounds.push((r.clone(), path));
                }
            }
            _ => {}
        }
    }
    out
}

struct Loader<'a> {
    set: &'a PackSet,
    cache: HashMap<String, Option<Arc<Pcm>>>,
    notes: Vec<String>,
}

impl Loader<'_> {
    fn load(&mut self, path: &str, looped: bool) -> Option<Arc<Pcm>> {
        let key = format!("{looped}:{path}");
        if let Some(v) = self.cache.get(&key) {
            return v.clone();
        }
        let loaded = self
            .set
            .read(path)
            .map_err(|e| e.to_string())
            .and_then(|b| pcm::decode_any(path, &b));
        let v = match loaded {
            Ok(p) if looped => {
                let fade = (LOOP_FADE_S * p.rate as f32) as usize;
                Some(Arc::new(p.into_loop(fade)))
            }
            Ok(p) => Some(Arc::new(p)),
            Err(e) => {
                self.notes.push(format!("{path}: {e}"));
                None
            }
        };
        self.cache.insert(key, v.clone());
        v
    }

    fn load_first(&mut self, paths: &[String], looped: bool) -> Option<Arc<Pcm>> {
        let found = paths.iter().find(|p| self.set.locate(p).is_some())?;
        self.load(found, looped)
    }

    fn sound_dir(&mut self, rel: &str, looped: bool) -> Option<Arc<Pcm>> {
        self.load(&format!("{SOUND_DIR}{rel}"), looped)
    }

    fn entry_pcm(&mut self, e: &Entry, looped: bool) -> Option<Arc<Pcm>> {
        match e {
            Entry::Wav(p) => self.sound_dir(p, looped),
            Entry::Component(c) => c.sample.as_deref().and_then(|p| self.sound_dir(p, looped)),
            Entry::None => None,
        }
    }

    fn entry_layer(&mut self, e: &Entry) -> Option<Layer> {
        let Entry::Component(c) = e else { return None };
        let pcm = c.sample.as_deref().and_then(|p| self.sound_dir(p, true))?;
        Some(Layer {
            comp: c.clone(),
            pcm,
        })
    }
}

impl SoundBank {
    /// Fade range of the asphalt skid loop (rear axle, else front), for diagnostics.
    pub fn skid_fade(&self) -> [f32; 4] {
        let rear = self.surfaces.get(16).and_then(|s| s.skid.as_ref());
        rear.or(self.skid_front.get(16).and_then(Option::as_ref)).map_or([0.3, 0.9, 2.0, 3.0], |l| l.comp.fade)
    }

    pub fn load(set: &PackSet, environment: &str) -> Result<SoundBank, String> {
        let env = environment.trim();
        let mut files = find_env_files(set, env);
        let mut ld = Loader {
            set,
            cache: HashMap::new(),
            notes: Vec::new(),
        };
        let mut bank = SoundBank {
            environment: env.to_string(),
            ..Default::default()
        };

        if files.engine.is_none() {
            ld.notes.push(format!(
                "no engine description in pack '{env}', using Highland files"
            ));
            files.engine = Some(FALLBACK_ENGINE.into());
        }
        bank.load_engine(&mut ld, set, files.engine.as_deref().unwrap());

        if let Some(v) = &files.vibration {
            let sample = desc::header_refs(set, v)
                .ok()
                .and_then(|(_, r)| r.into_iter().next());
            bank.vibration = sample.and_then(|s| ld.sound_dir(&s, true));
            bank.vibration_comp = Some(vibration_component(set, v));
        }

        let wheels = read_surface_or_fallback(set, files.wheels.as_deref(), FALLBACK_WHEELS, &mut ld);
        let body = read_surface_or_fallback(set, files.body.as_deref(), FALLBACK_BODY, &mut ld);
        bank.surfaces = (0..desc::SURFACE_SLOTS)
            .map(|i| SurfaceLoops {
                texture: ld.entry_layer(&wheels.slots[i].texture),
                skid: ld.entry_layer(&wheels.slots[i].skid),
            })
            .collect();
        let front = files.front.as_deref().and_then(|p| desc::read_surface(set, p, SURFACE_RULE).ok());
        bank.skid_front = (0..desc::SURFACE_SLOTS)
            .map(|i| front.as_ref().and_then(|f| f.slots.get(i)).and_then(|slot| ld.entry_layer(&slot.skid)))
            .collect();
        bank.impact = (0..desc::SURFACE_SLOTS)
            .map(|i| {
                [
                    ld.entry_pcm(&body.slots[i].impact_small, false),
                    ld.entry_pcm(&body.slots[i].impact_big, false),
                ]
            })
            .collect();
        bank.landing = [
            ld.entry_pcm(&wheels.slots[0].impact_small, false),
            ld.entry_pcm(&wheels.slots[0].impact_big, false),
        ];

        let iface = |n: &str| format!("{INTERFACE_DIR}{n}");
        bank.finish = ld.load(&iface("RaceFinish.wav"), false);
        bank.respawn = ld.load(&iface("RaceWooshStart.wav"), false);
        bank.wind = ld.load(&iface("RaceListenerWind.wav"), true);
        bank.wind_comp = Some(wind_component(set));
        for (slot, name) in bank.countdown.iter_mut().zip(["Race3", "Race2", "Race1", "RaceGo"]) {
            *slot = ld.load(&iface(&format!("{name}.wav")), false);
        }
        bank.turbo = ld.sound_dir("WavData\\CarTurbo.wav", false);
        bank.brakes = ld.sound_dir("WavData\\CarBrakes.wav", true);
        let roar = files
            .sounds
            .iter()
            .find(|(r, _)| r.contains("Roar"))
            .map(|(r, _)| r.clone());
        bank.roar = roar.clone().and_then(|r| ld.sound_dir(&r, false));
        let horn = files.sounds.iter().find(|(r, _)| r.contains("CarHorn")).map(|(r, _)| r.clone());
        bank.horn = horn.clone().and_then(|r| ld.sound_dir(&r, false));

        let own = desc::sound_volumes(set, env);
        let game = desc::sound_volumes(set, "Game");
        let d = ShotVolumes::default();
        let pick = |m: &HashMap<String, f32>, name: &str, default: f32| m.get(&name.to_ascii_lowercase()).copied().unwrap_or(default);
        let horn_name = horn.as_deref().and_then(|r| r.rsplit(['\\', '/']).next()).unwrap_or("");
        let roar_name = roar.as_deref().and_then(|r| r.rsplit(['\\', '/']).next()).unwrap_or("");
        bank.volumes = ShotVolumes {
            checkpoint: pick(&own, &format!("{env}CheckPoint.wav"), d.checkpoint),
            finish: pick(&game, "RaceFinish.wav", d.finish),
            respawn: pick(&game, "RaceWooshStart.wav", d.respawn),
            turbo: pick(&own, "CarTurbo.wav", d.turbo),
            roar: pick(&own, roar_name, d.roar),
            horn: pick(&own, horn_name, d.horn),
            countdown: [
                pick(&game, "Race3.wav", d.countdown[0]),
                pick(&game, "Race2.wav", d.countdown[1]),
                pick(&game, "Race1.wav", d.countdown[2]),
                pick(&game, "RaceGo.wav", d.countdown[3]),
            ],
            brakes: pick(&own, "CarBrakes.wav", d.brakes),
            ..d.clone()
        };
        bank.load_checkpoint_and_lap(&mut ld, set, env, &files, &own);
        bank.load_levels(set, &files);
        if let Some(g) = files.gear.as_deref() {
            bank.load_gear_changes(&mut ld, set, g);
        }

        let prefix = bank
            .engine
            .first()
            .and_then(|l| l.comp.sample.as_deref())
            .and_then(|s| s.rsplit('\\').next())
            .and_then(|f| f.split_once("Engine").map(|(p, _)| p.to_string()));
        if let Some(prefix) = prefix.filter(|_| bank.gear_change.is_empty()) {
            for i in 1..=3 {
                if let Some(p) = ld.sound_dir(&format!("WavData\\{prefix}GearChange{i}.wav"), false) {
                    bank.gear_change.push(p);
                }
            }
        }

        bank.notes = ld.notes;
        Ok(bank)
    }

    /// Checkpoint and lap sounds: the environment's own `CPlugSound` when it has one (Speed, Alpine,
    /// Rally), else the interface's `CPlugSoundMulti` (normal, ahead, late) with its volume.
    fn load_checkpoint_and_lap(
        &mut self,
        ld: &mut Loader<'_>,
        set: &PackSet,
        env: &str,
        files: &EnvFiles,
        own: &HashMap<String, f32>,
    ) {
        let dirs = [format!("{env}\\Media\\Audio\\Sound\\"), INTERFACE_SOUND_DIR.to_string()];
        let find = |suffix: &str| files.sounds.iter().map(|(r, _)| r.clone()).find(|r| r.to_ascii_lowercase().ends_with(suffix));
        let name_of = |r: &str| r.rsplit(['\\', '/']).next().unwrap_or(r).to_ascii_lowercase();
        let candidates = |r: &str| dirs.iter().map(|d| format!("{d}{r}")).collect::<Vec<_>>();
        if let Some(r) = find("checkpoint.wav") {
            self.checkpoint = ld.load_first(&candidates(&r), false);
            self.volumes.checkpoint = own.get(&name_of(&r)).copied().unwrap_or(self.volumes.checkpoint);
        } else {
            match desc::header_refs(set, CHECKPOINT_MULTI) {
                Ok((CLASS_SOUND_MULTI, refs)) if !refs.is_empty() => {
                    let mut at = |i: usize| refs.get(i).and_then(|r| ld.load(&format!("{INTERFACE_SOUND_DIR}{r}"), false));
                    self.checkpoint = at(0);
                    self.checkpoint_ahead = at(1);
                    self.checkpoint_late = at(2);
                    if let Some(v) = set.read(CHECKPOINT_MULTI).ok().as_deref().and_then(desc::volume_of) {
                        self.volumes.checkpoint = v;
                    }
                }
                _ => self.checkpoint = ld.load(&format!("{INTERFACE_DIR}RaceCheckPoint.wav"), false),
            }
        }
        if let Some(r) = find("lap.wav") {
            self.lap = ld.load_first(&candidates(&r), false);
            self.volumes.lap = own.get(&name_of(&r)).copied().unwrap_or(self.volumes.lap);
        }
    }

    /// Volumes of the description files themselves.
    fn load_levels(&mut self, set: &PackSet, files: &EnvFiles) {
        let level = |p: Option<&str>, default: f32| p.and_then(|p| set.read(p).ok()).as_deref().and_then(desc::volume_of).unwrap_or(default);
        let d = BaseLevels::default();
        self.levels = BaseLevels {
            engine: level(files.engine.as_deref().or(Some(FALLBACK_ENGINE)), d.engine),
            vibration: level(files.vibration.as_deref(), d.vibration),
            wheels: level(files.wheels.as_deref().or(Some(FALLBACK_WHEELS)), d.wheels),
            wheels_front: level(files.front.as_deref(), d.wheels_front),
            body: level(files.body.as_deref().or(Some(FALLBACK_BODY)), d.body),
            wind: level(Some(WIND_ENGINE), d.wind),
        };
    }

    fn load_gear_changes(&mut self, ld: &mut Loader<'_>, set: &PackSet, path: &str) {
        let Ok((_, refs)) = desc::header_refs(set, path) else { return };
        self.gear_change = refs.iter().filter_map(|r| ld.sound_dir(r, false)).collect();
        if let Some(v) = set.read(path).ok().as_deref().and_then(desc::volume_of) {
            self.volumes.gear_change = v;
        }
    }

    fn load_engine(&mut self, ld: &mut Loader<'_>, set: &PackSet, path: &str) {
        let names = desc::header_refs(set, path).map(|(_, n)| n).unwrap_or_default();
        let parsed = desc::read_engine(set, path, ENGINE_RULE).unwrap_or_else(|e| {
            ld.notes.push(format!("{path}: {e}"));
            Default::default()
        });
        ld.notes.extend(parsed.warnings.iter().map(|w| format!("{path}: {w}")));
        self.max_rpm = if parsed.max_rpm > 0.0 { parsed.max_rpm } else { 11000.0 };
        for (i, name) in names.iter().enumerate() {
            let from_pak = parsed
                .components
                .get(i)
                .filter(|c| c.sample.as_deref() == Some(name.as_str()) && c.is_plausible());
            let comp = match (from_pak, role_of(name)) {
                (Some(c), _) => c.clone(),
                (None, Some(role)) => {
                    ld.notes.push(format!("{name}: using Highland defaults"));
                    Component {
                        sample: Some(name.clone()),
                        ..default_component(role)
                    }
                }
                (None, None) => continue,
            };
            if let Some(pcm) = ld.sound_dir(name, true) {
                // Vehicle sounds are 3D sources (mono) in the original.
                let pcm = Arc::new(Pcm::clone(&pcm).centered());
                self.engine.push(Layer { comp, pcm });
            }
        }
    }
}

/// First component of `RaceListenerWind.Sound.gbx`; the values of the install when it cannot be read.
fn wind_component(set: &PackSet) -> Component {
    first_component(set, WIND_ENGINE).unwrap_or(Component {
        sample: None,
        flags: 0,
        volume: 1.0,
        fade: [70.0, 600.0, 8000.0, 12000.0],
        pitch: [1.0, 1.0],
        pitch_range: [500.0, 900.0],
    })
}

fn vibration_component(set: &PackSet, path: &str) -> Component {
    first_component(set, path).unwrap_or(Component {
        sample: None,
        flags: 0,
        volume: 1.0,
        fade: [50.0, 600.0, 8000.0, 10000.0],
        pitch: [0.5, 1.2],
        pitch_range: [100.0, 800.0],
    })
}

fn first_component(set: &PackSet, path: &str) -> Option<Component> {
    let d = desc::read_engine(set, path, ENGINE_RULE).ok()?;
    d.components.into_iter().next().filter(Component::is_plausible)
}

fn read_surface_or_fallback(
    set: &PackSet,
    path: Option<&str>,
    fallback: &str,
    ld: &mut Loader<'_>,
) -> SurfaceDesc {
    if let Some(p) = path {
        match desc::read_surface(set, p, SURFACE_RULE) {
            Ok(d) => return d,
            Err(e) => ld.notes.push(format!("{p}: {e}; using Highland file")),
        }
    }
    desc::read_surface(set, fallback, SURFACE_RULE).unwrap_or_else(|e| {
        ld.notes.push(format!("{fallback}: {e}"));
        SurfaceDesc {
            slots: (0..desc::SURFACE_SLOTS)
                .map(|_| desc::SurfaceSlot {
                    impact_small: Entry::None,
                    impact_big: Entry::None,
                    texture: Entry::None,
                    skid: Entry::None,
                })
                .collect(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_from_sample_names() {
        assert_eq!(role_of("WavData\\SportCarEngineIdle.wav"), Some(Role::Idle));
        assert_eq!(role_of("WavData\\SportCarEngineRev2.wav"), Some(Role::Rev2));
        assert_eq!(role_of("WavData\\SportCarEngineRev.Wav"), Some(Role::Rev));
        assert_eq!(role_of("WavData\\HighlandCarEngineFast.wav"), Some(Role::Fast));
        assert_eq!(role_of("WavData\\CarHorn.wav"), None);
    }

    #[test]
    fn defaults_are_plausible() {
        for r in [Role::Idle, Role::Low, Role::Mid, Role::Fast, Role::Rev, Role::Rev2] {
            assert!(default_component(r).is_plausible(), "{r:?}");
        }
    }

    #[test]
    #[ignore]
    fn real_data_levels_dirt_and_centered_engine() {
        let set = PackSet::open(tmf_paths::find_packs(None).expect("Packs folder")).expect("packs");
        let rally = SoundBank::load(&set, "Rally").unwrap();
        let has = |s: usize| rally.surfaces[s].texture.is_some();
        for id in [6u8, 8, 17] {
            let slot = crate::model::surface_slot(id, has);
            assert!(matches!(slot, 8 | 17), "dirt id {id} -> slot {slot}");
            let name = rally.surfaces[slot].texture.as_ref().unwrap().comp.sample.clone().unwrap();
            assert!(name.contains("DirtRoad"), "{name}");
        }
        let stadium = SoundBank::load(&set, "Stadium").unwrap();
        assert_eq!(stadium.volumes.countdown, [0.098, 0.098, 0.098, 0.5]);
        assert!((stadium.volumes.finish - 0.754).abs() < 1e-3);
        assert!((stadium.volumes.roar - 0.18).abs() < 1e-3, "{}", stadium.volumes.roar);
        for l in &stadium.engine {
            assert!(l.pcm.frames.iter().all(|f| f[0] == f[1]), "{:?}", l.comp.sample);
        }
    }

    /// The silent finish/record/defeat/dialog sounds are not a decoder problem: the files are ordinary PCM WAVs
    /// (same header layout as the audible ones), byte-identical dither noise with a peak of 4 of 32768.
    #[test]
    #[ignore]
    fn real_data_placeholder_wavs_are_silent_in_the_install() {
        let set = PackSet::open(tmf_paths::find_packs(None).expect("Packs folder")).expect("packs");
        let peak = |name: &str| {
            let bytes = set.read(&format!("Interface\\Media\\Audio\\Sound\\Wav\\{name}")).expect(name);
            assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 1, "{name}: PCM format tag");
            let pcm = pcm::parse_wav(&bytes).expect(name);
            (bytes, pcm.frames.iter().flatten().fold(0.0f32, |a, &s| a.max(s.abs())))
        };
        let (finish, p) = peak("RaceFinish.wav");
        assert!(p < 8.0 / 32768.0, "{p}");
        for name in ["RaceNewRecord.wav", "RaceRaceDefeat.wav"] {
            let (b, p) = peak(name);
            assert!(p < 8.0 / 32768.0 && b == finish, "{name}");
        }
        assert!(peak("MenuDialogDisplayed.wav").1 < 8.0 / 32768.0);
        assert!(peak("RaceGo.wav").1 > 0.5);
    }

    #[test]
    #[ignore]
    fn real_data_horn_per_environment() {
        let set = PackSet::open(tmf_paths::find_packs(None).expect("Packs folder")).expect("packs");
        for (env, volume) in [("Stadium", 0.95), ("Speed", 0.6), ("Alpine", 0.95), ("Rally", 0.95), ("Island", 0.95)] {
            let bank = SoundBank::load(&set, env).unwrap();
            let horn = bank.horn.as_ref().unwrap_or_else(|| panic!("{env}: no horn"));
            assert!((0.2..2.0).contains(&horn.duration_s()), "{env}: {}", horn.duration_s());
            assert!((bank.volumes.horn - volume).abs() < 1e-3, "{env}: {}", bank.volumes.horn);
        }
    }

    #[test]
    #[ignore]
    fn real_data_event_sounds_levels_and_wheel_groups() {
        let set = PackSet::open(tmf_paths::find_packs(None).expect("Packs folder")).expect("packs");
        // Stadium: interface multi sound (normal, ahead, late) at volume 0.35, lap 0.7, brakes 0.1.
        let st = SoundBank::load(&set, "Stadium").unwrap();
        assert!(st.checkpoint.is_some() && st.checkpoint_ahead.is_some() && st.checkpoint_late.is_some());
        assert!((st.volumes.checkpoint - 0.35).abs() < 1e-3, "{}", st.volumes.checkpoint);
        assert!(st.lap.is_some() && (st.volumes.lap - 0.7).abs() < 1e-3);
        assert!((st.volumes.brakes - 0.1).abs() < 1e-3);
        assert!(!st.gear_change.is_empty() && (st.volumes.gear_change - 0.3).abs() < 1e-3, "{}", st.volumes.gear_change);
        assert!((st.levels.engine - 0.55).abs() < 1e-3 && (st.levels.vibration - 0.5).abs() < 1e-3);
        assert!((st.levels.body - 0.608).abs() < 1e-3 && (st.levels.wheels - 0.8).abs() < 1e-3);
        assert!((st.levels.wind - 1.0).abs() < 1e-3);
        let wind = st.wind_comp.as_ref().unwrap();
        assert_eq!(wind.fade, [70.0, 600.0, 8000.0, 12000.0]);
        let vib = st.vibration_comp.as_ref().unwrap();
        assert_eq!(vib.fade, [50.0, 600.0, 8000.0, 10000.0]);
        let (f, r) = (st.skid_front[16].as_ref().unwrap(), st.surfaces[16].skid.as_ref().unwrap());
        assert!((f.comp.volume - 0.7).abs() < 1e-3 && (r.comp.volume - 0.8).abs() < 1e-3);
        // Speed has its own checkpoint (0.5) and lap sound, without the ahead/late variants.
        let sp = SoundBank::load(&set, "Speed").unwrap();
        assert!(sp.checkpoint.is_some() && sp.checkpoint_ahead.is_none());
        assert!((sp.volumes.checkpoint - 0.5).abs() < 1e-3, "{}", sp.volumes.checkpoint);
        assert!(sp.lap.is_some());
        let rally = SoundBank::load(&set, "Rally").unwrap();
        assert!((rally.volumes.checkpoint - 1.0).abs() < 1e-3, "{}", rally.volumes.checkpoint);
    }

    #[test]
    fn garbled_component_is_rejected() {
        let mut c = default_component(Role::Low);
        c.volume = 1.0e-10;
        c.fade = [620544.3, 738.5, 5000.0, 8000.0];
        assert!(!c.is_plausible());
    }
}
