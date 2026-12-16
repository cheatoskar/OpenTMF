//! Pure per-tick stunt score state machine reproducing the original's stunt scoring
//! (takeoff and rotation tracking, stunt time, figure scoring and reset).

use std::f64::consts::{FRAC_PI_2, FRAC_PI_8, PI};

/// Minimum stunt air time in tenths of a second (5 -> 500 ms in the original).
pub const MIN_STUNT_TENTHS: u32 = 5;

/// Fixed point deduction on respawn.
pub const RESPAWN_STUNT_PENALTY: u32 = 50;

/// Stunt figure IDs (`1..=16`; bad landings add `+17` -> `18..=33`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum StuntFigure {
    Jump = 1,
    ForwardFlip = 2,
    BackFlip = 3,
    Spin = 4,
    WallFlip = 5,
    AlleyOop = 6,
    BarrelRoll = 7,
    SpinOff = 8,
    Grind = 9,
    Chaos = 10,
    FlipRoll = 11,
    TwistRoll = 12,
    Corkscrew = 13,
    RodeoFlip = 14,
    MonsterRoll = 15,
    TwistAndShout = 16,
}

/// Per-tick inputs needed to track stunts (mirrors the original's per-tick race input).
#[derive(Debug, Clone, Copy)]
pub struct StuntTick {
    /// Current physics race time in milliseconds (`tick * 10`).
    pub time_ms: u32,
    /// True once the race has started (`time_ms > 0`).
    pub race_running: bool,
    /// True after finishing (`!finished`).
    pub finished: bool,
    /// Car world position in metres (`[x, y, z]`).
    pub position: [f32; 3],
    /// Car orientation quaternion `[x, y, z, w]` (local -> world).
    pub rotation: [f32; 4],
    /// Car velocity in local frame `[right/side, up, forward]` (`m/s`).
    pub local_speed: [f32; 3],
    /// Whether any wheel has ground contact (`wheel_contact.iter().any(|&c| c != 0)`).
    pub wheel_contact: bool,
    /// Whether the car chassis has lateral/body contact (`lateral_contact != 0`).
    pub body_contact: bool,
    /// Whether the vehicle is currently in freewheeling / engine-off surface (`noGroundFriction`).
    pub free_wheeling: bool,
    /// Whether any driving input (`Accelerate`, `Brake`, `Steer`) changed at this tick.
    pub input_changed: bool,
    /// Stunt time limit in ms (`0` if unlimited / non-Stunts mode).
    pub stunts_time_limit_ms: u32,
}

/// A completed stunt event recorded upon landing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StuntEvent {
    pub takeoff_ms: u32,
    pub landing_ms: u32,
    pub figure_id: u8,
    pub angle_deg: u32,
    pub bad_landing: bool,
    pub straight: bool,
    pub reverse: bool,
    pub master_jump: bool,
    pub chain: u32,
    pub points: u32,
    pub total_score: u32,
}

/// Pure stunt score accumulator matching `CTrackManiaRaceStunts`.
#[derive(Debug, Clone)]
pub struct StuntTracker {
    score: u32,
    in_progress: bool,
    bad_landing: bool,
    master_jump: bool,
    takeoff_ms: u32,
    takeoff_pos: [f64; 3],
    takeoff_rot: [[f64; 3]; 3],
    prev_rot: [[f64; 3]; 3],
    accum_rot: [f64; 3],
    prev_landing_ms: Option<u32>,
    combo_window_ms: u32,
    chain: u32,
    figure_totals: [u32; 34],
    first_post_100_input_ms: Option<u32>,
    prev_respawn_count: u32,
    pub events: Vec<StuntEvent>,
}

impl Default for StuntTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl StuntTracker {
    pub fn new() -> Self {
        Self {
            score: 0,
            in_progress: false,
            bad_landing: false,
            master_jump: false,
            takeoff_ms: 0,
            takeoff_pos: [0.0; 3],
            takeoff_rot: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            prev_rot: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            accum_rot: [0.0; 3],
            prev_landing_ms: None,
            combo_window_ms: 0,
            chain: 0,
            figure_totals: [0; 34],
            first_post_100_input_ms: None,
            prev_respawn_count: 0,
            events: Vec::new(),
        }
    }

    pub fn score(&self) -> u32 {
        self.score
    }

    pub fn accum_rot(&self) -> [f64; 3] {
        self.accum_rot
    }

    /// Resets in-progress takeoff/rotation state.
    pub fn reset_in_progress(&mut self) {
        self.in_progress = false;
        self.bad_landing = false;
        self.master_jump = false;
        self.takeoff_ms = 0;
        self.accum_rot = [0.0; 3];
        self.first_post_100_input_ms = None;
    }

    /// Applies a respawn (deducts `min(score, 50)` and resets jump).
    pub fn on_respawn(&mut self) {
        let loss = self.score.min(RESPAWN_STUNT_PENALTY);
        self.score -= loss;
        self.reset_in_progress();
    }

    /// Updates respawn count delta automatically if tracked from `FvStateView`.
    pub fn sync_respawns(&mut self, respawn_count: u32) {
        if respawn_count > self.prev_respawn_count {
            for _ in self.prev_respawn_count..respawn_count {
                self.on_respawn();
            }
            self.prev_respawn_count = respawn_count;
        }
    }

    /// Advances the stunt state machine by one 10 ms tick.
    pub fn step(&mut self, tick: &StuntTick) -> Option<StuntEvent> {
        if tick.finished {
            return None;
        }

        // First driving input strictly after the 100 ms grace window ends master-jump eligibility.
        if tick.input_changed
            && self.in_progress
            && self.first_post_100_input_ms.is_none()
            && tick.time_ms > self.takeoff_ms + 100
        {
            self.first_post_100_input_ms = Some(tick.time_ms);
        }

        let ground_contact = tick.wheel_contact || tick.body_contact;
        let rot = quat_to_mat3(tick.rotation);
        if tick.body_contact {
            self.bad_landing = true;
        }

        if !self.in_progress {
            if !ground_contact && tick.race_running && !tick.free_wheeling {
                self.reset_in_progress();
                self.in_progress = true;
                self.takeoff_ms = tick.time_ms;
                self.takeoff_pos = [
                    tick.position[0] as f64,
                    tick.position[1] as f64,
                    tick.position[2] as f64,
                ];
                self.takeoff_rot = rot;
                self.prev_rot = rot;
            }
            None
        } else if !ground_contact {
            if tick.time_ms <= self.takeoff_ms + 200 {
                self.master_jump = true;
            } else {
                self.master_jump = self.is_master_jump(tick.time_ms - 100);
            }
            let delta = mat3_mul_transpose_left(&self.prev_rot, &rot);
            let (angle, axis) = mat3_to_axis_angle(&delta);
            for i in 0..3 {
                self.accum_rot[i] += axis[i] * angle;
            }
            self.prev_rot = rot;
            None
        } else {
            let ev = self.compute_stunt(tick);
            self.reset_in_progress();
            if let Some(e) = ev {
                self.events.push(e);
            }
            ev
        }
    }

    fn is_master_jump(&self, end_ms: u32) -> bool {
        match self.first_post_100_input_ms {
            Some(t) => t > end_ms,
            None => true,
        }
    }

    fn compute_stunt(&mut self, tick: &StuntTick) -> Option<StuntEvent> {
        let air_ms = tick.time_ms.saturating_sub(self.takeoff_ms);
        let duration = air_ms / 100;
        if duration < MIN_STUNT_TENTHS {
            return None;
        }

        let rx = self.accum_rot[0].abs();
        let ry = self.accum_rot[1].abs();
        let rz = self.accum_rot[2].abs();

        let bad = self.bad_landing;
        let half_count = |r: f64| -> u32 {
            if bad {
                (r / PI) as u32
            } else {
                ((r + FRAC_PI_2) / PI) as u32
            }
        };
        let count_x = half_count(rx);
        let count_y = half_count(ry);
        let count_z = half_count(rz);

        let (raw_fig, dominant_count): (u8, u32) = if count_z > 0 {
            if count_x > 0 {
                if count_y > 0 {
                    if rz > rx && rz > ry {
                        (16, count_z)
                    } else if rx >= rz && rx > ry {
                        (15, count_x)
                    } else {
                        (14, count_y)
                    }
                } else if rz > rx {
                    (13, count_z)
                } else {
                    (11, count_x)
                }
            } else if count_y > 0 {
                if rz > ry {
                    (12, count_z)
                } else {
                    (9, count_y)
                }
            } else {
                (7, count_z)
            }
        } else if count_x > 0 {
            if count_y > 0 {
                if rx > ry {
                    (10, count_x)
                } else {
                    (8, count_y)
                }
            } else if self.accum_rot[0] > 0.0 {
                (2, count_x)
            } else {
                (3, count_x)
            }
        } else if count_y > 0 {
            let up_y = self.takeoff_rot[1][1].abs();
            if up_y > 0.2 {
                (4, count_y)
            } else {
                let dx = tick.position[0] as f64 - self.takeoff_pos[0];
                let dy = tick.position[1] as f64 - self.takeoff_pos[1];
                let dz = tick.position[2] as f64 - self.takeoff_pos[2];
                let rel_x = dx * self.takeoff_rot[0][0]
                    + dy * self.takeoff_rot[1][0]
                    + dz * self.takeoff_rot[2][0];
                let rot_y = self.accum_rot[1];
                if (rel_x > 0.0 && rot_y < 0.0) || (rel_x < 0.0 && rot_y >= 0.0) {
                    (6, count_y)
                } else {
                    (5, count_y)
                }
            }
        } else {
            (1, 0)
        };

        let figure_id: u8 = if bad { raw_fig + 17 } else { raw_fig };
        let angle_deg = dominant_count * 180;

        let side = tick.local_speed[0] as f64;
        let fwd = tick.local_speed[2] as f64;
        let mag = (side * side + fwd * fwd).sqrt();
        let landing_dir = if mag > 1e-5 { side.atan2(fwd) } else { 0.0 };
        let reverse = !bad && landing_dir.abs() >= 7.0 * FRAC_PI_8;
        let straight = !bad && landing_dir.abs() <= FRAC_PI_8;

        let master_jump = !bad
            && (2..=16).contains(&raw_fig)
            && (straight || reverse)
            && self.is_master_jump(tick.time_ms - 100);

        let gap;
        if let Some(prev) = self.prev_landing_ms {
            gap = self.takeoff_ms.saturating_sub(prev);
            if gap <= self.combo_window_ms {
                self.chain += 1;
            } else {
                self.chain = 0;
            }
        } else {
            self.chain = 0;
            gap = 0;
        }
        self.prev_landing_ms = Some(tick.time_ms);
        let chain = self.chain;

        let mut base = duration + 15 * count_x + 10 * (count_y + 2 * count_z);
        if figure_id == 6 {
            base += 5;
        } else if figure_id == 1 {
            base >>= 1;
        }
        if bad {
            base >>= 1;
        }

        let mut bonus: f32 = if straight || reverse { 1.25 } else { 1.0 };
        if master_jump {
            bonus = (bonus as f64 + 0.25) as f32;
        }
        if chain > 0 {
            bonus += 0.2;
        }
        if chain > 1 {
            bonus += 0.15;
        }
        if chain > 2 {
            bonus += 0.1;
        }
        if chain > 3 {
            bonus += 0.05;
        }
        if chain > 4 {
            bonus += (chain - 4) as f32 * 0.02;
        }

        let malus = (((self.figure_totals[figure_id as usize] as f32 * 0.2) as f64 / 100.0) as f32)
            .min(0.75);

        let rep = ((base as f32 * (1.0 - malus)) as u32).max(1);
        let points = (rep as f32 * bonus) as u32;

        let time_over =
            tick.stunts_time_limit_ms > 0 && tick.time_ms > tick.stunts_time_limit_ms;
        if !time_over {
            self.score += points;
            let inter_combo = if self.combo_window_ms != 0 && self.combo_window_ms > 2000 + gap {
                self.combo_window_ms - gap
            } else {
                2000
            };
            self.combo_window_ms = inter_combo + 20 * points;
            self.figure_totals[figure_id as usize] += points;
        }

        Some(StuntEvent {
            takeoff_ms: self.takeoff_ms,
            landing_ms: tick.time_ms,
            figure_id,
            angle_deg,
            bad_landing: bad,
            straight,
            reverse,
            master_jump,
            chain,
            points,
            total_score: self.score,
        })
    }
}

fn quat_to_mat3(q: [f32; 4]) -> [[f64; 3]; 3] {
    let [x, y, z, w] = [q[0] as f64, q[1] as f64, q[2] as f64, q[3] as f64];
    let xx = x * x;
    let yy = y * y;
    let zz = z * z;
    let xy = x * y;
    let xz = x * z;
    let yz = y * z;
    let wx = w * x;
    let wy = w * y;
    let wz = w * z;
    [
        [1.0 - 2.0 * (yy + zz), 2.0 * (xy - wz), 2.0 * (xz + wy)],
        [2.0 * (xy + wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz - wx)],
        [2.0 * (xz - wy), 2.0 * (yz + wx), 1.0 - 2.0 * (xx + yy)],
    ]
}

/// Computes `prev^T * cur` (relative rotation in `prev`'s local frame).
fn mat3_mul_transpose_left(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[0][i] * b[0][j] + a[1][i] * b[1][j] + a[2][i] * b[2][j];
        }
    }
    out
}

fn mat3_to_axis_angle(m: &[[f64; 3]; 3]) -> (f64, [f64; 3]) {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let cos_angle = ((trace - 1.0) * 0.5).clamp(-1.0, 1.0);
    let angle = cos_angle.acos();
    if angle < 1e-7 {
        return (0.0, [0.0, 0.0, 0.0]);
    }
    let rx = m[2][1] - m[1][2];
    let ry = m[0][2] - m[2][0];
    let rz = m[1][0] - m[0][1];
    let norm = (rx * rx + ry * ry + rz * rz).sqrt();
    if norm < 1e-9 {
        return (0.0, [0.0, 0.0, 0.0]);
    }
    (angle, [rx / norm, ry / norm, rz / norm])
}

/// Stunt tracker fed directly from [`tmf_physics_sys::FvStateView`] 10 ms snapshots.
///
/// ForeverValidator resets `contacts.wheelContactCount` and `contacts.bodyContactCount` after
/// storing tick-end wheel flags, and `FvCarState` does not export the substep contact accumulators
/// directly, so partial-substep contacts and body collisions are reconstructed from end-of-tick
/// forces, torques, angular velocity jumps, and linear velocity impulses.
#[derive(Debug, Clone)]
pub struct FvStuntTracker {
    tracker: StuntTracker,
    prev_raw_wheel: bool,
    prev_world_vel: [f32; 3],
    prev_ang_vel: [f32; 3],
    prev_accel: f32,
    prev_brake: f32,
    prev_steer: f32,
    last_time_ms: u32,
}

impl Default for FvStuntTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl FvStuntTracker {
    pub fn new() -> Self {
        Self {
            tracker: StuntTracker::new(),
            prev_raw_wheel: true,
            prev_world_vel: [0.0; 3],
            prev_ang_vel: [0.0; 3],
            prev_accel: 0.0,
            prev_brake: 0.0,
            prev_steer: 0.0,
            last_time_ms: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn score(&self) -> u32 {
        self.tracker.score()
    }

    pub fn tracker(&self) -> &StuntTracker {
        &self.tracker
    }

    /// Reconstructs contact/input flags from `st` and advances the stunt state machine by one tick.
    pub fn step_view(
        &mut self,
        st: &tmf_physics_sys::FvStateView,
        stunts_time_limit_ms: u32,
    ) -> Option<StuntEvent> {
        let time_ms = st.time_ms as u32;
        if time_ms == 0 && self.last_time_ms > 0 {
            self.reset();
        }
        self.last_time_ms = time_ms;

        let rot = quat_to_mat3(st.car.rotation);
        let raw_present = st.car.wheel_contact.iter().any(|&c| c != 0);
        let raw_wheel = raw_present || st.car.lateral_contact != 0;

        let dv = [
            st.car.linear_speed[0] - self.prev_world_vel[0],
            st.car.linear_speed[1] - self.prev_world_vel[1],
            st.car.linear_speed[2] - self.prev_world_vel[2],
        ];
        let dv_len = (dv[0] * dv[0] + dv[1] * dv[1] + dv[2] * dv[2]).sqrt();
        let frc_len = (st.car.force[0] * st.car.force[0]
            + st.car.force[1] * st.car.force[1]
            + st.car.force[2] * st.car.force[2])
            .sqrt();
        let impulse_hit = time_ms > 0 && dv_len > frc_len * 0.01 + 0.35;

        let d_ang = [
            st.car.angular_speed[0] - self.prev_ang_vel[0],
            st.car.angular_speed[1] - self.prev_ang_vel[1],
            st.car.angular_speed[2] - self.prev_ang_vel[2],
        ];
        let d_ang_len =
            (d_ang[0] * d_ang[0] + d_ang[1] * d_ang[1] + d_ang[2] * d_ang[2]).sqrt();
        let trq_len = (st.car.torque[0] * st.car.torque[0]
            + st.car.torque[1] * st.car.torque[1]
            + st.car.torque[2] * st.car.torque[2])
            .sqrt();
        let non_aero_force = (st.car.force[0] * st.car.linear_speed[0] > 1.0)
            || (st.car.force[2] * st.car.linear_speed[2] > 1.0)
            || st.car.force[1] > -20.0;
        let spin_boost_trq = (st.car.torque[0].abs() > 1.0
            && (st.car.torque[0] * st.car.angular_speed[0]) > 0.5)
            || (st.car.torque[2].abs() > 1.0
                && (st.car.torque[2] * st.car.angular_speed[2]) > 0.5);
        let unmodeled_ang_kick = self.prev_raw_wheel && d_ang_len > trq_len * 0.02 + 0.08;
        let substep_wheel = time_ms > 0
            && !raw_wheel
            && (spin_boost_trq
                || unmodeled_ang_kick
                || (self.prev_raw_wheel && (trq_len > 1.0 || non_aero_force)));

        let wheel_contact = raw_wheel || substep_wheel;
        let body_contact = !raw_wheel && impulse_hit;

        self.prev_raw_wheel = raw_present;
        self.prev_world_vel = st.car.linear_speed;
        self.prev_ang_vel = st.car.angular_speed;

        let input_changed = time_ms > 0
            && ((st.accelerate - self.prev_accel).abs() > 1e-6
                || (st.brake - self.prev_brake).abs() > 1e-6
                || (st.steering - self.prev_steer).abs() > 1e-6);
        self.prev_accel = st.accelerate;
        self.prev_brake = st.brake;
        self.prev_steer = st.steering;

        self.tracker.sync_respawns(st.respawn_count);

        let local_speed = [
            st.car.linear_speed[0] * rot[0][0] as f32
                + st.car.linear_speed[1] * rot[1][0] as f32
                + st.car.linear_speed[2] * rot[2][0] as f32,
            st.car.linear_speed[0] * rot[0][1] as f32
                + st.car.linear_speed[1] * rot[1][1] as f32
                + st.car.linear_speed[2] * rot[2][1] as f32,
            st.car.linear_speed[0] * rot[0][2] as f32
                + st.car.linear_speed[1] * rot[1][2] as f32
                + st.car.linear_speed[2] * rot[2][2] as f32,
        ];

        self.tracker.step(&StuntTick {
            time_ms,
            race_running: time_ms > 0,
            finished: st.race_completed != 0,
            position: st.car.position,
            rotation: st.car.rotation,
            local_speed,
            wheel_contact,
            body_contact,
            free_wheeling: st.car.free_wheeling != 0,
            input_changed,
            stunts_time_limit_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quat_from_axis_angle(axis: [f32; 3], angle: f32) -> [f32; 4] {
        let half = angle * 0.5;
        let s = half.sin();
        [axis[0] * s, axis[1] * s, axis[2] * s, half.cos()]
    }

    fn base_tick(time_ms: u32) -> StuntTick {
        StuntTick {
            time_ms,
            race_running: time_ms > 0,
            finished: false,
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            local_speed: [0.0, 0.0, 50.0],
            wheel_contact: true,
            body_contact: false,
            free_wheeling: false,
            input_changed: false,
            stunts_time_limit_ms: 60_000,
        }
    }

    #[test]
    fn forward_vs_back_flip_and_master_jump() {
        let mut tracker = StuntTracker::new();
        tracker.step(&base_tick(0));
        // Takeoff at t=100, rotate +180 deg around local X -> ForwardFlip (2), straight + master.
        let mut t = 100;
        while t < 1100 {
            let frac = (t - 100) as f32 / 1000.0;
            let mut tick = base_tick(t);
            tick.wheel_contact = false;
            tick.rotation = quat_from_axis_angle([1.0, 0.0, 0.0], frac * std::f32::consts::PI);
            assert!(tracker.step(&tick).is_none());
            t += 10;
        }
        let mut land = base_tick(1100);
        land.rotation = quat_from_axis_angle([1.0, 0.0, 0.0], std::f32::consts::PI);
        let ev = tracker.step(&land).expect("landing should award ForwardFlip");
        assert_eq!(ev.figure_id, StuntFigure::ForwardFlip as u8);
        assert_eq!(ev.angle_deg, 180);
        assert!(ev.straight);
        assert!(ev.master_jump);
        // base = 10 + 15 = 25; straight (1.25) + master (0.25) = 1.50 -> 37
        assert_eq!(ev.points, 37);

        // Next jump with input inside [takeoff+100, land-100] followed by another input near land
        // must NOT turn master_jump back to true.
        tracker.step(&base_tick(4000));
        for step in 0..100 {
            let tm = 4010 + step * 10;
            let frac = step as f32 / 100.0;
            let mut tick = base_tick(tm);
            tick.wheel_contact = false;
            tick.rotation = quat_from_axis_angle([1.0, 0.0, 0.0], -frac * std::f32::consts::PI);
            tick.input_changed = tm == 4200 || tm == 4980;
            tracker.step(&tick);
        }
        let mut land2 = base_tick(5010);
        land2.rotation = quat_from_axis_angle([1.0, 0.0, 0.0], -std::f32::consts::PI);
        let ev2 = tracker.step(&land2).expect("landing should award BackFlip");
        assert_eq!(ev2.figure_id, StuntFigure::BackFlip as u8);
        assert!(!ev2.master_jump);
    }

    #[test]
    fn respawn_deducts_up_to_50_and_time_limit_blocks_scoring() {
        let mut tracker = StuntTracker::new();
        tracker.score = 120;
        tracker.sync_respawns(1);
        assert_eq!(tracker.score(), 70);
        tracker.sync_respawns(3);
        assert_eq!(tracker.score(), 0);

        let mut t = 60_100;
        tracker.step(&base_tick(60_000));
        while t < 61_000 {
            let mut tick = base_tick(t);
            tick.wheel_contact = false;
            tracker.step(&tick);
            t += 10;
        }
        let ev = tracker.step(&base_tick(61_000));
        assert!(ev.is_some());
        assert_eq!(tracker.score(), 0, "stunts after stunts_time_limit_ms add 0 score");
    }

    #[test]
    fn short_hop_below_500ms_awards_nothing_and_rotates_combo_clock() {
        let mut tracker = StuntTracker::new();
        tracker.step(&base_tick(0));
        for tm in (100..500).step_by(10) {
            let mut tick = base_tick(tm);
            tick.wheel_contact = false;
            tracker.step(&tick);
        }
        assert!(tracker.step(&base_tick(500)).is_none());
        assert_eq!(tracker.score(), 0);
    }
}
