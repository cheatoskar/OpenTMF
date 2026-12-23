//! The end of a cup: the first three cars on three blocks, and a camera that goes around them. Own simple shapes high over
//! the track, so that no block of it is in the way.

use std::f32::consts::TAU;
use std::time::Instant;

use glam::{Mat4, Quat, Vec3};
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer};
use tmf_scene::CarState;

const HEIGHT_M: f32 = 90.0;
/// Seconds per round of the camera.
const ROUND_S: f32 = 24.0;
const DISTANCE_M: f32 = 13.0;
/// Middle of the wheels to the middle of the car.
const CAR_M: f32 = 0.35;
/// Across, height and colour by place.
const BLOCKS: [(f32, f32, [f32; 4]); 3] = [(0.0, 1.6, [0.95, 0.75, 0.2, 1.0]), (4.6, 1.0, [0.75, 0.78, 0.82, 1.0]), (-4.6, 0.6, [0.7, 0.42, 0.22, 1.0])];
const FLOOR: [f32; 4] = [0.16, 0.18, 0.22, 1.0];

/// The shape all blocks are made of; belongs to the track that is loaded.
pub fn block_mesh(scene: &mut SceneRenderer, cube: &tmf_scene::Mesh) -> DynamicMeshId {
    scene.add_dynamic_mesh(cube, DynamicMaterial { class: MaterialClass::Opaque, color: [1.0; 4], texture: None })
}

pub struct Podium {
    /// Players, the winner first.
    first: Vec<u8>,
    /// Where it stands and since when.
    at: Option<(Vec3, Instant)>,
}

impl Podium {
    pub fn new(first: Vec<u8>) -> Podium {
        Podium { first, at: None }
    }

    /// Over the place where the own car is when it begins.
    pub fn stand(&mut self, car: Vec3, now: Instant) {
        self.at.get_or_insert((car + Vec3::Y * HEIGHT_M, now));
    }

    fn center(&self) -> Vec3 {
        self.at.map_or(Vec3::ZERO, |(p, _)| p)
    }

    /// Place from 0 and player.
    pub fn cars(&self) -> impl Iterator<Item = (usize, u8)> {
        let there = if self.at.is_some() { BLOCKS.len() } else { 0 };
        self.first.iter().copied().enumerate().take(there)
    }

    pub fn car(&self, place: usize) -> (Vec3, CarState) {
        let (across, height, _) = BLOCKS[place.min(BLOCKS.len() - 1)];
        let p = self.center() + Vec3::new(across, height + CAR_M, 0.0);
        (p, CarState { position: p.to_array(), rotation: Quat::IDENTITY.to_array(), wheel_contact: [true; 4], ..Default::default() })
    }

    pub fn draw(&self, cube: DynamicMeshId, out: &mut Vec<DynamicObject>) {
        if self.at.is_none() {
            return;
        }
        let mut block = |at: Vec3, size: Vec3, tint| out.push(DynamicObject { mesh: cube, transform: Mat4::from_scale_rotation_translation(size, Quat::IDENTITY, at), tint });
        let c = self.center();
        block(c - Vec3::Y * 0.4, Vec3::new(18.0, 0.4, 9.0), FLOOR);
        for (across, height, tint) in BLOCKS {
            block(c + Vec3::X * across, Vec3::new(4.0, height, 5.6), tint);
        }
    }

    /// Eye and target.
    pub fn camera(&self, now: Instant) -> (Vec3, Vec3) {
        let t = self.at.map_or(0.0, |(_, since)| now.saturating_duration_since(since).as_secs_f32());
        let a = t / ROUND_S * TAU;
        let target = self.center() + Vec3::Y * 1.4;
        (target + Vec3::new(DISTANCE_M * a.sin(), 3.5, DISTANCE_M * a.cos()), target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_winner_stands_highest_and_the_camera_goes_around() {
        let now = Instant::now();
        let mut p = Podium::new(vec![7, 2]);
        assert_eq!(p.cars().count(), 0, "not before it stands somewhere");
        p.stand(Vec3::new(100.0, 10.0, 50.0), now);
        p.stand(Vec3::ZERO, now);
        assert_eq!(p.cars().collect::<Vec<_>>(), [(0, 7), (1, 2)]);
        assert!(p.car(0).0.y > p.car(1).0.y && p.car(1).0.y > p.car(2).0.y);
        let (a, target) = p.camera(now);
        let (b, _) = p.camera(now + Duration::from_secs_f32(ROUND_S / 2.0));
        assert!((a.z - target.z - DISTANCE_M).abs() < 1e-3 && (b.z - target.z + DISTANCE_M).abs() < 1e-2);
    }
}
