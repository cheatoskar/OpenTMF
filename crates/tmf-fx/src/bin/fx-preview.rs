//! `fx-preview`: runs the car effects on synthetic drives and writes preview images, plus a
//! sheet with the curves of every particle type.
//!
//! Usage: `fx-preview <out-dir> [--packs <dir>]`. Writes `fx-asphalt.png`, `fx-dirt.png`,
//! `fx-water.png`, `fx-curves.png`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tmf_fx::math::{self, V3, add, mat_vec};
use tmf_fx::model::ParticleModel;
use tmf_fx::raster::{Canvas, Texture};
use tmf_fx::sim::sample_envelope;
use tmf_fx::vehicle::{EmitterTable, Quality, VehicleStruct};
use tmf_fx::{FxCamera, FxModels, VehicleFx, VehicleInput, WheelInput};
use tmf_pak::PackSet;

/// FL, FR, RR, RL contact points in car space (wheel pivots at rest, y on the ground).
const WHEELS: [V3; 4] = [[0.863, 0.0, 1.782], [-0.863, 0.0, 1.782], [-0.885, 0.0, -1.206], [0.885, 0.0, -1.206]];

struct Drive {
    name: &'static str,
    surface: u16,
    /// Car pose at time t (s): position, yaw (rad), speed vector, sliding.
    pose: fn(f32) -> (V3, f32, V3, bool),
    seconds: f32,
    camera: FxCamera,
    ground: [f32; 3],
}

fn yaw_quat(yaw: f32) -> [f32; 4] {
    let (s, c) = (yaw * 0.5).sin_cos();
    [0.0, s, 0.0, c]
}

fn drift(t: f32) -> (V3, f32, V3, bool) {
    // Circle of 14 m at 16 m/s, nose turned 30° into the curve: a drift.
    let (r, v) = (14.0, 16.0);
    let a = t * v / r;
    let pos = [r * a.cos(), 0.0, r * a.sin()];
    let vel = [-v * a.sin(), 0.0, v * a.cos()];
    let heading = vel[0].atan2(vel[2]) + 0.5;
    (pos, heading, vel, t > 0.4)
}

fn straight_slide(t: f32) -> (V3, f32, V3, bool) {
    let v = 22.0;
    let pos = [0.0, 0.0, -40.0 + v * t];
    let wiggle = (t * 2.5).sin() * 0.35;
    (pos, wiggle, [0.0, 0.0, v], wiggle.abs() > 0.15)
}

fn into_water(t: f32) -> (V3, f32, V3, bool) {
    let v = 18.0;
    (([0.0, 0.0, -20.0 + v * t]), 0.0, [0.0, 0.0, v], false)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(args.get(1).map(String::as_str).unwrap_or("."));
    let packs_arg = args.iter().position(|a| a == "--packs").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let packs_dir = tmf_paths::find_packs(packs_arg.as_deref()).expect("packs folder not found (--packs)");
    let packs = PackSet::open(&packs_dir).expect("open paks");
    std::fs::create_dir_all(&out).expect("target folder");

    let (table, err) = EmitterTable::load_or_stand_in(&packs, VehicleStruct::StadiumCar);
    if let Some(e) = err {
        eprintln!("VehicleStruct not readable, substitute table: {e}");
    }
    let models = FxModels::load(&packs, &table, Quality::High);
    for (p, e) in &models.errors {
        eprintln!("Model missing: {p}: {e}");
    }
    let mut textures: HashMap<String, Texture> = HashMap::new();
    for (_, tex) in &models.models {
        for t in tex.iter().filter_map(|t| t.path.as_ref()) {
            if textures.contains_key(t) {
                continue;
            }
            match tmf_gbx::load_bitmap(&packs, t).ok().and_then(|i| Texture::from_image(&i)) {
                Some(x) => {
                    textures.insert(t.clone(), x);
                }
                None => eprintln!("Texture not loadable: {t}"),
            }
        }
    }

    if let Some(dir) = args.iter().position(|a| a == "--textures").and_then(|i| args.get(i + 1)) {
        std::fs::create_dir_all(dir).expect("Texturordner");
        for (name, t) in &textures {
            let file = name.rsplit(['\\', '/']).next().unwrap_or(name).replace(".Texture.gbx", ".png").replace(".Texture.Gbx", ".png");
            let img = image::RgbaImage::from_raw(t.width, t.height, t.rgba.clone()).expect("image size");
            img.save(Path::new(dir).join(file)).expect("write PNG");
        }
    }
    let drives = [
        Drive {
            name: "fx-asphalt",
            surface: 16,
            pose: drift,
            seconds: 3.2,
            camera: FxCamera::looking([-2.0, 3.0, -16.0], math::sub([-12.0, 0.5, -3.0], [-2.0, 3.0, -16.0])),
            ground: [0.32, 0.33, 0.35],
        },
        Drive {
            name: "fx-dirt",
            surface: 6,
            pose: straight_slide,
            seconds: 2.6,
            camera: FxCamera::looking([9.0, 3.5, 24.0], math::sub([0.0, 1.0, 4.0], [9.0, 3.5, 24.0])),
            ground: [0.42, 0.33, 0.22],
        },
        Drive {
            name: "fx-water",
            surface: 13,
            pose: into_water,
            seconds: 1.6,
            camera: FxCamera::looking([10.0, 3.0, 18.0], math::sub([0.0, 1.0, 4.0], [10.0, 3.0, 18.0])),
            ground: [0.16, 0.3, 0.38],
        },
    ];
    for d in &drives {
        let mut fx = VehicleFx::new(&models, &table, Quality::High, 1);
        let ticks = (d.seconds * 100.0) as i64;
        let mut last_pos = [0.0; 3];
        for tick in 0..=ticks {
            let t = tick as f32 / 100.0;
            let (pos, yaw, vel, slide) = (d.pose)(t);
            let rot = yaw_quat(yaw);
            let m = math::quat_to_m3(rot);
            // The water drive enters the water at z = 0.
            let surface = if d.surface == 13 && pos[2] < 0.0 { 16 } else { d.surface };
            let wheels = WHEELS.map(|w| WheelInput {
                contact_pos: add(pos, mat_vec(&m, w)),
                contact: true,
                surface,
                sliding: slide,
            });
            fx.update(&VehicleInput {
                time_ms: tick * 10,
                position: add(pos, [0.0, 0.5, 0.0]),
                rotation: rot,
                velocity: vel,
                wheels,
                sliding: slide,
                lights_on: false,
            });
            last_pos = pos;
        }
        let frame = fx.frame(ticks as f64 * 10.0 + 5.0, &d.camera);
        let mut c = Canvas::new(960, 540, d.camera, 60.0, [0.55, 0.68, 0.85]);
        let g = d.ground;
        // Checkerboard ground in 4 m tiles (tiles behind the camera are skipped whole).
        for i in -15..15 {
            for j in -15..15 {
                let (x, z) = (i as f32 * 4.0, j as f32 * 4.0);
                let k = if (i + j) % 2 == 0 { 1.0 } else { 0.9 };
                c.quad([[x, 0.0, z], [x + 4.0, 0.0, z], [x + 4.0, 0.0, z + 4.0], [x, 0.0, z + 4.0]], [g[0] * k, g[1] * k, g[2] * k, 1.0]);
            }
        }
        // Car footprint as a dark box outline on the ground.
        let (_, yaw, _, _) = (d.pose)(d.seconds);
        let m = math::quat_to_m3(yaw_quat(yaw));
        let body = [[1.0, 0.01, 2.2], [-1.0, 0.01, 2.2], [-1.0, 0.01, -1.8], [1.0, 0.01, -1.8]].map(|p| add(last_pos, mat_vec(&m, p)));
        c.quad(body, [0.1, 0.1, 0.12, 0.85]);
        c.frame(&frame, |p| p.and_then(|p| textures.get(p)));
        let path = out.join(format!("{}.png", d.name));
        c.save_png(&path).expect("write PNG");
        println!(
            "{}: {} live particles, {} billboards in {} batches, {} trail segments -> {}",
            d.name,
            fx.system().live_count(),
            frame.billboard_count(),
            frame.billboards.len(),
            frame.ribbon_segment_count(),
            path.display()
        );
    }
    curves(&packs, &out.join("fx-curves.png"));
}

/// One row per particle type: size over life (orange), transparency over life (white), colour
/// gradient (strip), intensity filter (blue).
fn curves(packs: &PackSet, path: &Path) {
    let mut rows = Vec::new();
    for p in tmf_fx::VEHICLE_MODELS {
        match ParticleModel::load(packs, p) {
            Ok(m) => {
                for t in &m.types {
                    rows.push((format!("{}/{}", m.short_name(), t.name.clone().unwrap_or_default()), t.clone()));
                }
            }
            Err(e) => eprintln!("{p}: {e}"),
        }
    }
    let (w, rh) = (720u32, 60u32);
    let cam = FxCamera::looking([0.0; 3], [0.0, 0.0, 1.0]);
    let mut c = Canvas::new(w, rh * rows.len() as u32, cam, 60.0, [0.12, 0.12, 0.14]);
    for (i, (name, t)) in rows.iter().enumerate() {
        let y = i as u32 * rh;
        c.rect([0, y + rh - 1, w, 1], [0.3, 0.3, 0.3]);
        let max = t.size_over_life.values.iter().fold(1.0f32, |a, b| a.max(*b));
        c.plot([10, y + 4, 300, rh - 10], &sample_envelope(&t.size_over_life, 300), max, [1.0, 0.6, 0.1]);
        c.plot([10, y + 4, 300, rh - 10], &sample_envelope(&t.transparency_over_life, 300), 1.0, [0.95, 0.95, 0.95]);
        c.plot([10, y + 4, 300, rh - 10], &sample_envelope(&t.intensity_filter, 300), 1.0, [0.3, 0.6, 1.0]);
        for x in 0..300u32 {
            let col = t.color_gradient.eval(x as f32 / 299.0);
            c.rect([330 + x, y + 8, 1, rh - 16], col);
        }
        // Life (s) and size as bars on the right: grey = life up to 3 s, green = size up to 3 m.
        c.rect([650, y + 10, (t.life.min(3.0) / 3.0 * 60.0) as u32, 12], [0.6, 0.6, 0.6]);
        c.rect([650, y + 30, (t.size.min(3.0) / 3.0 * 60.0) as u32, 12], [0.3, 0.8, 0.3]);
        println!("Curves {i}: {name}");
    }
    c.save_png(path).expect("write PNG");
    println!("-> {}", path.display());
}
