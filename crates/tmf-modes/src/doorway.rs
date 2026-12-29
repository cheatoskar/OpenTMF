//! The tail of a `gate` line: the opening of a block it fills ([`Fit`]), and what opens it without a switch ([`Opens`]).
//!
//! Every sine is rounded to `f32`, the rest is `+ - * /` and `sqrt`: all machines get the same bits.

use std::fmt;

use crate::machines::{BLADES, Door, HINGE, Part, blade_angle};
use crate::math::{self, V3};
use crate::objects::{GateKind, Spot};
use crate::rule::Rule;

/// Outline of an opening.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Form {
    #[default]
    Square,
    /// Upright walls with a round top.
    Arch,
    Round,
}

impl Form {
    pub const ALL: [Form; 3] = [Form::Square, Form::Arch, Form::Round];

    pub fn word(self) -> &'static str {
        match self {
            Form::Square => "square",
            Form::Arch => "arch",
            Form::Round => "round",
        }
    }

    pub fn of(word: &str) -> Option<Form> {
        Form::ALL.into_iter().find(|f| f.word() == word)
    }

    /// Seen along the opening, counter-clockwise, the middle of its foot at 0.
    pub fn outline(self, width: f32, height: f32) -> Vec<[f64; 2]> {
        let (w, h) = (f64::from(width) * 0.5, f64::from(height));
        // From the right, over the top.
        let bow = |x: f64, y: f64, middle: f64, from: f32, to: f32, parts: usize| -> Vec<[f64; 2]> {
            (0..=parts).map(|i| sin_cos(from + (to - from) * i as f32 / parts as f32)).map(|(s, c)| [x * c, middle + y * s]).collect()
        };
        match self {
            Form::Square => vec![[-w, 0.0], [w, 0.0], [w, h], [-w, h]],
            Form::Arch => {
                let top = w.min(h);
                let mut out = vec![[-w, 0.0], [w, 0.0]];
                // Without upright walls the bow begins at the foot.
                out.extend(bow(w, top, h - top, 0.0, 180.0, 14).into_iter().filter(|p| p[1] > 1e-4));
                out
            }
            Form::Round => {
                let mut out = bow(w, h * 0.5, h * 0.5, -90.0, 270.0, 24);
                out.pop();
                out
            }
        }
    }
}

/// Of an angle in degrees.
pub fn sin_cos(degrees: f32) -> (f64, f64) {
    let (s, c) = f64::from(degrees).to_radians().sin_cos();
    (f64::from(s as f32), f64::from(c as f32))
}

/// The gate fills an opening of this form, as wide and high as the gate. The spot is the middle of its foot; without
/// posts and beam, what moves goes into the walls around it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    pub form: Form,
    /// Degrees: the heading leads downwards by so much, and about the way through.
    pub pitch: f32,
    pub roll: f32,
}

impl Fit {
    pub(crate) fn parse<'a>(words: &mut impl Iterator<Item = &'a str>) -> Result<Fit, String> {
        let form = words.next().and_then(Form::of).ok_or("gate: `square`, `arch` or `round` expected")?;
        let mut number = || words.next().and_then(|w| w.parse().ok()).ok_or("gate: how the opening leans is missing");
        Ok(Fit { form, pitch: number()?, roll: number()? })
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        let fits = (-90.0..=90.0).contains(&self.pitch) && (-180.0..=180.0).contains(&self.roll);
        if fits { Ok(()) } else { Err("gate: an opening leans by up to 90 degrees and rolls by up to 180".into()) }
    }
}

impl fmt::Display for Fit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "in {} {} {}", self.form.word(), self.pitch, self.roll)
    }
}

/// Farthest edge of the area in front of a gate and behind it (m).
pub const MOST_ROOM: f32 = 200.0;

/// What opens a gate that asks no channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opens {
    /// Where cars count: how wide, how far in front of the gate (where the heading comes from) and behind it.
    pub area: V3,
    pub rule: Rule,
}

impl Opens {
    /// Opens in time for a car at 200 km/h.
    pub const AREA: V3 = [16.0, 60.0, 20.0];

    /// Whether a car on the area is all it asks for.
    pub fn for_cars(&self) -> bool {
        self.rule.conditions() == [ANY_CAR]
    }

    /// The words behind `opens`.
    pub fn parse<'a>(words: &mut impl Iterator<Item = &'a str>) -> Result<Opens, String> {
        let mut number = || words.next().and_then(|w| w.parse().ok()).ok_or("gate: a size of its area is missing");
        let area = [number()?, number()?, number()?];
        Ok(Opens { area, rule: Rule::parse(words).map_err(|e| format!("gate: {e}"))? })
    }

    pub fn check(&self) -> Result<(), String> {
        let [across, before, behind] = self.area;
        let room = 0.0..=MOST_ROOM;
        if !((1.0..=MOST_ROOM).contains(&across) && room.contains(&before) && room.contains(&behind) && before + behind >= 1.0) {
            return Err(format!("gate: its area is 1 to {MOST_ROOM} m wide and up to {MOST_ROOM} m long on either side"));
        }
        self.rule.check().map_err(|e| format!("gate: {e}"))
    }
}

/// One car or more.
pub const ANY_CAR: crate::rule::Condition = crate::rule::Condition::is(crate::rule::What::Cars { least: 1, most: crate::objects::MAX_CARS });

impl fmt::Display for Opens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [across, before, behind] = self.area;
        write!(f, "opens {across} {before} {behind} {}", self.rule)
    }
}

/// The gate's own axes in the world: across, up and along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub at: V3,
    pub axes: [V3; 3],
}

impl Frame {
    pub fn of(spot: &Spot, fit: Option<Fit>) -> Frame {
        let [s, _, c] = spot.forward();
        let upright = [[c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]];
        let Some(fit) = fit else { return Frame { at: spot.ground, axes: upright } };
        let ((sp, cp), (sr, cr)) = (sin_cos(fit.pitch), sin_cos(fit.roll));
        let ([sp, cp], [sr, cr]) = ([sp as f32, cp as f32], [sr as f32, cr as f32]);
        let along = [s * cp, -sp, c * cp];
        let across = upright[0];
        let up = math::cross(along, across);
        let rolled = |a: V3, b: V3| math::add(math::scale(a, cr), math::scale(b, sr));
        Frame { at: spot.ground, axes: [rolled(across, up), rolled(up, math::scale(across, -1.0)), along] }
    }

    pub fn local(&self, p: V3) -> V3 {
        let d = math::sub(p, self.at);
        self.axes.map(|a| math::dot(a, d))
    }

    pub fn turned(&self, v: V3) -> V3 {
        math::add(math::add(math::scale(self.axes[0], v[0]), math::scale(self.axes[1], v[1])), math::scale(self.axes[2], v[2]))
    }

    pub fn world(&self, p: V3) -> V3 {
        math::add(self.at, self.turned(p))
    }
}

/// The spot and lean of an opening whose foot is at `at`, with these axes of length 1.
pub fn place(at: V3, [across, up, along]: [V3; 3]) -> (Spot, [f32; 2]) {
    let degrees = |s: f32, c: f32| f64::from(s).atan2(f64::from(c)).to_degrees() as f32;
    let level = (along[0] * along[0] + along[2] * along[2]).sqrt();
    let pitch = degrees(-along[1], level);
    // Straight down the heading is that of its other axis.
    if level < 1e-3 {
        let up = math::scale(up, if along[1] < 0.0 { 1.0 } else { -1.0 });
        return (Spot { ground: at, heading: crate::objects::turn(degrees(up[0], up[2])) }, [pitch, 0.0]);
    }
    let heading = degrees(along[0], along[2]);
    let level = Frame::of(&Spot { ground: at, heading }, Some(Fit { pitch, ..Fit::default() }));
    let roll = degrees(math::dot(across, level.axes[1]), math::dot(across, level.axes[0]));
    (Spot { ground: at, heading: crate::objects::turn(heading) }, [pitch, roll])
}

/// So far into the walls, so that no rounding leaves a gap.
const INTO: f64 = 0.02;
/// Upright cuts through one half of a bow.
const STRIPS: usize = 8;
/// Parts of a blade side by side.
const SIDE_BY_SIDE: usize = 3;
/// Half a blade covers so much across for each metre out of the middle.
const SECTOR: f64 = 0.414_213_562_373_095;

/// Lowest and highest v of the outline between two values of u.
fn span(line: &[[f64; 2]], [from, to]: [f64; 2]) -> Option<[f64; 2]> {
    let mut out: Option<[f64; 2]> = None;
    for (i, a) in line.iter().enumerate() {
        let b = line[(i + 1) % line.len()];
        let (a, b) = if a[0] <= b[0] { (*a, b) } else { (b, *a) };
        if b[0] < from || a[0] > to {
            continue;
        }
        let at = |u: f64| if b[0] - a[0] < 1e-9 { [a[1].min(b[1]), a[1].max(b[1])] } else { [a[1] + (b[1] - a[1]) * ((u - a[0]) / (b[0] - a[0])).clamp(0.0, 1.0); 2] };
        for v in at(from).into_iter().chain(at(to)) {
            out = Some(out.map_or([v; 2], |[l, h]| [l.min(v), h.max(v)]));
        }
    }
    out
}

/// What of a gate in an opening stops a car while it is `shut` (0 open to 1).
pub(crate) fn leaves(d: &Door, fit: Fit, shut: f32, half: f32, out: &mut Vec<Part>) {
    if shut <= 0.0 {
        return;
    }
    let frame = Frame::of(&d.spot, Some(fit));
    let line = fit.form.outline(d.width, d.height);
    let (w, h, shut) = (0.5 * f64::from(d.width), f64::from(d.height), f64::from(shut));
    // From and to across and up, about `middle` turned so that its up is `up`.
    let mut wall = |middle: f64, up: [f64; 2], x: [f64; 2], y: [f64; 2]| {
        if x[1] - x[0] > 1e-3 && y[1] - y[0] > 1e-3 {
            let (u, v) = (0.5 * (x[0] + x[1]), 0.5 * (y[0] + y[1]));
            let at = [(up[1] * u + up[0] * v) as f32, (middle - up[0] * u + up[1] * v) as f32, 0.0];
            let up = frame.turned([up[0] as f32, up[1] as f32, 0.0]);
            out.push(Part { center: frame.world(at), up, forward: frame.axes[2], half: [(0.5 * (x[1] - x[0])) as f32, (0.5 * (y[1] - y[0])) as f32, half] });
        }
    };
    let cuts: Vec<f64> = if fit.form == Form::Square { vec![0.0, w] } else { (0..=STRIPS).map(|k| w * sin_cos(90.0 * k as f32 / STRIPS as f32).0).collect() };
    match d.kind {
        GateKind::Bars => {}
        GateKind::Slide | GateKind::Roll => {
            let slides = d.kind == GateKind::Slide;
            // The leaves overlap a little in the middle.
            let (inner, bottom) = if slides { (w * (1.0 - shut) - 0.01, -INTO) } else { (-0.01, if shut >= 1.0 { -INTO } else { h * (1.0 - shut) }) };
            for side in [-1.0, 1.0] {
                for c in cuts.windows(2) {
                    let (a, b) = (if c[0] <= 0.0 { inner } else { c[0].max(inner) }, c[1] + if c[1] >= w { INTO } else { 0.0 });
                    let x = if side < 0.0 { [-b, -a] } else { [a, b] };
                    let within = |v: f64| v.clamp(-w, w);
                    if let Some([low, high]) = span(&line, [within(x[0]), within(x[1])]).filter(|_| b > a) {
                        wall(0.0, [0.0, 1.0], x, [(low - INTO).max(bottom), high + INTO]);
                    }
                }
            }
        }
        GateKind::Iris => {
            let r = reach(&line, h);
            let turned = Door::turned(shut as f32);
            let open = f64::from(HINGE) * r * f64::from(turned.sin() as f32);
            for i in 0..BLADES {
                // Out of the middle, through the edge of the blade.
                let (s, c) = (blade_angle(i) + turned).sin_cos();
                let up = [f64::from(s as f32), -f64::from(c as f32)];
                let seen: Vec<[f64; 2]> = line.iter().map(|p| [p[0] * up[1] - (p[1] - 0.5 * h) * up[0], p[0] * up[0] + (p[1] - 0.5 * h) * up[1]]).collect();
                let edge = SECTOR * r + INTO;
                for k in 0..SIDE_BY_SIDE {
                    let x = [k, k + 1].map(|k| edge * (2.0 * k as f64 / SIDE_BY_SIDE as f64 - 1.0));
                    if let Some([_, high]) = span(&seen, x) {
                        wall(0.5 * h, up, x, [open, high + INTO]);
                    }
                }
            }
        }
    }
}

/// From the middle of a round gate to the farthest corner of the opening.
pub fn reach(line: &[[f64; 2]], height: f64) -> f64 {
    line.iter().map(|p| (p[0] * p[0] + (p[1] - 0.5 * height) * (p[1] - 0.5 * height)).sqrt()).fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::{Course, Object};

    fn gate(kind: GateKind, form: Form, [width, height]: [f32; 2], [heading, pitch, roll]: [f32; 3]) -> Door {
        Door { spot: Spot { ground: [100.0, 20.0, -50.0], heading }, width, height, kind, fit: Some(Fit { form, pitch, roll }) }
    }

    fn inside(line: &[[f64; 2]], p: [f64; 2], by: f64) -> bool {
        (0..line.len()).all(|i| {
            let (a, b) = (line[i], line[(i + 1) % line.len()]);
            let way = [b[0] - a[0], b[1] - a[1]];
            let long = (way[0] * way[0] + way[1] * way[1]).sqrt();
            long < 1e-9 || (way[0] * (p[1] - a[1]) - way[1] * (p[0] - a[0])) / long >= by
        })
    }

    fn hits(parts: &[Part], p: V3) -> bool {
        parts.iter().any(|b| {
            let d = math::sub(p, b.center);
            [math::cross(b.up, b.forward), b.up, b.forward].iter().zip(b.half).all(|(a, h)| math::dot(d, *a).abs() <= h + 1e-4)
        })
    }

    /// The part of the opening that is still free, as the picture shows it.
    fn free(d: &Door, line: &[[f64; 2]], shut: f64, [x, y]: [f64; 2], by: f64) -> bool {
        let (w, h) = (0.5 * f64::from(d.width), f64::from(d.height));
        match d.kind {
            GateKind::Slide => x.abs() < w * (1.0 - shut) + by,
            GateKind::Roll => y < h * (1.0 - shut) + by,
            GateKind::Iris => {
                let turned = Door::turned(shut as f32);
                let open = f64::from(HINGE) * reach(line, h) * turned.sin();
                (0..BLADES).all(|i| {
                    let (s, c) = (blade_angle(i) + turned).sin_cos();
                    x * s - (y - 0.5 * h) * c < open + by
                })
            }
            GateKind::Bars => true,
        }
    }

    #[test]
    fn a_gate_fills_its_opening_and_leaves_free_what_it_shows_free() {
        for kind in &GateKind::ALL[1..] {
            for form in Form::ALL {
                for (size, lean) in [([12.0, 8.0], [0.0; 3]), ([8.0, 8.0], [37.0, 0.0, 0.0]), ([6.0, 20.0], [200.0, 30.0, -20.0]), ([30.0, 5.0], [90.0, 90.0, 0.0]), ([3.0, 3.0], [300.0, -90.0, 170.0])] {
                    let d = gate(*kind, form, size, lean);
                    let line = form.outline(size[0], size[1]);
                    let frame = Frame::of(&d.spot, d.fit);
                    for shut in [0.0f32, 0.1, 0.35, 0.5, 0.77, 0.98, 1.0] {
                        let mut parts = Vec::new();
                        d.parts(shut, &mut parts);
                        assert_eq!(parts.is_empty(), shut == 0.0);
                        assert!(parts.len() <= 2 * STRIPS.max(SIDE_BY_SIDE * BLADES / 2));
                        for i in 0..=60 {
                            for k in 0..=60 {
                                let p = [(i as f64 / 60.0 - 0.5) * f64::from(size[0]), k as f64 / 60.0 * f64::from(size[1])];
                                if !inside(&line, p, 0.0) {
                                    continue;
                                }
                                let at = |z: f32| frame.world([p[0] as f32, p[1] as f32, z]);
                                let hit = [-0.45, 0.0, 0.45].map(|z| hits(&parts, at(z)));
                                let what = format!("{kind:?} {form:?} {size:?} {lean:?} shut {shut} at {p:?}");
                                if shut >= 1.0 || !free(&d, &line, f64::from(shut), p, 0.02) {
                                    assert_eq!(hit, [true; 3], "gap: {what}");
                                } else if free(&d, &line, f64::from(shut), p, -0.03) {
                                    assert_eq!(hit, [false; 3], "blocked: {what}");
                                }
                            }
                        }
                        // It ends in the walls close by.
                        let far = |p: &Part| {
                            let c = frame.local(p.center);
                            let up = [math::dot(p.up, frame.axes[0]), math::dot(p.up, frame.axes[1])];
                            let corners = [[-1.0f32, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[x, y]| {
                                let (x, y) = (x * p.half[0], y * p.half[1]);
                                [f64::from(c[0] + up[1] * x + up[0] * y), f64::from(c[1] - up[0] * x + up[1] * y)]
                            });
                            corners.into_iter().all(|q| inside(&line, q, -0.3 * reach(&line, f64::from(size[1]))))
                        };
                        assert!(parts.iter().all(far), "{kind:?} {form:?} {size:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_place_of_an_opening_is_found_from_its_axes() {
        for heading in [0.0f32, 45.0, 180.0, 271.5] {
            for pitch in [-90.0f32, -33.0, 0.0, 12.0, 90.0] {
                for roll in [-170.0f32, 0.0, 25.0] {
                    let spot = Spot { ground: [1.0, 2.0, 3.0], heading };
                    let f = Frame::of(&spot, Some(Fit { form: Form::Arch, pitch, roll }));
                    let (s, [p, r]) = place(spot.ground, f.axes);
                    let g = Frame::of(&s, Some(Fit { form: Form::Arch, pitch: p, roll: r }));
                    let far = (0..3).map(|i| math::distance(f.axes[i], g.axes[i])).fold(0.0, f32::max);
                    assert!(far < 2e-3, "{heading} {pitch} {roll}: {s:?} {p} {r}, {far}");
                }
            }
        }
        // As the spot itself sees it, to the last bit.
        let mut x = 3u64;
        for i in 0..2000 {
            x = crate::rng::mix(x, i);
            let v = |k: u32| ((x >> (k * 12) & 0xfff) as f32 - 2048.0) * 0.37;
            let spot = Spot { ground: [v(0), v(1), v(2)], heading: v(3).rem_euclid(360.0) };
            assert_eq!(Frame::of(&spot, None).local([v(1), v(2), v(4)]), spot.local([v(1), v(2), v(4)]));
        }
    }

    #[test]
    fn the_tail_of_a_gate_reads_back_as_written() {
        let read = |t: &str| Course::parse(&format!("opentmf-mode 2\n{t}"));
        for t in [
            "gate 1 2 3 0 16 4 1 iris in round 0 0",
            "gate 1 2 3 90 16 4 1 slide in arch -12.5 3",
            "gate 1 2 3 0 16 4 1 bars opens 16 60 20 all hold cars 1 16",
            "gate 1 2 3 0 16 4 0 roll in square 90 0 opens 12 40 0 any 2.5 speed 200 1000 not on 5",
        ] {
            let c = read(t).unwrap_or_else(|e| panic!("{t}: {e}"));
            assert_eq!(c.objects.get(0).unwrap().to_string(), t);
            assert!(c.needs("machines") && !c.needs("coop") && Course::parse(&c.to_string()).unwrap().objects == c.objects);
        }
        assert!(!read("gate 1 2 3 0 16 4 1").unwrap().needs("machines"));
        for t in [
            "gate 1 2 3 0 16 4 1 in round 0 0", "gate 1 2 3 0 16 4 1 bars in round 0 0", "gate 1 2 3 0 16 4 1 iris in round", "gate 1 2 3 0 16 4 1 iris in oval 0 0", "gate 1 2 3 0 16 4 1 iris in round 91 0",
            "gate 1 2 3 0 16 4 1 iris in round nan 0", "gate 1 2 3 0 16 4 1 iris in round 0 181", "gate 1 2 3 0 2 4 1 iris in round 0 0", "gate 1 2 3 0 16 4 1 iris in round 0 0 1",
            "gate 1 2 3 0 16 4 1 roll opens 16 60 20", "gate 1 2 3 0 16 4 1 roll opens 0 60 20 all hold on 1", "gate 1 2 3 0 16 4 1 roll opens 16 0 0 all hold on 1", "gate 1 2 3 0 16 4 1 roll opens 16 inf 0 all hold on 1",
            "gate 1 2 3 0 16 4 1 roll opens 16 60 -1 all hold on 1", "gate 1 2 3 0 16 4 1 roll opens 16 60 20 all hold on 64", "gate 1 2 3 0 16 4 1 roll opens 16 60 20 all hold on 1 in round 0 0",
        ] {
            assert!(read(t).is_err(), "{t}");
        }
        let Some(Object::Gate { opens: Some(o), .. }) = read("gate 1 2 3 0 16 4 1 bars opens 16 60 20 all 3 cars 1 16").unwrap().objects.get(0).copied() else { panic!() };
        assert!(o.for_cars());
    }
}
