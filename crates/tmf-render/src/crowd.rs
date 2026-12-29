//! Which cars of a crowd are drawn, and how finely. The game picks the level of a car once, by its role and the option
//! `TmCarQuality` (analysis of the original executable), and
//! knows no distances: `StadiumCar.Solid` has none. The sizes and numbers here are our own, for hundreds of cars the game
//! never shows; up to [`PLAIN_CARS`] nothing is left out or made coarser.

use glam::Vec3;

use crate::Camera;
use crate::renderer::{SHADOW_EXTENT, SHADOW_FAR_EXTENT, SceneRenderer, shadow_reach};
use crate::scene::Frustum;

/// Up to this many cars at once each is drawn whole.
pub const PLAIN_CARS: usize = 16;

/// Smallest size on the screen (pixels across the car) for a level, and how many cars get it, the nearest first. The
/// Stadium car has 50,000, 16,000 and 3,600 triangles: more than about one per pixel cannot be seen.
const LEVELS: [(f32, usize); 2] = [(300.0, 12), (90.0, 120)];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdCar {
    pub index: usize,
    /// 0 is the finest.
    pub level: usize,
}

struct View {
    frustum: Frustum,
    eye: Vec3,
    /// Pixels a metre covers at a distance of one metre.
    pixels: f32,
    sun: Vec3,
}

/// `cars`: their positions, first the one the shadow cascades follow; `radius`: of the sphere around a car; `finest`: none
/// is made coarser.
fn pick(cars: &[Vec3], radius: f32, view: &View, finest: bool) -> Vec<CrowdCar> {
    if cars.len() <= PLAIN_CARS {
        return (0..cars.len()).map(|index| CrowdCar { index, level: 0 }).collect();
    }
    let focus = cars[0];
    let mut seen: Vec<(u8, f32, usize)> = cars
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(i, &p)| {
            let from_focus = p.distance(focus);
            let shadow = || {
                let (centre, r) = shadow_reach(view.sun, p);
                view.frustum.sphere_visible(centre, r)
            };
            let casts = from_focus <= SHADOW_FAR_EXTENT + radius;
            if !view.frustum.sphere_visible(p, radius) && !(casts && shadow()) {
                return None;
            }
            // The cars of one cascade side by side: its pass then draws them in one call.
            let band = if from_focus <= SHADOW_EXTENT + radius { 0 } else { 1 + u8::from(!casts) };
            Some((band, p.distance(view.eye), i))
        })
        .collect();
    seen.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut left = LEVELS.map(|l| l.1);
    left[0] -= 1;
    let mut out: Vec<(u8, CrowdCar)> = seen
        .into_iter()
        .map(|(band, distance, index)| {
            let size = view.pixels * 2.0 * radius / distance.max(0.1);
            let level = if finest { 0 } else { (0..LEVELS.len()).find(|&l| size >= LEVELS[l].0 && left[l] > 0).unwrap_or(LEVELS.len()) };
            if let Some(n) = left.get_mut(level) {
                *n = n.saturating_sub(1);
            }
            (band, CrowdCar { index, level })
        })
        .collect();
    out.sort_by_key(|o| o.0);
    std::iter::once(CrowdCar { index: 0, level: 0 }).chain(out.into_iter().map(|o| o.1)).collect()
}

impl SceneRenderer {
    /// The cars to draw this frame, in drawing order; the first of `cars` is the one the shadows follow. `finest` (a
    /// video): those not to be seen are left out, the others are drawn whole.
    pub fn pick_crowd(&self, cars: &[Vec3], radius: f32, camera: &Camera, finest: bool) -> Vec<CrowdCar> {
        let view = View {
            frustum: Frustum::from_view_proj(camera.proj * camera.view),
            eye: camera.position,
            pixels: camera.proj.y_axis.y.abs() * 0.5 * self.view_height(),
            sun: self.sun_dir(),
        };
        pick(cars, radius, &view, finest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;

    /// From the origin along -Z, 90 degrees, 1440 pixels high.
    fn view() -> View {
        let proj = glam::camera::rh::proj::directx::perspective(std::f32::consts::FRAC_PI_2, 16.0 / 9.0, 0.2, 6000.0);
        View { frustum: Frustum::from_view_proj(proj * Mat4::IDENTITY), eye: Vec3::ZERO, pixels: 720.0, sun: Vec3::Y }
    }

    #[test]
    fn a_few_cars_stay_as_they_are() {
        // Behind the camera and far away too.
        let cars: Vec<Vec3> = (0..PLAIN_CARS).map(|i| Vec3::Z * (i as f32 * 100.0 - 900.0)).collect();
        let all: Vec<_> = (0..PLAIN_CARS).map(|index| CrowdCar { index, level: 0 }).collect();
        assert_eq!(pick(&cars, 2.5, &view(), false), all);
    }

    #[test]
    fn a_crowd_gets_coarser_with_the_distance_and_within_its_numbers() {
        let cars: Vec<Vec3> = (0..1000).map(|i| Vec3::NEG_Z * (5.0 + i as f32 * 0.5)).collect();
        let got = pick(&cars, 2.5, &view(), false);
        assert_eq!((got.len(), got[0]), (1000, CrowdCar { index: 0, level: 0 }));
        let count = |l| got.iter().filter(|c| c.level == l).count();
        assert_eq!(count(0), 12);
        assert!(count(1) > 0 && count(1) <= 120);
        let mut by_distance = got.clone();
        by_distance.sort_by_key(|c| c.index);
        assert!(by_distance.is_sorted_by_key(|c| c.level));
        // A video: the same cars in the same order, all whole.
        let whole = pick(&cars, 2.5, &view(), true);
        assert!(whole.iter().map(|c| c.index).eq(got.iter().map(|c| c.index)) && whole.iter().all(|c| c.level == 0));
    }

    #[test]
    fn cars_out_of_sight_are_left_out_unless_their_shadow_shows() {
        let mut cars = vec![Vec3::new(0.0, 0.0, 1.0)];
        cars.extend((0..20).map(|i| Vec3::new(0.0, 0.0, 200.0 + i as f32)));
        // Behind the camera next to the focus car: the shadow reaches into the picture.
        cars.push(Vec3::new(0.0, 0.0, 4.0));
        let got = pick(&cars, 2.5, &view(), false);
        assert_eq!(got.iter().map(|c| c.index).collect::<Vec<_>>(), [0, 21]);
    }

    /// The cars of a cascade stand in a row, whatever their distance from the camera.
    #[test]
    fn the_cars_of_a_cascade_come_one_after_the_other() {
        let mut cars = vec![Vec3::NEG_Z * 300.0];
        cars.extend((0..100).map(|i| Vec3::new((i % 7) as f32, 0.0, -10.0 - i as f32 * 5.0)));
        let got = pick(&cars, 2.5, &view(), false);
        let near: Vec<bool> = got.iter().map(|c| cars[c.index].distance(cars[0]) <= SHADOW_FAR_EXTENT + 2.5).collect();
        assert!(near.iter().filter(|n| **n).count() > 5);
        assert!(near.is_sorted_by_key(|n| !n));
    }
}
