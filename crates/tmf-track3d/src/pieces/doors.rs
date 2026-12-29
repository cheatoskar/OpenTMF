//! Gates in the openings of blocks ([`OwnGate`]). The track keeps them with the opening, so whatever happens to the block
//! happens to them too. What the rules and the physics see are ordinary `gate` lines among the objects of the track,
//! made of them by whoever saves the track ([`gates`]).

use std::fmt;

use glam::Vec3;
use tmf_modes::doorway::{self, Fit, Opens};
use tmf_modes::objects::{GATE_SIZES, GateKind, MAX_CHANNEL, Object};

use super::cut::{Form, Opening};
use super::tunnel::{Bore, Tube};
use super::{Ground, Kind, Pieces, Pose};

/// Where in its tunnel a gate sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Seat {
    Front,
    #[default]
    Middle,
    Back,
}

impl Seat {
    pub const ALL: [Seat; 3] = [Seat::Front, Seat::Middle, Seat::Back];

    fn word(self) -> &'static str {
        match self {
            Seat::Front => "front",
            Seat::Middle => "middle",
            Seat::Back => "back",
        }
    }
}

/// A gate as wide and high as its opening.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OwnGate {
    pub kind: GateKind,
    pub seat: Seat,
    /// Along the opening from its middle, in the space of the block; follows from `seat` and the block ([`Through::seat`]).
    pub at: f32,
    pub channel: u8,
    /// In metres of the world.
    pub opens: Option<Opens>,
}

impl OwnGate {
    /// Behind its first word.
    pub(super) fn parse<'a>(word: &str, words: &mut impl Iterator<Item = &'a str>) -> Option<OwnGate> {
        (word == "gate").then_some(())?;
        let (kind, seat) = (words.next()?, words.next()?);
        let kind = GateKind::ALL.into_iter().find(|k| k.word() == kind)?;
        let seat = Seat::ALL.into_iter().find(|s| s.word() == seat)?;
        let (at, channel) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
        let opens = match words.next() {
            None => None,
            Some("opens") => Some(Opens::parse(words).ok()?),
            Some(_) => return None,
        };
        Some(OwnGate { kind, seat, at, channel, opens })
    }

    pub(super) fn fits(&self) -> bool {
        self.kind.moves() && self.at.abs() <= 200.0 && self.channel <= MAX_CHANNEL && self.opens.is_none_or(|o| o.check().is_ok())
    }
}

impl fmt::Display for OwnGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "gate {} {} {} {}", self.kind.word(), self.seat.word(), self.at, self.channel)?;
        self.opens.map_or(Ok(()), |o| write!(f, " {o}"))
    }
}

/// The gate a new opening of this form is offered.
pub fn suggested(form: Form) -> GateKind {
    if form == Form::Round { GateKind::Iris } else { GateKind::Slide }
}

/// Whether a gate fits into an opening of this size (m).
pub fn takes(width: f32, height: f32) -> bool {
    [width, height].iter().all(|s| GATE_SIZES.contains(s))
}

/// Half of what a gate needs of a wall (m), a little more than what moves is deep.
const HALF: f32 = 0.55;

/// The material around an opening: metres around it, and from where to where along it, from its middle.
#[derive(Clone, Debug, Default)]
pub struct Through(pub(super) Vec<(f32, [f32; 2])>);

impl Through {
    /// Where along the opening a gate sits so that the walls hold it; `scale`: of the block.
    pub fn seat(&self, seat: Seat, scale: f32) -> f32 {
        let half = HALF / scale;
        // Many triangles of a block end at the same place.
        let mut walls = self.0.clone();
        walls.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]).then(a.1[1].total_cmp(&b.1[1])));
        walls.dedup_by(|b, a| {
            let same = (a.1[0] - b.1[0]).abs() < 1e-3 && (a.1[1] - b.1[1]).abs() < 1e-3;
            if same {
                a.0 += b.0;
            }
            same
        });
        let held = |z: f32| walls.iter().map(|(long, [a, b])| f64::from(*long) * f64::from(((z + half).min(*b) - (z - half).max(*a)).max(0.0))).sum::<f64>();
        let ends = walls.iter().fold([f32::MAX, f32::MIN], |[l, h], (_, [a, b])| [l.min(*a), h.max(*b)]);
        if ends[0] >= ends[1] {
            return 0.0;
        }
        // Just inside of every end, and in between.
        let mut all: Vec<f32> = walls.iter().flat_map(|(_, [a, b])| [a + half, b - half, 0.5 * (a + b)]).chain((0..=200).map(|i| ends[0] + (ends[1] - ends[0]) * i as f32 / 200.0)).collect();
        all.sort_by(f32::total_cmp);
        all.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        let all: Vec<(f32, f64)> = all.into_iter().map(|z| (z, held(z))).collect();
        let most = all.iter().map(|a| a.1).fold(0.0, f64::max);
        // The outer walls of a hollow block may be a little lower than what is between them.
        let good = |a: &(f32, f64)| a.1 >= 0.9 * most;
        let best = |run: &mut dyn Iterator<Item = &(f32, f64)>| {
            let run: Vec<_> = run.skip_while(|a| !good(a)).take_while(|a| good(a)).collect();
            // A metre farther in must be worth it, or a wall with round corners pulls the gate deep into the tunnel.
            let worth = |a: &(f32, f64)| a.1 / most - 0.03 * f64::from((a.0 - run[0].0).abs() * scale);
            run.iter().copied().reduce(|a, b| if worth(b) > worth(a) + 1e-6 { b } else { a }).map_or(0.0, |f| f.0)
        };
        let (front, back) = (best(&mut all.iter()), best(&mut all.iter().rev()));
        let z = match seat {
            Seat::Front => front,
            Seat::Back => back,
            Seat::Middle => {
                let middle = 0.5 * (front + back);
                all.iter().filter(|a| a.1 >= 0.98 * most).map(|a| a.0).min_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs())).unwrap_or(middle)
            }
        };
        (z * 1000.0).round() / 1000.0 + 0.0
    }
}

/// The gate of an opening in a block that stands like this, as an object of the track.
pub fn gate(o: &Opening, pose: &Pose) -> Option<Object> {
    let g = o.gate?;
    let axes = o.axes();
    object(&g, o.form, [o.width, o.height], o.at + axes[2] * g.at, axes, pose)
}

/// The gates at the beginning and the end of a tunnel.
pub fn tunnel_gates(b: &Bore, pose: &Pose) -> Vec<Object> {
    if b.gates.iter().all(Option::is_none) {
        return Vec::new();
    }
    let Some(tube) = Tube::of(&b.way) else { return Vec::new() };
    let [first, last] = b.gates;
    let ends = [first.map(|g| (g, f64::from(g.at))), last.map(|g| (g, tube.length() - f64::from(g.at)))];
    let placed = ends.into_iter().flatten().filter_map(|(g, way)| {
        let (at, axes) = tube.at(way);
        object(&g, b.way.form, [b.way.width, b.way.height], at.as_vec3(), axes.map(|a| a.as_vec3()), pose)
    });
    placed.collect()
}

/// `foot` and `axes` in the space of a piece that stands like this.
fn object(g: &OwnGate, form: Form, [width, height]: [f32; 2], foot: Vec3, axes: [Vec3; 3], pose: &Pose) -> Option<Object> {
    let round = |v: f32, to: f32| (v * to).round() / to + 0.0;
    let foot = pose.position + pose.rotation * (foot * pose.scale);
    let (mut spot, [pitch, roll]) = doorway::place(foot.to_array().map(|v| round(v, 1000.0)), axes.map(|a| (pose.rotation * a).normalize_or(Vec3::Y).to_array()));
    spot.heading = tmf_modes::objects::turn(round(spot.heading, 1000.0));
    let fit = Some(Fit { form, pitch: round(pitch, 1000.0), roll: round(roll, 1000.0) });
    let out = Object::Gate { spot, width: round(width * pose.scale, 1000.0), height: round(height * pose.scale, 1000.0), channel: g.channel, kind: g.kind, fit, opens: g.opens };
    out.check().is_ok().then_some(out)
}

/// The gates of all openings and tunnels of a track. Blocks that stop nobody have none.
pub fn gates(p: &Pieces) -> Vec<Object> {
    let kinds: Vec<Kind> = p.models.iter().map(|m| m.kind()).collect();
    let solid = p.list.iter().filter(|i| i.ground != Ground::Scenery);
    let of = |i: &super::Piece| match kinds.get(i.model) {
        Some(Kind::Cut(c)) => c.openings.iter().filter_map(|o| gate(o, &i.pose)).collect(),
        Some(Kind::Tunnel(b)) => tunnel_gates(b, &i.pose),
        _ => Vec::new(),
    };
    solid.flat_map(of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pieces::cut::Cut;
    use crate::pieces::{GameBlock, ModelFile, Piece};
    use glam::Quat;
    use std::sync::Arc;

    fn through(all: &[(f32, [f32; 2])]) -> Through {
        Through(all.to_vec())
    }

    #[test]
    fn a_gate_sits_where_the_walls_hold_it() {
        let seats = |t: &Through, scale: f32| Seat::ALL.map(|s| t.seat(s, scale));
        // A thick block, its foot on the ground without any material.
        let thick = through(&[(8.0, [-16.0, 16.0]), (12.0, [-16.0, 16.0]), (8.0, [-16.0, 16.0])]);
        assert_eq!(seats(&thick, 1.0), [-15.45, 0.0, 15.45]);
        assert_eq!(seats(&thick, 2.0), [-15.725, 0.0, 15.725], "metres of the world");
        // A front that leans, and a wall that is thinner than the gate.
        let leaning = seats(&through(&[(1.0, [-10.0, 10.0]), (1.0, [-9.0, 10.0]), (8.0, [-8.0, 10.0])]), 1.0);
        assert!((leaning[0] + 7.45).abs() < 0.01 && (leaning[2] - 9.45).abs() < 0.01, "{leaning:?}");
        assert!(seats(&through(&[(9.0, [3.0, 3.2])]), 1.0).iter().all(|z| (2.6..3.6).contains(z)));
        // Two walls with nothing between them: never in the air.
        let hollow = seats(&through(&[(9.0, [-16.0, -14.0]), (8.8, [14.0, 16.0])]), 1.0);
        assert!((hollow[0] + 15.45).abs() < 0.01 && (hollow[2] - 15.45).abs() < 0.01 && hollow[1].abs() > 14.0, "{hollow:?}");
        assert_eq!(seats(&Through::default(), 1.0), [0.0; 3]);
        // Round corners: a little of the foot has a wall only deep inside.
        let round: Vec<(f32, [f32; 2])> = (0..20).map(|i| (0.05, [-15.0 + 0.4 * i as f32, 15.0])).chain([(20.0, [-16.0, 16.0])]).collect();
        let seat = through(&round).seat(Seat::Front, 1.0);
        assert!((-15.5..-13.5).contains(&seat), "{seat}");
    }

    fn own(opening: Opening) -> Pieces {
        let block = GameBlock { environment: "Stadium".into(), name: "StadiumPlatformRoad".into(), variant: 0, ground: false };
        let pose = Pose { position: Vec3::new(100.0, 9.0, 200.0), rotation: crate::pieces::from_angles([90.0, 0.0, 0.0]), scale: 2.0 };
        Pieces { models: vec![Arc::new(ModelFile::of_cut(&Cut { block, openings: vec![opening], ways: Vec::new() }))], list: vec![Piece { model: 0, pose, ground: Ground::Named }] }
    }

    const ROUND: Opening = Opening {
        form: Form::Round,
        at: Vec3::new(1.0, 2.0, 0.0),
        turn: 0.0,
        tilt: 0.0,
        width: 4.0,
        height: 4.0,
        length: 34.0,
        gate: Some(OwnGate { kind: GateKind::Iris, seat: Seat::Front, at: -10.0, channel: 3, opens: None }),
    };

    #[test]
    fn a_gate_goes_wherever_its_block_goes() {
        let p = own(ROUND);
        assert_eq!(p.models[0].openings(), [ROUND], "it is read back");
        let all = gates(&p);
        // Turned to +X, twice as large: 20 m before the middle, 2 m to the left, which is -Z.
        assert_eq!(all[0].to_string(), "gate 80 13 198 90 8 8 3 iris in round 0 0");
        let mut two = p.clone();
        two.list.push(Piece { pose: Pose { position: Vec3::ZERO, scale: 1.0, rotation: Quat::from_rotation_x(0.5) }, ..p.list[0] });
        two.list.push(Piece { ground: Ground::Scenery, ..p.list[0] });
        two.list.push(Piece { pose: Pose { scale: 0.5, ..p.list[0].pose }, ..p.list[0] });
        let all = gates(&two);
        assert_eq!(all.len(), 2, "not in scenery, and none of 2 m");
        let Object::Gate { spot, fit: Some(f), .. } = all[1] else { panic!() };
        assert!((f.pitch - 0.5f32.to_degrees()).abs() < 0.01 && f.roll.abs() < 0.01 && spot.ground[1] > 5.0, "{:?}", all[1]);
    }

    #[test]
    fn damaged_gates_are_refused() {
        let line = "round 1 2 0 0 0 4 4 34 gate iris front -10 3 opens 16 60 20 all hold cars 1 16";
        assert_eq!(Opening::parse(line).unwrap().to_string(), line);
        for bad in ["gate", "gate bars front 0 3", "gate iris front", "gate iris top 0 3", "gate iris front 0 64", "gate iris front nan 3", "gate iris front 999 3", "gate iris front 0 3 x", "gate iris front 0 3 opens", "door iris front 0 3", "gate iris front 0 3 opens 16 60 20 all hold cars 2 1"] {
            assert!(Opening::parse(&format!("round 1 2 0 0 0 4 4 34 {bad}")).is_none(), "{bad}");
        }
    }
}
