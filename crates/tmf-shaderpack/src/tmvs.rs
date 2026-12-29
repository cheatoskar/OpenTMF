//! TMVS settings the host renders itself (docs/PLUGIN-API.md 8.6): a pack param with `"host": "tmvs.<Key>"` drives the
//! host's port of that TMVS setting. Key, range and meaning as TMVS `src/config.cpp` `fields()`, defaults as
//! `src/settings.h`. Without such a param the host's TMVS chain stays off and the frame is drawn as without it.

/// One TMVS setting the host knows.
#[derive(Clone, Copy, Debug)]
pub struct TmvsKey {
    pub key: &'static str,
    pub min: f32,
    pub max: f32,
    /// TMVS's default (`settings.h`).
    pub default: f32,
    /// The value while no active pack sets the key: 0 for an effect's strength (off), the default for a shape.
    pub absent: f32,
}

const fn k(key: &'static str, min: f32, max: f32, default: f32, absent: f32) -> TmvsKey {
    TmvsKey { key, min, max, default, absent }
}

/// Colour keys carry rgb (vec4 params); the others one value.
pub const TMVS_COLORS: [&str; 4] = ["SunColor", "SkyColor", "GhostColor", "TrailColor"];

pub const TMVS_KEYS: &[TmvsKey] = &[
    // Lighting
    k("ShadowStrength", 0.0, 1.0, 0.95, 0.0),
    k("LongShadows", 0.0, 1.0, 0.8, 0.0),
    k("NeonLight", 0.0, 2.0, 0.6, 0.0),
    k("GlobalIllumination", 0.0, 2.0, 0.5, 0.0),
    k("SunLight", 0.0, 1.5, 0.6, 0.0),
    k("AmbientTint", 0.0, 1.5, 0.55, 0.0),
    k("ShadowLength", 1.0, 30.0, 9.0, 9.0),
    k("LongShadowRange", 30.0, 250.0, 120.0, 120.0),
    k("LongShadowQuality", 0.0, 1.0, 1.0, 1.0),
    k("ShadowFilter", 0.0, 1.0, 1.0, 1.0),
    k("AORadius", 0.3, 5.0, 1.6, 1.6),
    k("SunColor", 0.0, 1.0, 1.0, 1.0),
    k("GameSunColor", 0.0, 1.0, 0.7, 0.7),
    k("SkyColor", 0.0, 1.0, 0.55, 0.55),
    k("SunElevation", -1.0, 90.0, -1.0, -1.0),
    k("SunAzimuth", -1.0, 360.0, 0.0, 0.0),
    k("CasterShadows", 0.0, 1.0, 1.0, 0.0),
    k("CasterAlphaTest", 0.0, 1.0, 1.0, 1.0),
    // Sky
    k("SkyMode", 0.0, 5.0, 0.0, 0.0),
    k("SkyEnhance", 0.0, 1.0, 0.6, 0.0),
    k("SkyBrightness", 0.2, 3.0, 1.0, 1.0),
    k("SkyNight", -1.0, 1.0, -1.0, -1.0),
    k("NightDepth", 0.0, 1.0, 0.25, 0.25),
    k("SkyRotation", 0.0, 360.0, 0.0, 0.0),
    k("SunGlow", 0.0, 2.0, 0.9, 0.0),
    k("CloudAmount", 0.0, 1.0, 0.5, 0.5),
    k("StarAmount", 0.0, 3.0, 1.0, 1.0),
    k("AuroraSpeed", 0.0, 4.0, 1.0, 1.0),
    k("SkyEffectSize", 0.0, 6.0, 1.0, 1.0),
    k("BlackHoleAzimuth", 0.0, 360.0, 0.0, 0.0),
    k("BlackHoleElevation", -10.0, 60.0, 15.6, 15.6),
    k("PlanetType", 0.0, 3.0, 0.0, 0.0),
    k("PlanetSize", 0.0, 2.5, 0.0, 0.0),
    k("PlanetView", 0.0, 2.0, 1.0, 1.0),
    k("PlanetAzimuth", 0.0, 360.0, 35.0, 35.0),
    k("PlanetElevation", -10.0, 60.0, 14.0, 14.0),
    k("VolumetricClouds", 0.0, 1.0, 0.0, 0.0),
    k("CloudCoverage", 0.05, 1.0, 0.45, 0.45),
    k("CloudHeight", 300.0, 4000.0, 1600.0, 1600.0),
    // Haze and light shafts
    k("FogDensity", 0.0, 6.0, 0.35, 0.0),
    k("HazeDistance", 0.1, 1.0, 1.0, 1.0),
    k("FogHeightFalloff", 0.0, 3.0, 0.6, 0.6),
    k("FogSunScatter", 0.0, 2.0, 0.7, 0.0),
    k("VolumetricLight", 0.0, 2.0, 0.6, 0.0),
    // Bloom and lens (light above white)
    k("HighlightBoost", 0.0, 8.0, 3.5, 0.0),
    k("BorderGlow", 0.0, 5.0, 1.0, 1.0),
    k("Floodlights", 0.0, 3.0, 1.0, 1.0),
    k("LampGlare", 0.0, 1.0, 0.7, 0.0),
    k("LampHaze", 0.0, 4.0, 1.0, 0.0),
    k("LampSkyHalos", 0.0, 1.0, 0.0, 0.0),
    k("CarHeadlights", 0.0, 1.0, 0.0, 0.0),
    k("CarHeadlightRange", 20.0, 200.0, 90.0, 90.0),
    k("CarHeadlightBeam", 0.0, 1.0, 0.5, 0.5),
    // Neon trail. No TrailKeepRuns: earlier runs' lines are driving lines (PLUGIN-API.md 10).
    k("NeonTrail", 0.0, 3.0, 0.0, 0.0),
    k("TrailColor", 0.0, 1.0, 1.0, 1.0),
    k("TrailWidth", 0.05, 1.0, 0.2, 0.2),
    k("TrailTyres", 0.0, 1.0, 1.0, 1.0),
    k("TrailDuration", 0.0, 120.0, 0.0, 0.0),
    k("GameHdr", 0.0, 1.0, 1.0, 0.0),
    // Game integration: the material mask (lamps, cars, glass, grass, dirt, water, neon strips, booster pads) from
    // the materials instead of guessed from pixels; on without a pack setting it, as in TMVS.
    k("GameMaterials", 0.0, 1.0, 1.0, 1.0),
    k("GameNight", 0.0, 1.0, 1.0, 0.0),
    k("EngineMoon", 0.0, 2.0, 1.0, 0.0),
    // Also without a pack value the sea loses the sunset under a night sky; only a set key hides the painted horizon
    // and the sun's flare (`has`).
    k("GameSkyClouds", 0.0, 1.0, 0.0, 0.0),
    // Weather and surfaces
    k("Rain", 0.0, 2.0, 0.0, 0.0),
    k("Snow", 0.0, 2.0, 0.0, 0.0),
    k("Wetness", 0.0, 1.0, 0.0, 0.0),
    k("Puddles", 0.0, 1.0, 0.0, 0.0),
    k("SnowCover", 0.0, 1.0, 0.0, 0.0),
    k("Lightning", 0.0, 1.0, 0.0, 0.0),
    k("Wind", 0.0, 1.0, 0.5, 0.5),
    k("LensDrops", 0.0, 1.0, 0.0, 0.0),
    k("WeatherShelter", 0.0, 1.0, 1.0, 1.0),
    k("Spray", 0.0, 1.0, 0.0, 0.0),
    k("WeatherSound", 0.0, 2.0, 0.45, 0.0),
    k("Reflections", 0.0, 2.0, 0.0, 0.0),
    k("ReflectionBlur", 0.0, 1.0, 0.35, 0.35),
    k("WaterSurfaces", 0.0, 1.0, 1.0, 0.0),
    k("WaterClarity", 0.0, 1.0, 0.5, 0.0),
    k("WaterLook", 0.0, 3.0, 3.0, 3.0),
    k("WaterCalm", 0.0, 1.0, 0.7, 0.7),
    k("WaterSplash", 0.0, 1.0, 0.6, 0.0),
    k("CleanWater", 0.0, 1.0, 1.0, 0.0),
    k("WaterFarReflections", 0.0, 1.0, 1.0, 0.0),
    k("SharpWaterMirror", 0.0, 1.0, 1.0, 0.0),
    k("GrassDetail", 0.0, 1.0, 0.0, 0.0),
    k("MowingStripes", 0.0, 1.0, 0.5, 0.0),
    // Cinematic and image quality
    k("MotionBlur", 0.0, 1.5, 0.0, 0.0),
    k("CinematicOnlyInReplays", 0.0, 1.0, 1.0, 1.0),
    k("FocusDistance", 0.0, 200.0, 0.0, 0.0),
    k("DofAutofocus", 0.0, 1.0, 0.0, 0.0),
    k("TAA", 0.0, 1.0, 0.0, 0.0),
    k("TAAJitter", 0.0, 1.0, 1.0, 1.0),
    k("TAASharpen", 0.0, 1.0, 0.5, 0.5),
    k("TAACrisp", 0.0, 1.0, 0.0, 0.0),
    k("TAARawSamples", 0.0, 1.0, 0.0, 0.0),
    k("Quality", 0.0, 2.0, 2.0, 2.0),
    k("RenderScale", 0.5, 1.0, 1.0, 1.0),
    k("FsrSharpness", 0.0, 1.0, 0.8, 0.8),
    // Not set by a pack: the graphics option's samples (`driven`). TMVS's menu starts at 2, its settings.ini at 0.
    k("MSAASamples", 0.0, 8.0, 4.0, 0.0),
    // Engine side (machine settings in TMVS, config.cpp isSystemField): off while no pack sets them.
    k("RoadSheenFix", 0.0, 1.0, 1.0, 0.0),
    k("TextureFiltering", 0.0, 16.0, 0.0, 0.0),
    k("ViewDistance", 0.0, 4.0, 0.0, 0.0),
    k("GhostTint", 0.0, 1.0, 0.0, 0.0),
    k("GhostColor", 0.0, 1.0, 1.0, 1.0),
    k("GhostVisibility", 0.0, 1.0, 0.5, 0.5),
    k("DebugView", 0.0, 8.0, 0.0, 0.0),
    // TMVS settings.h:20 (F7, overlay.cpp:435): 0 stops the host's TMVS parts as well.
    k("Enabled", 0.0, 1.0, 1.0, 1.0),
    // TMVS preset field without an ini key (config.cpp:1806, Golden Hour 7): the clear sky's colours as for a sun
    // this many degrees lower, not below 8 degrees (pipeline.cpp:830-838).
    k("SkyColorDrop", 0.0, 30.0, 0.0, 0.0),
    // Photo mode ([General] in TMVS's settings.ini, config.cpp:2295-2306): the client's `photo.rs` reads them.
    k("PhotoAuto", 0.0, 1.0, 0.0, 0.0),
    k("PhotoHideHud", 0.0, 1.0, 1.0, 1.0),
    k("PhotoHideCar", 0.0, 1.0, 0.0, 0.0),
    k("PhotoTiles", 2.0, 4.0, 2.0, 2.0),
    k("PhotoDof", 0.0, 1.0, 0.5, 0.5),
    k("SplitPhotoLabels", 0.0, 1.0, 1.0, 1.0),
    k("MapFileNames", 0.0, 1.0, 1.0, 1.0),
    // Video page (config.cpp:136-151): the client's video export reads them, no pass does.
    k("VideoCodec", 0.0, 3.0, 1.0, 1.0),
    k("VideoQuality", 0.0, 100.0, 80.0, 80.0),
    k("VideoBitrate", 0.0, 200.0, 0.0, 0.0),
    k("Video10Bit", 0.0, 1.0, 0.0, 0.0),
    k("VideoEncoder", 0.0, 1.0, 0.0, 0.0),
    k("VideoFfmpegPreset", 0.0, 2.0, 1.0, 1.0),
    k("VideoOwnFrames", 0.0, 1.0, 1.0, 1.0),
    k("VideoShutter", 45.0, 360.0, 360.0, 360.0),
    k("VideoAspect", 0.0, 2.0, 0.0, 0.0),
    // Ours: TMVS always exports at its highest quality (plugin.cpp:6246).
    k("VideoExportBest", 0.0, 1.0, 1.0, 1.0),
    // TMVS 2.3.1. The client's lightmap reads the second one while a track loads, no pass does.
    k("RealisticClouds", 0.0, 1.0, 1.0, 1.0),
    k("EvenBlockLight", 0.0, 1.0, 1.0, 1.0),
];

pub const TMVS_COUNT: usize = TMVS_KEYS.len();

/// Index of `key` in [`TMVS_KEYS`].
pub fn tmvs_index(key: &str) -> Option<usize> {
    TMVS_KEYS.iter().position(|t| t.key == key)
}

/// The host name of a key (`tmvs.FogDensity`) to its index.
pub fn tmvs_host_index(host: &str) -> Option<usize> {
    host.strip_prefix("tmvs.").and_then(tmvs_index)
}

/// TMVS settings a pack set (rgb for the colours, x for the rest); `None` = not driven by a pack.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TmvsValues(pub [Option<[f32; 4]>; TMVS_COUNT]);

impl Default for TmvsValues {
    fn default() -> Self {
        TmvsValues([None; TMVS_COUNT])
    }
}

impl TmvsValues {
    /// A pack drives at least one key of the image and `Enabled` is not 0: the host's TMVS chain runs.
    pub fn any(&self) -> bool {
        self.0.iter().zip(TMVS_KEYS).any(|(v, k)| v.is_some() && !k.key.starts_with("Video")) && self.get("Enabled") > 0.5
    }

    /// A pack set `key`.
    pub fn has(&self, key: &str) -> bool {
        tmvs_index(key).is_some_and(|i| self.0[i].is_some())
    }

    /// A pack set `Enabled` to 0 (F7 in TMVS): its image is the one without it.
    pub fn off(&self) -> bool {
        self.get("Enabled") <= 0.5
    }

    /// The value of `key` (clamped to its range), or its `absent` value (also for a value that is not finite).
    pub fn get(&self, key: &str) -> f32 {
        let Some(i) = tmvs_index(key) else { return 0.0 };
        let t = &TMVS_KEYS[i];
        self.0[i].filter(|v| v[0].is_finite()).map_or(t.absent, |v| v[0].clamp(t.min, t.max))
    }

    /// A pack sets `key`.
    pub fn driven(&self, key: &str) -> bool {
        tmvs_index(key).is_some_and(|i| self.0[i].is_some_and(|v| v[0].is_finite()))
    }

    pub fn color(&self, key: &str) -> [f32; 3] {
        let i = tmvs_index(key);
        match (key, i.and_then(|i| self.0[i])) {
            (_, Some(v)) => [v[0], v[1], v[2]].map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 }),
            ("SunColor", None) => [1.0, 0.86, 0.66],
            ("GhostColor", None) => [1.0, 0.25, 0.2],
            ("TrailColor", None) => [0.1, 0.65, 1.0],
            _ => [0.55, 0.72, 1.0],
        }
    }

    pub fn set(&mut self, key: &str, v: [f32; 4]) {
        if let Some(i) = tmvs_index(key) {
            self.0[i] = Some(v);
        }
    }

    /// Keys of `later` win.
    pub fn merge(&mut self, later: &TmvsValues) {
        for (a, b) in self.0.iter_mut().zip(later.0.iter()) {
            if b.is_some() {
                *a = *b;
            }
        }
    }
}
