//! `CPlugLight` (`*.Light.Gbx`) and the light nodes of vehicle solids.
//!
//! A `CPlugLight` is one chunk (0x0901d002): the embedded `CGxLight*` node (point, ball, spot or
//! frustum), a function, a flare bitmap, a projector bitmap and a flag word. Measured on the 140
//! light files of the packs:
//! - `GxLight` chunk 0x04001009: colour, flag word, nine floats (`params[0]` is 4 for the headlight
//!   projector, 0 for the rear light, 1 otherwise; the order of the rest is not decoded).
//! - `GxLightPoint` chunk 0x04003004: flare size and z bias.
//! - `GxLightBall` chunk 0x04002006: a small integer and ten floats (the headlight projector has 2, 20, 2, 8, 0, 10).
//! - `GxLightFrustum` chunk 0x0400a006: `is_ortho`, then for a perspective projector `-0.8038 -0.2679 0.5 0.8038`:
//!   the horizontal and vertical tangents have exactly the ratio 3:1 (tan 15 degrees), i.e. 30 degrees
//!   vertical field of view and a 3:1 aspect. The last 12 bytes are uninitialised memory.
//! - `GxLightSpot` chunk 0x0400b001: inner, outer and flare angle (degrees) and the cone exponent; chunk 0x0400b002
//!   (written after it): a flag word and six floats that overwrite them (analysis of the original executable).

use tmf_pak::PackSet;

use crate::archive::{Archive, NodeDump, NodeRef, Value, open_verified};
use crate::{Error, Result};

const CPLUG_TREE_LIGHT: u32 = 0x0906_2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightShape {
    Point,
    Ball,
    Spot,
    Frustum,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlugLight {
    pub shape: LightShape,
    pub color: [f32; 3],
    /// `GxLight` flag word (0x49 projector, 0x50 flare lights).
    pub gx_flags: u32,
    /// The nine floats of `GxLight` chunk 0x04001009, in file order.
    pub params: [f32; 9],
    pub flare_size: f32,
    pub flare_bias_z: f32,
    pub ball_mode: u32,
    pub ball: [f32; 10],
    /// Spot cone: inner, outer and flare angle in degrees, exponent (`GxLightSpot` +0x94, +0x98, +0x9c, +0xa8).
    pub spot: Option<[f32; 4]>,
    /// `is_ortho` and the four extents of the frustum chunk (only for [`LightShape::Frustum`]).
    pub frustum: Option<(bool, [f32; 4])>,
    /// Far distance of the frustum chunk (second float after the extents, read as `padding` by the archive
    /// reader): 100 m for `SportFrontProjs` (extents -3t, -t, 0.5, 3t, then t, 100 with t = tan 15°).
    pub frustum_far: Option<f32>,
    /// Plain path of the flare sprite.
    pub flare_bitmap: Option<String>,
    /// Plain path of the projected texture.
    pub projector_bitmap: Option<String>,
    /// `CPlugLight` flag word: bit 0 `NightOnly`, bit 1 `ReflectByGround`, bit 2 `DuplicateGxLight`,
    /// bit 3 `SceneLightOnlyWhenTreeVisible` (order of the class parameters 0x0901d004..7).
    pub flags: u32,
}

impl PlugLight {
    /// Lit only when the mood is a night mood (`tmf_mood::MoodParams::is_night`).
    pub fn night_only(&self) -> bool {
        self.flags & 1 != 0
    }

    /// Projects a texture (the headlight and shadow projectors).
    pub fn is_projector(&self) -> bool {
        self.shape == LightShape::Frustum && self.projector_bitmap.is_some()
    }

    /// Vertical field of view in degrees of a perspective frustum, from the extent tangents.
    pub fn frustum_fov_y_deg(&self) -> Option<f32> {
        let (ortho, e) = self.frustum?;
        (!ortho).then(|| 2.0 * e[1].abs().atan().to_degrees())
    }

    /// Horizontal and vertical half-extent tangents of a perspective frustum.
    pub fn frustum_tangents(&self) -> Option<[f32; 2]> {
        let (ortho, e) = self.frustum?;
        (!ortho).then(|| [e[3].abs(), e[1].abs()])
    }
}

fn floats<const N: usize>(n: &NodeDump, name: &str) -> Option<[f32; N]> {
    let v = n.field(name)?.as_floats()?;
    v.get(..N)?.try_into().ok()
}

/// The later chunk 0x0400b002 overwrites the angles of 0x0400b001 (+0x94..+0x9c) and the exponent (+0xa8).
fn spot_cone(gx: &NodeDump) -> Option<[f32; 4]> {
    match floats::<6>(gx, "spot2") {
        Some(v) => Some([v[0], v[1], v[2], v[5]]),
        None => floats::<4>(gx, "spot"),
    }
}

fn bitmap(a: &Archive, source: &str, n: &NodeDump, name: &str) -> Option<String> {
    match n.field(name)?.as_node()? {
        NodeRef::External(i) => a.ref_path(source, i),
        _ => None,
    }
}

/// Reads the decoded archive of a `CPlugLight`. `source` is its plain path (resolves the bitmaps).
pub fn plug_light(a: &Archive, source: &str) -> Result<PlugLight> {
    let root = a
        .root()
        .ok_or_else(|| Error::Format(format!("{source}: no root node")))?;
    let Some(NodeRef::Embedded(i)) = root.field("gx_light").and_then(Value::as_node) else {
        return Err(Error::Format(format!("{source}: no embedded light source")));
    };
    let gx = a
        .nodes
        .get(&i)
        .ok_or_else(|| Error::Format(format!("{source}: light node {i:x}")))?;
    let shape = match gx.class_id {
        0x0400_3000 => LightShape::Point,
        0x0400_2000 => LightShape::Ball,
        0x0400_b000 => LightShape::Spot,
        0x0400_a000 => LightShape::Frustum,
        c => return Err(Error::Unsupported(format!("{source}: light class {c:08x}"))),
    };
    let missing = |what: &str| Error::Format(format!("{source}: {what} missing"));
    let flare = floats::<2>(gx, "flare");
    Ok(PlugLight {
        shape,
        color: floats::<3>(gx, "color").ok_or_else(|| missing("colour"))?,
        gx_flags: gx.field("flags").and_then(Value::as_u32).unwrap_or(0),
        params: floats::<9>(gx, "params").ok_or_else(|| missing("parameters"))?,
        flare_size: flare.map_or(0.0, |f| f[0]),
        flare_bias_z: flare.map_or(0.0, |f| f[1]),
        ball_mode: gx.field("ball_mode").and_then(Value::as_u32).unwrap_or(0),
        ball: floats::<10>(gx, "ball").unwrap_or([0.0; 10]),
        spot: spot_cone(gx),
        frustum: floats::<4>(gx, "frustum")
            .map(|e| (gx.field("is_ortho").and_then(Value::as_u32) == Some(1), e)),
        frustum_far: match gx.field("padding") {
            Some(Value::Bytes { preview, .. }) => preview
                .get(4..8)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .filter(|f| f.is_finite() && *f > 0.0),
            _ => None,
        },
        flare_bitmap: bitmap(a, source, root, "bitmap_flare"),
        projector_bitmap: bitmap(a, source, root, "bitmap_projector"),
        flags: root.field("flags").and_then(Value::as_u32).unwrap_or(0),
    })
}

/// Reads and decodes a light file from the packs.
pub fn read_plug_light(packs: &PackSet, path: &str) -> Result<PlugLight> {
    let (_, a) = open_verified(packs, path)?;
    plug_light(&a, path)
}

/// A `CPlugTreeLight` of a vehicle solid: where a light hangs on the car.
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleLight {
    /// Node name (`1LightFProj` headlight projector, `1FLLight1` flare, `1ShadProj` shadow projector).
    pub name: String,
    /// Column-major 3x4 matrix (three axes, then the translation), car-local, y up, z forward.
    pub location: [f32; 12],
    /// Plain path of the `.Light.Gbx`.
    pub light: Option<String>,
}

/// Light nodes of a vehicle solid (`Vehicles\Media\Solid\<Env>Car.Solid.Gbx`).
pub fn vehicle_lights(packs: &PackSet, solid_path: &str) -> Result<Vec<VehicleLight>> {
    let (_, a) = open_verified(packs, solid_path)?;
    Ok(a.nodes
        .values()
        .filter(|n| n.class_id == CPLUG_TREE_LIGHT)
        .filter_map(|n| {
            let name = n.field("name")?.as_str()?.to_string();
            let location = floats::<12>(n, "location")?;
            let light = match n.field("light")?.as_node()? {
                NodeRef::External(i) => a.ref_path(solid_path, i),
                _ => None,
            };
            Some(VehicleLight { name, location, light })
        })
        .collect())
}

/// Solid of the player car of an environment (`Stadium`, `Rally`, `Snow`/`Alpine`, `Bay`, `Coast`,
/// `Island`, `Speed`/`Desert`); Island uses `SportCar`, Desert `American`.
pub fn vehicle_solid_path(environment: &str) -> Option<&'static str> {
    Some(match environment.to_ascii_lowercase().as_str() {
        "stadium" => r"Vehicles\Media\Solid\StadiumCar.Solid.Gbx",
        "rally" => r"Vehicles\Media\Solid\RallyCar.Solid.Gbx",
        "snow" | "alpine" => r"Vehicles\Media\Solid\SnowCar.Solid.Gbx",
        "bay" => r"Vehicles\Media\Solid\BayCar.Solid.Gbx",
        "coast" => r"Vehicles\Media\Solid\CoastCar.Solid.Gbx",
        "island" => r"Vehicles\Media\Solid\SportCar.Solid.Gbx",
        "desert" | "speed" => r"Vehicles\Media\Solid\American.Solid.Gbx",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_path_per_environment() {
        assert!(vehicle_solid_path("Rally").unwrap().ends_with("RallyCar.Solid.Gbx"));
        assert!(vehicle_solid_path("island").unwrap().ends_with("SportCar.Solid.Gbx"));
        assert!(vehicle_solid_path("Speed").unwrap().ends_with("American.Solid.Gbx"));
        assert!(vehicle_solid_path("moon").is_none());
    }

    /// Needs the installed packs: headlight projector, flare light and shadow projector of the rally car.
    #[test]
    #[ignore]
    fn rally_car_lights() {
        let Some(dir) = tmf_paths::find_packs(None) else { return };
        let packs = PackSet::open(&dir).unwrap();
        let lights = vehicle_lights(&packs, vehicle_solid_path("Rally").unwrap()).unwrap();
        let proj = lights.iter().find(|l| l.name == "1LightFProj").unwrap();
        assert_eq!(proj.location[9..], [0.0, 0.57, 1.0]);
        let l = read_plug_light(&packs, proj.light.as_deref().unwrap()).unwrap();
        assert_eq!(l.shape, LightShape::Frustum);
        assert!(l.is_projector() && l.night_only());
        assert_eq!(l.color, [1.0; 3]);
        assert_eq!(l.params[0], 4.0);
        let t = l.frustum_tangents().unwrap();
        assert!((t[0] / t[1] - 3.0).abs() < 1e-3);
        assert!((l.frustum_fov_y_deg().unwrap() - 30.0).abs() < 0.01);
        assert!(l.projector_bitmap.unwrap().ends_with("CarLights.Texture.gbx"));
        // every light file of the vehicles decodes
        for n in ["CarFrontLight", "CarFrontLightSmall", "CarRearLight", "RallyCarShadowProj"] {
            let l = read_plug_light(&packs, &format!(r"Vehicles\Media\Light\{n}.Light.Gbx")).unwrap();
            assert_eq!(l.shape == LightShape::Frustum, n.ends_with("Proj"));
        }
    }

    /// All 140 light files of the packs decode and verify.
    #[test]
    #[ignore]
    fn all_light_files_decode() {
        let Some(dir) = tmf_paths::find_packs(None) else { return };
        let packs = PackSet::open(&dir).unwrap();
        let files = packs.find_by_class(0x0901_d000);
        assert!(files.len() >= 100);
        let mut shapes = std::collections::HashMap::new();
        for e in &files {
            let (_, a) = open_verified(&packs, &format!("{}:{}", e.pack, e.path)).unwrap_or_else(|err| panic!("{}: {err}", e.path));
            let l = plug_light(&a, e.path).unwrap_or_else(|err| panic!("{}: {err}", e.path));
            *shapes.entry(format!("{:?}", l.shape)).or_insert(0) += 1;
        }
        println!("{} files: {shapes:?}", files.len());
    }
}
