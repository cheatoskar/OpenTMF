//! TMVS GameNight ("Real night", plugin.cpp:8094-8118, 8168-8201) and EngineMoon ("Game moonlight",
//! plugin.cpp:8140-8166, engine.cpp:2715-2809): under a night sky a day map gets the light, fog and sky its weather has
//! at midnight; under the black hole the game's moon shines from there or is off.
//! Deviations: the lightmap stays the one of the map (the game bakes a map without a cached lightmap again, and every
//! map whose moon is changed); so the moon follows the look at once, not from the next map on. Lamps marked NightOnly
//! follow the map's own mood. With the chain off the map has its own light at once (in TMVS F7 keeps the midnight).

use crate::env::Environment;
use crate::tmvs::regs;
use glam::Vec3;
use tmf_shaderpack::TmvsValues;

/// plugin.cpp:8191: a look holds this long before a running map is relit.
const HOLD: f64 = 1.5;
/// plugin.cpp:8158: the moon stands at least 3 degrees up.
const MIN_UP: f32 = 0.0523;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Moon {
    Game,
    /// Towards the black hole.
    BlackHole(Vec3),
    Off,
}

/// What of the map's light is replaced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Light {
    pub midnight: bool,
    pub moon: Moon,
}

impl Light {
    const OWN: Light = Light { midnight: false, moon: Moon::Game };
}

pub(crate) struct Night {
    midnight: Option<Environment>,
    night_map: bool,
    /// Lit at midnight (`g_nightForced`); `None` until the first frame with the chain decides.
    lit: Option<bool>,
    since: Option<f64>,
    applied: Light,
    /// The map's own light while another one is in the renderer.
    own: Option<Environment>,
}

impl Night {
    pub(crate) fn new() -> Night {
        Night { midnight: None, night_map: false, lit: None, since: None, applied: Light::OWN, own: None }
    }

    /// A new map: its own light is in the renderer.
    pub(crate) fn load(&mut self, mood: Option<&tmf_mood::MoodParams>) {
        *self = Night {
            midnight: mood.and_then(|m| m.midnight.as_deref()).map(Environment::from_mood),
            night_map: mood.is_some_and(|m| m.day_x.value <= 0.25),
            ..Night::new()
        };
    }

    pub(crate) fn applied(&self) -> Light {
        self.applied
    }

    /// The light for this frame. `other`: the other side of the compare split, lit as decided for the first one.
    fn light(&mut self, t: Option<&TmvsValues>, now: f64, other: bool) -> Light {
        let Some(t) = t else { return Light::OWN };
        let want = self.midnight.is_some() && t.get("GameNight") > 0.5 && regs::sky_replaces_sun(t);
        let lit = *self.lit.get_or_insert(want);
        if want == lit {
            if !other {
                self.since = None;
            }
        } else if !other && now - *self.since.get_or_insert(now) >= HOLD {
            self.lit = Some(want);
            self.since = None;
        }
        let midnight = self.lit == Some(true);
        let mode = t.get("EngineMoon") as i32;
        let moon = if mode == 0 || !(midnight || self.night_map) || !regs::black_hole_lights(t) {
            Moon::Game
        } else if mode == 1 {
            Moon::BlackHole(moon_direction(t))
        } else {
            Moon::Off
        };
        Light { midnight, moon }
    }

    /// The renderer's light when it changes, else `None`.
    pub(crate) fn update(&mut self, t: Option<&TmvsValues>, now: f64, other: bool, current: &Environment) -> Option<Environment> {
        let light = self.light(t, now, other);
        if light == self.applied {
            return None;
        }
        let own = *self.own.get_or_insert(*current);
        self.applied = light;
        if light == Light::OWN {
            self.own = None;
            return Some(own);
        }
        let mut env = match &self.midnight {
            // What the mood's folder gives (textures of the map's own time of day) stays.
            Some(m) if light.midnight => Environment {
                clouds_gain: own.clouds_gain,
                vlit_ambient: own.vlit_ambient,
                water_fog: own.water_fog,
                prelight: own.prelight,
                ..*m
            },
            _ => own,
        };
        match light.moon {
            Moon::Game => {}
            Moon::BlackHole(d) => env.sun_dir = d,
            Moon::Off => env.sun_color = [0.0; 3],
        }
        Some(env)
    }
}

/// plugin.cpp:8154-8164.
fn moon_direction(t: &TmvsValues) -> Vec3 {
    let mut d = regs::black_hole_direction(t);
    if d[1] < MIN_UP {
        let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
        let k = if flat > 1e-4 { (1.0 - MIN_UP * MIN_UP).sqrt() / flat } else { 0.0 };
        d = [d[0] * k, if flat > 1e-4 { MIN_UP } else { 1.0 }, d[2] * k];
    }
    Vec3::from_array(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_mood::{Mood, MoodParams};

    fn values(set: &[(&str, f32)]) -> TmvsValues {
        let mut t = TmvsValues::default();
        for (k, v) in set {
            t.set(k, [*v, 0.0, 0.0, 0.0]);
        }
        t
    }

    fn day() -> (Night, Environment) {
        let mut m = MoodParams::defaults("Stadium", Mood::Day);
        m.midnight = Some(Box::new(MoodParams::defaults("Stadium", Mood::Night)));
        let mut n = Night::new();
        n.load(Some(&m));
        (n, Environment::from_mood(&m))
    }

    #[test]
    fn without_the_keys_the_map_keeps_its_light() {
        let (mut n, env) = day();
        assert!(n.update(None, 0.0, false, &env).is_none());
        assert!(n.update(Some(&values(&[("SkyMode", 2.0)])), 5.0, false, &env).is_none());
        assert!(n.update(Some(&values(&[("SkyMode", 1.0), ("GameNight", 1.0)])), 10.0, false, &env).is_none());
    }

    #[test]
    fn a_night_sky_lights_a_day_map_at_midnight_and_back() {
        let (mut n, env) = day();
        let night = values(&[("SkyMode", 2.0), ("GameNight", 1.0)]);
        let lit = n.update(Some(&night), 0.0, false, &env).expect("lit at load");
        assert!(lit.light_is_moon && lit.sun_color != env.sun_color);
        assert_eq!(lit.clouds_gain, env.clouds_gain);
        let off = values(&[("SkyMode", 1.0), ("GameNight", 1.0)]);
        assert!(n.update(Some(&off), 1.0, false, &lit).is_none(), "held for 1.5 s");
        assert_eq!(n.update(Some(&off), 2.6, false, &lit), Some(env));
        // The chain off: the map's light at once, and midnight again with it.
        assert!(n.update(Some(&night), 3.0, false, &env).is_none());
        assert!(n.update(Some(&night), 4.6, false, &env).is_some());
        assert_eq!(n.update(None, 4.7, false, &lit), Some(env));
        assert_eq!(n.update(Some(&night), 4.8, false, &env), Some(lit));
    }

    #[test]
    fn the_moon_shines_from_the_black_hole_or_is_off() {
        let m = MoodParams::defaults("Stadium", Mood::Night);
        let env = Environment::from_mood(&m);
        let mut n = Night::new();
        n.load(Some(&m));
        let mut t = values(&[("SkyMode", 3.0), ("EngineMoon", 1.0), ("BlackHoleElevation", -10.0), ("BlackHoleAzimuth", 90.0)]);
        let e = n.update(Some(&t), 0.0, false, &env).expect("moved");
        assert!((e.sun_dir.y - MIN_UP).abs() < 1e-6 && e.sun_dir.x > 0.99, "{}", e.sun_dir);
        assert_eq!(e.sun_color, env.sun_color);
        t.set("EngineMoon", [2.0, 0.0, 0.0, 0.0]);
        let e = n.update(Some(&t), 0.1, false, &e).expect("off");
        assert_eq!((e.sun_color, e.sun_dir), ([0.0; 3], env.sun_dir));
        assert_eq!(e.ambient_sky, env.ambient_sky);
        // No black hole: the game's moon.
        t.set("SkyMode", [2.0, 0.0, 0.0, 0.0]);
        assert_eq!(n.update(Some(&t), 0.2, false, &e), Some(env));
        // By day the sun stays.
        let (mut n, env) = day();
        let t = values(&[("SkyMode", 3.0), ("EngineMoon", 2.0)]);
        assert!(n.update(Some(&t), 0.0, false, &env).is_none());
    }
}
