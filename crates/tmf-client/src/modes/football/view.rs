//! Where the players of car football look from. On a wall and under the roof the camera of the game, which always has the
//! sky above, would lose the car or be behind the glass: there one takes over that goes along with the car. And after a goal
//! everybody sees the ball in it.

use std::time::Instant;

use glam::{Mat3, Quat, Vec3};
use tmf_modes::football::Pitch;
use tmf_scene::{CameraPose, CarState};

use super::cheer::Cheer;
use crate::camera::{self, CamMode, Camera};

/// Room between a camera and the glass (m).
const ROOM: f32 = 1.0;
/// The height of the smoothed roof of the car up to which the camera is the game's, and from which on it is the own one.
const OWN: [f32; 2] = [0.95, 0.70];
/// How fast it turns with the car on a face, and back once the car flies (per second).
const TURN: [f32; 2] = [7.0, 3.0];
/// How fast one takes over from the other (per second).
const TAKE_OVER: f32 = 8.0;
/// How far it looks up from the face, to where the match is (rad).
const LIFT: f32 = 0.06;
/// Farther in one picture: the car was put somewhere else.
const JUMP: f32 = 8.0;

/// What the cameras need to know of a match.
#[derive(Clone, Copy)]
pub struct Film<'a> {
    pub pitch: &'a Pitch,
    pub cheer: Option<&'a Cheer>,
}

impl Film<'_> {
    /// Before the player looks around.
    pub fn follow(&self, c: &mut Chase, cam: &mut Camera, car: &CarState, dt: f32) {
        if self.pitch.bowl > 0.0 && matches!(cam.shown_mode(), CamMode::Race(n) if n != camera::CAM3_INTERNAL) {
            let game = pose_of(cam);
            let own = c.follow(self.pitch, &game, car, dt);
            if own != game {
                cam.set_race_pose(&own);
            }
        }
    }

    /// After it.
    pub fn show(&self, cam: &mut Camera, now: Instant) {
        if let CamMode::Race(n) = cam.shown_mode() {
            let seen = pose_of(cam);
            let own = film(self.pitch, &seen, n == camera::CAM3_INTERNAL, self.cheer, now);
            if own != seen {
                cam.set_race_pose(&own);
            }
        }
    }
}

fn pose_of(cam: &Camera) -> CameraPose {
    let (eye, q, fov_deg) = cam.eye_pose();
    CameraPose { position: eye.to_array(), rotation: q.to_array(), forward: (q * Vec3::Z).to_array(), up: (q * Vec3::Y).to_array(), fov_deg, near: Some(cam.near), far: Some(cam.far) }
}

/// Behind the car of one player, whichever way is up for it.
#[derive(Default)]
pub struct Chase {
    frame: Option<Quat>,
    car: Vec3,
    /// The game's camera on level ground, seen from the car: its place and where it looks.
    level: Option<(Vec3, Vec3)>,
    /// How much of the picture is the own camera.
    share: f32,
}

fn smooth(rate: f32, dt: f32) -> f32 {
    1.0 - (-rate * dt).exp()
}

fn step(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Looks along +Z with +Y up.
fn frame(ahead: Vec3, up: Vec3) -> Option<Quat> {
    let z = ahead.reject_from(up).try_normalize()?;
    Some(Quat::from_mat3(&Mat3::from_cols(up.cross(z), up, z)))
}

fn mixed(a: &CameraPose, eye: Vec3, look: Quat, t: f32) -> CameraPose {
    let v = Vec3::from_array;
    let z = v(a.forward).normalize_or(Vec3::Z);
    let y = v(a.up).reject_from(z).normalize_or(z.any_orthonormal_vector());
    let q = Quat::from_mat3(&Mat3::from_cols(y.cross(z), y, z)).slerp(look, t).normalize();
    CameraPose { position: v(a.position).lerp(eye, t).to_array(), rotation: q.to_array(), forward: (q * Vec3::Z).to_array(), up: (q * Vec3::Y).to_array(), ..*a }
}

impl Chase {
    /// The game's camera, or the own one while the car is on a wall or under the roof.
    pub fn follow(&mut self, p: &Pitch, game: &CameraPose, car: &CarState, dt: f32) -> CameraPose {
        let (at, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
        let roof = q * Vec3::Y;
        let face = p.face(p.spot.local(car.position)).filter(|(gap, _)| *gap < 1.5 && car.wheel_contact.contains(&true));
        let on = face.map(|(_, n)| Vec3::from_array(p.turned(n))).filter(|n| n.dot(roof) > 0.6);
        let up = on.unwrap_or(Vec3::Y);
        let was = self.frame.filter(|_| std::mem::replace(&mut self.car, at).distance(at) < JUMP);
        let ahead = |f: Quat| f * Vec3::Z;
        let Some(wish) = frame(q * Vec3::Z, up).or_else(|| frame(ahead(was?), up)) else { return *game };
        // Straight up or down in the air the way ahead turns around at once.
        let wish = if on.is_none() && (q * Vec3::Z).y.abs() > 0.9 { was.and_then(|f| frame(ahead(f), up)).unwrap_or(wish) } else { wish };
        let now = was.map_or(wish, |f| f.slerp(wish, smooth(TURN[usize::from(on.is_none())], dt)).normalize());
        self.frame = Some(now);
        let height = (now * Vec3::Y).y;
        let level = (now.inverse() * (Vec3::from_array(game.position) - at), now.inverse() * Vec3::from_array(game.forward));
        if height > 0.995 && on.is_some() || self.level.is_none() {
            let k = if self.level.is_some() { smooth(2.0, dt) } else { 1.0 };
            let (a, b) = self.level.unwrap_or(level);
            self.level = Some((a.lerp(level.0, k), b.lerp(level.1, k)));
        }
        self.share += (step(OWN[0], OWN[1], height) - self.share) * smooth(TAKE_OVER, dt);
        if was.is_none() || self.share < 0.002 {
            self.share = 0.0;
        }
        let t = self.share;
        let Some((from, look)) = self.level.filter(|_| t > 0.0) else { return *game };
        let look = Quat::from_axis_angle(Vec3::NEG_X, LIFT) * look;
        let Some(turn) = frame_of(look) else { return *game };
        // Both look at something beside the car, and so does whatever is between them.
        let (eye, own) = (at + now * from, now * turn);
        let v = Vec3::from_array;
        let ahead = |eye: Vec3, look: Vec3| eye + look * eye.distance(at);
        let to = ahead(v(game.position), v(game.forward)).lerp(ahead(eye, own * Vec3::Z), t);
        let up = v(game.up).lerp(own * Vec3::Y, t).normalize_or(own * Vec3::Y);
        let from = v(game.position).lerp(eye, t);
        let z = (to - from).normalize_or(own * Vec3::Z);
        let y = up.reject_from(z).normalize_or(own * Vec3::Y);
        let q = Quat::from_mat3(&Mat3::from_cols(y.cross(z).normalize_or(Vec3::X), y, z)).normalize();
        CameraPose { position: from.to_array(), rotation: q.to_array(), forward: z.to_array(), up: y.to_array(), ..*game }
    }
}

/// The turn that looks along `look`, with the sky above.
fn frame_of(look: Vec3) -> Option<Quat> {
    let z = look.try_normalize()?;
    let x = Vec3::Y.cross(z).try_normalize()?;
    Some(Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z)))
}

/// After the player has looked around: never behind the glass, and at the ball in the goal while there is one to cheer for.
fn film(p: &Pitch, seen: &CameraPose, inside: bool, cheer: Option<&Cheer>, now: Instant) -> CameraPose {
    let mut out = *seen;
    if !inside {
        out.position = p.world(p.inside(p.spot.local(seen.position), ROOM));
    }
    let Some((eye, look, t)) = cheer.map(|c| c.camera(p, now)) else { return out };
    match frame_of(look - eye) {
        Some(q) => mixed(&out, eye, q, t),
        None => out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_modes::objects::Spot;

    fn pitch() -> Pitch {
        Pitch { spot: Spot { ground: [512.0, 9.0, 512.0], heading: 90.0 }, width: 160.0, length: 240.0, bowl: 8.0 }
    }

    /// As the game has it: always above and behind, by the world.
    fn game(at: Vec3, ahead: Vec3) -> CameraPose {
        let back = ahead.with_y(0.0).normalize_or(Vec3::Z);
        let eye = at - back * 7.0 + Vec3::Y * 2.8;
        let look = (at + Vec3::Y * 1.2 - eye).normalize();
        CameraPose { position: eye.to_array(), rotation: frame_of(look).unwrap().to_array(), forward: look.to_array(), up: [0.0, 1.0, 0.0], fov_deg: 60.0, ..Default::default() }
    }

    #[test]
    fn it_goes_over_the_roof_without_a_jump_and_stays_before_the_glass() {
        let p = pitch();
        let mut c = Chase::default();
        // Across the ground, up one side, over the roof, down the other and back to the middle.
        let (w, h, lift) = (80.0f32, 36.0f32, 0.35f32);
        let mut path: Vec<(Vec3, Vec3)> = Vec::new();
        let mut add = |from: Vec3, to: Vec3, up: Vec3| {
            let n = (from.distance(to) / 0.3) as usize;
            path.extend((0..n).map(|i| (from.lerp(to, i as f32 / n as f32) + up * lift, up)));
        };
        add(Vec3::ZERO, Vec3::new(w - 8.0, 0.0, 0.0), Vec3::Y);
        let round = |path: &mut Vec<(Vec3, Vec3)>, middle: Vec3, r: f32, from: f32| {
            let n = (r * 1.571 / 0.3) as usize;
            path.extend((0..n).map(|i| from + 1.571 * i as f32 / n as f32).map(|a| {
                let out = Vec3::new(a.sin(), -a.cos(), 0.0);
                (middle + out * (r - lift), -out)
            }));
        };
        round(&mut path, Vec3::new(w - 8.0, 8.0, 0.0), 8.0, 0.0);
        let n = 50;
        path.extend((0..n).map(|i| (Vec3::new(w - lift, 8.0 + 16.0 * i as f32 / n as f32, 0.0), Vec3::NEG_X)));
        round(&mut path, Vec3::new(w - 12.0, h - 12.0, 0.0), 12.0, 1.571);
        let n = 450;
        path.extend((0..n).map(|i| (Vec3::new(w - 12.0 - 136.0 * i as f32 / n as f32, h - lift, 0.0), Vec3::NEG_Y)));
        let mut last: Option<CameraPose> = None;
        let mut seen_above = 0;
        let mut level = Vec3::X;
        for pair in path.windows(2) {
            let ((at, up), (next, _)) = (pair[0], pair[1]);
            let ahead = (next - at).reject_from(up).normalize();
            let q = frame(ahead, up).unwrap();
            let turn = Quat::from_rotation_y(90f32.to_radians());
            let world = Vec3::from_array(p.world(at.to_array()));
            let car = CarState { position: world.to_array(), rotation: (turn * q).normalize().to_array(), wheel_contact: [true; 4], ..Default::default() };
            level = ahead.with_y(0.0).try_normalize().filter(|_| ahead.y.abs() < 0.95).unwrap_or(level);
            let own = c.follow(&p, &game(world, turn * level), &car, 0.01);
            let pose = film(&p, &own, false, None, Instant::now());
            let local = Vec3::from_array(p.spot.local(pose.position));
            let (gap, _) = p.face(local.to_array()).unwrap();
            assert!(gap > 0.45, "{at}: the camera is at {local}");
            let to_car = (world - Vec3::from_array(pose.position)).normalize();
            assert!(to_car.dot(Vec3::from_array(pose.forward)) > 0.6, "{at}: the car is not in the picture");
            if let Some(l) = last {
                let moved = Vec3::from_array(l.position).distance(Vec3::from_array(pose.position));
                let turned = Vec3::from_array(l.forward).angle_between(Vec3::from_array(pose.forward)).to_degrees();
                assert!(moved < 1.2 && turned < 4.0, "{at}: {moved} m and {turned} degrees in one picture");
            }
            last = Some(pose);
            if up == Vec3::NEG_Y {
                seen_above += usize::from(Vec3::from_array(pose.up).y < -0.8 && local.y < h - 1.0);
            }
        }
        assert!(seen_above > 380, "under the roof the roof is below: {seen_above}");
        // Off the roof the sky is above again.
        let l = last.unwrap();
        let mut fall = CarState { position: l.position, rotation: Quat::from_rotation_z(3.1).to_array(), ..Default::default() };
        for _ in 0..200 {
            fall.position[1] -= 0.05;
            c.follow(&p, &game(Vec3::from_array(fall.position), Vec3::Z), &fall, 0.01);
        }
        let g = game(Vec3::from_array(fall.position), Vec3::Z);
        assert_eq!(c.follow(&p, &g, &fall, 0.01).position, g.position);
    }

    #[test]
    fn on_level_ground_it_is_the_camera_of_the_game() {
        let p = pitch();
        let mut c = Chase::default();
        for i in 0..100 {
            let at = Vec3::from_array(p.world([0.3 * i as f32, 0.35, 0.0]));
            let car = CarState { position: at.to_array(), rotation: [0.0, 0.0, 0.0, 1.0], wheel_contact: [i % 7 != 0; 4], ..Default::default() };
            let g = game(at, Vec3::Z);
            assert_eq!(film(&p, &c.follow(&p, &g, &car, 0.01), false, None, Instant::now()).forward, g.forward);
        }
    }
}
