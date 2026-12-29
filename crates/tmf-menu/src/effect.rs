//! Control effects: a style names a `CControlEffectMaster`, which holds one key track (`CControlEffectSimi`) per
//! control state. Focused text grows and pulses, blinking text fades, the countdown digits fade out.

use std::collections::HashMap;

use crate::archive::Value;
use crate::model::NodeRef;
use crate::scene::{ItemPath, Visual};

/// One key: scale about the centre of the control's text, opacity factor, and the colour the text goes to by `weight`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    pub time: f32,
    pub scale: [f32; 2],
    pub alpha: f32,
    pub weight: f32,
    pub color: [f32; 3],
}

impl Key {
    /// The 48 bytes of a key: time, x, y, rotation, scale, opacity, depth, weight, colour. No effect of the game
    /// moves or turns a text.
    fn read(f: &[f32]) -> Option<Key> {
        let f: &[f32; 12] = f.try_into().ok()?;
        Some(Key { time: f[0], scale: [f[4], f[5]], alpha: f[6], weight: f[8], color: [f[9], f[10], f[11]] })
    }

    fn mix(&self, to: &Key, k: f32) -> Key {
        let l = |a: f32, b: f32| a + (b - a) * k;
        Key {
            time: l(self.time, to.time),
            scale: [l(self.scale[0], to.scale[0]), l(self.scale[1], to.scale[1])],
            alpha: l(self.alpha, to.alpha),
            weight: l(self.weight, to.weight),
            color: std::array::from_fn(|i| l(self.color[i], to.color[i])),
        }
    }

    /// `color` under this key: towards the key's colour by its weight, opacity multiplied.
    pub fn tint(&self, color: [f32; 4]) -> [f32; 4] {
        let l = |i: usize| color[i] + (self.color[i] - color[i]) * self.weight;
        [l(0), l(1), l(2), color[3] * self.alpha]
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub keys: Vec<Key>,
    pub looped: bool,
}

impl Track {
    pub fn length(&self) -> f32 {
        self.keys.last().map_or(0.0, |k| k.time)
    }

    /// Linear between the keys; the last key stays unless the track is looped.
    pub fn sample(&self, t: f32) -> Option<Key> {
        let len = self.length();
        let t = if self.looped && len > 0.0 { t.max(0.0) % len } else { t };
        let next = self.keys.iter().position(|k| k.time > t).unwrap_or(self.keys.len());
        let Some(from) = next.checked_sub(1).and_then(|i| self.keys.get(i)) else { return self.keys.first().copied() };
        let Some(to) = self.keys.get(next) else { return Some(*from) };
        Some(from.mix(to, (t - from.time) / (to.time - from.time)))
    }

    fn read(r: &NodeRef) -> Option<Track> {
        let n = r.node()?;
        let keys = n.get("effect_keys")?.as_list()?.iter().map(|k| Key::read(k.as_floats()?)).collect::<Option<Vec<_>>>()?;
        (!keys.is_empty()).then(|| Track { keys, looped: n.u32("effect_loop") == Some(1) })
    }
}

/// Tracks of a `CControlEffectMaster`. The file holds them in another order than the modes count: the
/// control at rest (mode 7) comes before the shown one (mode 5).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Master {
    pub focused: Option<Track>,
    pub gain: Option<Track>,
    pub loss: Option<Track>,
    pub rest: Option<Track>,
    /// Runs once from the moment the control is shown.
    pub shown: Option<Track>,
}

impl Master {
    pub fn load(lib: &mut crate::archive::Library, r: &NodeRef) -> Option<Master> {
        let n = r.node()?;
        let slots: Vec<u32> = n.fields.iter().filter(|(k, _)| *k == "effect_modes").filter_map(|(_, v)| Value::as_node(v)).collect();
        let mut track = |i: usize| {
            let slot = slots.get(i).copied().filter(|s| *s != u32::MAX)?;
            Track::read(&crate::model::resolve(lib, &r.archive, slot)?)
        };
        Some(Master { focused: track(0), gain: track(1), loss: track(2), rest: track(5), shown: track(6) })
    }

    /// State of a text that is `lit` (focused, or on a chosen card) or not, and whether it still changes. The gain track
    /// runs once, then the focused one; the loss track runs once after the focus is gone.
    pub fn text(&self, lit: bool, since: Option<Since>, now: f32) -> Option<(Key, bool)> {
        if lit {
            let mut t = now;
            if let Some(Since::Gained(age)) = since {
                if let Some(g) = self.gain.as_ref().filter(|g| age < g.length()) {
                    return Some((g.sample(age)?, true));
                }
                t = age - self.gain.as_ref().map_or(0.0, Track::length);
            }
            let f = self.focused.as_ref()?;
            return Some((f.sample(t)?, f.looped && f.length() > 0.0));
        }
        if let Some(Since::Lost(age)) = since
            && let Some(l) = self.loss.as_ref().filter(|l| age < l.length())
        {
            return Some((l.sample(age)?, true));
        }
        let s = self.rest.as_ref()?;
        Some((s.sample(now)?, s.looped && s.length() > 0.0))
    }
}

/// Seconds since a control got or lost the focus.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Since {
    Gained(f32),
    Lost(f32),
}

/// When the controls of the page on screen got or lost the focus. The default clock stands still: a focused text shows
/// the start of its focused track.
#[derive(Debug, Clone, Default)]
pub struct FocusClock {
    now: f32,
    page: Option<String>,
    /// Focused now, and since when that is so.
    marks: HashMap<ItemPath, (bool, f32)>,
}

impl FocusClock {
    /// The states of the page `page` at `now` seconds. A new page starts without a history: what is focused there gains
    /// the focus now, nothing loses it.
    pub fn tick(&mut self, page: Option<&str>, visuals: &HashMap<ItemPath, Visual>, now: f32) {
        self.now = now;
        if self.page.as_deref() != page {
            self.page = page.map(str::to_string);
            self.marks.clear();
        }
        let lit = |p: &ItemPath| matches!(visuals.get(p), Some(Visual::Focus | Visual::Pressed));
        for (path, m) in &mut self.marks {
            if m.0 != lit(path) {
                *m = (!m.0, now);
            }
        }
        for path in visuals.keys().filter(|p| lit(p)) {
            if !self.marks.contains_key(path) {
                self.marks.insert(path.clone(), (true, now));
            }
        }
    }

    pub fn now(&self) -> f32 {
        self.now
    }

    pub fn since(&self, path: &[usize]) -> Option<Since> {
        self.marks.get(path).map(|&(lit, at)| if lit { Since::Gained(self.now - at) } else { Since::Lost(self.now - at) })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn key(time: f32, scale: f32, weight: f32, color: [f32; 3]) -> Key {
        Key { time, scale: [scale; 2], alpha: 1.0, weight, color }
    }

    /// Shaped like the focus effects of the game, with made-up values.
    pub(crate) fn master() -> Master {
        let (a, b) = ([0.0, 0.5, 1.0], [0.0, 0.0, 1.0]);
        Master {
            focused: Some(Track { keys: vec![key(0.0, 1.5, 1.0, a), key(0.5, 1.5, 1.0, b), key(1.0, 1.5, 1.0, a)], looped: true }),
            gain: Some(Track { keys: vec![key(0.0, 1.0, 0.0, b), key(0.1, 1.5, 1.0, b)], looped: false }),
            loss: Some(Track { keys: vec![key(0.0, 1.5, 1.0, b), key(0.4, 1.0, 0.0, b)], looped: false }),
            ..Default::default()
        }
    }

    #[test]
    fn a_track_is_linear_and_repeats_only_when_looped() {
        let m = master();
        let f = m.focused.as_ref().unwrap();
        assert!((f.sample(0.25).unwrap().color[1] - 0.25).abs() < 1e-6);
        assert!((f.sample(3.25).unwrap().color[1] - 0.25).abs() < 1e-5);
        let g = m.gain.as_ref().unwrap();
        assert_eq!(g.sample(9.0).unwrap(), g.keys[1]);
        assert_eq!(g.sample(-1.0).unwrap(), g.keys[0]);
    }

    #[test]
    fn focus_gains_pulses_and_fades() {
        let m = master();
        let (k, running) = m.text(true, Some(Since::Gained(0.05)), 7.0).unwrap();
        assert!(running && (k.weight - 0.5).abs() < 1e-5 && (k.scale[0] - 1.25).abs() < 1e-5);
        let (k, running) = m.text(true, Some(Since::Gained(0.6)), 7.0).unwrap();
        assert!(running && k.weight == 1.0 && k.color[1] < 0.01, "half a second into the pulse");
        let (k, running) = m.text(false, Some(Since::Lost(0.2)), 7.0).unwrap();
        assert!(running && (k.weight - 0.5).abs() < 1e-5);
        assert_eq!(m.text(false, Some(Since::Lost(0.4)), 7.0), None);
        assert_eq!(m.text(false, None, 7.0), None);
        // A chosen card goes on pulsing after the pointer left it.
        assert!(m.text(true, Some(Since::Lost(5.0)), 7.0).unwrap().1);
    }

    #[test]
    fn the_clock_keeps_running_while_a_page_is_rebuilt() {
        let focus = |p: usize| HashMap::from([(vec![p], Visual::Focus)]);
        let mut c = FocusClock::default();
        c.tick(Some("a"), &focus(1), 1.0);
        c.tick(Some("a"), &focus(1), 1.5);
        assert_eq!(c.since(&[1]), Some(Since::Gained(0.5)));
        c.tick(Some("a"), &focus(2), 2.0);
        assert_eq!((c.since(&[1]), c.since(&[2])), (Some(Since::Lost(0.0)), Some(Since::Gained(0.0))));
        // Pressing is no loss of the focus.
        c.tick(Some("a"), &HashMap::from([(vec![2], Visual::Pressed)]), 2.25);
        assert_eq!(c.since(&[2]), Some(Since::Gained(0.25)));
        c.tick(Some("b"), &focus(3), 3.0);
        assert_eq!((c.since(&[2]), c.since(&[3])), (None, Some(Since::Gained(0.0))));
    }

    #[test]
    fn the_colour_goes_to_the_key_by_its_weight() {
        let k = Key { time: 0.0, scale: [1.0; 2], alpha: 0.5, weight: 0.25, color: [1.0, 0.0, 0.0] };
        assert_eq!(k.tint([0.0, 1.0, 0.4, 0.8]), [0.25, 0.75, 0.3, 0.4]);
    }
}
