//! Spot and ball lights of the block solids (`CPlugTreeLight`, e.g. the platform floodlights, the `AmbientBall` of the
//! Rally start) added to the vertex prelight of the vertex-lit shaders on the CPU outside the Stadium:
//! `Color0 = saturate(2·AmbGrad·AmbCube + Σ ball + Σ spot)`.

use glam::{Mat4, Vec3};

use crate::linked::iso4;

/// A spot or ball light of a solid in solid space.
#[derive(Clone, Debug, PartialEq)]
pub struct SolidLight {
    /// Tree chain down to the `CPlugTreeLight` (solid space); the beam runs along its z axis.
    pub local: Mat4,
    /// Diffuse colour × two intensity factors.
    pub diffuse: [f32; 3],
    /// Radius and the two hyperbolic attenuation terms.
    pub radius: f32,
    pub k1: f32,
    pub k2: f32,
    /// Attenuation 1 − (d/r)² instead of 1 / (1 + d·(k1 + d·k2)).
    pub one_minus_d2: bool,
    /// Full cone angles in degrees (inner, outer) and the falloff exponent.
    pub cone_deg: [f32; 2],
    pub falloff: f32,
    /// Ball light: no cone.
    pub ball: bool,
    /// `CPlugLight` flag bit 0.
    pub night_only: bool,
    /// Half extent of the square light source in metres (`GxLightBall` +0x80, fifth float of chunk 0x04002006);
    /// the lightmap pass averages a spot over positions spread over it.
    pub source_size: f32,
}

/// Lights and visuals of a solid: the visuals (vertex count, first vertex, tree chain) find the placement of the
/// solid from the scene instances, which carry only world transforms.
#[derive(Clone, Debug, Default)]
pub struct SolidLights {
    pub lights: Vec<SolidLight>,
    pub visuals: Vec<(usize, [f32; 3], Mat4)>,
    /// Lens flares of the solid's spot and ball lights, also of lights without `DoLighting`.
    pub flares: Vec<SolidFlare>,
}

/// Lens flare of a spot or ball light of a solid (`GxLight` chunk 0x04003004, `CPlugLight` flare bitmap), solid space.
/// Field offsets are those of `GxLight`/`GxLightBall`/`GxLightSpot` in the Nations exe (chunk readers 00835360,
/// 008379a0, 00839110; `LensFlaresFindVisible` 00959730, `LensFlareAdd` 00959260).
#[derive(Clone, Debug, PartialEq)]
pub struct SolidFlare {
    pub local: Mat4,
    /// Half width of the quad in metres (first float of the flare chunk, +0x5c).
    pub size: f32,
    /// Range within which the eye must be (fourth `GxLightBall` float, +0x74).
    pub radius: f32,
    /// Shift of the visibility test point towards the eye in metres (second float of the flare chunk, +0x60).
    pub bias_z: f32,
    pub color: [f32; 3],
    /// Peak flare intensity `+0x50 · +0x24` (sixth and first `GxLight` parameter): the flare colour is
    /// `colour · intensity`, clamped to 1.
    pub intensity: f32,
    /// Full flare angle in degrees: third `GxLightSpot` float (+0x9c, its half-angle cosine +0xb4 is the test);
    /// 360 for balls (always in the cone).
    pub cone_deg: f32,
    pub texture: String,
    pub night_only: bool,
}

/// A placed lens flare (world space), drawn like the car's lamp flares (`SceneRenderer::set_block_flares`).
#[derive(Clone, Debug, PartialEq)]
pub struct BlockFlare {
    pub pos: Vec3,
    /// Beam direction (z axis of the light node).
    pub dir: Vec3,
    pub size: f32,
    pub radius: f32,
    pub bias_z: f32,
    pub color: [f32; 3],
    pub intensity: f32,
    pub cone_deg: f32,
    pub texture: String,
    pub night_only: bool,
}

/// A placed light (world space), uploaded to the shader; a ball has both cone cosines at -2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockLight {
    pub pos: Vec3,
    pub dir: Vec3,
    pub diffuse: [f32; 3],
    pub radius: f32,
    pub k1: f32,
    pub k2: f32,
    pub one_minus_d2: bool,
    /// cos of the half angles (inner, outer).
    pub cos_inner: f32,
    pub cos_outer: f32,
    pub falloff: f32,
    pub night_only: bool,
    pub source_size: f32,
}

impl BlockLight {
    /// Per-vertex contribution with hyperbolic or 1 − (d/r)² attenuation.
    pub fn contribution(&self, p: Vec3, n: Vec3) -> Vec3 {
        let to = self.pos - p;
        let d = to.length();
        if d < 1e-5 || d > self.radius {
            return Vec3::ZERO;
        }
        let l = to / d;
        let cos = self.dir.dot(-l);
        if cos < self.cos_outer {
            return Vec3::ZERO;
        }
        let mut a = if self.one_minus_d2 {
            let x = d / self.radius;
            1.0 - x * x
        } else {
            1.0 / (d * (self.k1 + d * self.k2) + 1.0)
        };
        if cos < self.cos_inner {
            a *= ((cos - self.cos_outer) / (self.cos_inner - self.cos_outer)).powf(self.falloff);
        }
        if a < 1e-4 {
            return Vec3::ZERO;
        }
        a *= n.dot(l).max(0.0);
        Vec3::from_array(self.diffuse) * a
    }
}

/// Places the lights of every corpus whose solid has some. The solid's world placement is
/// `instance transform × inverse(visual chain)` of the first instance whose mesh matches a visual of the solid.
/// Returns the lights and the number of corpora with lights that could not be placed.
pub fn place(
    scene: &tmf_scene::RenderScene,
    extras: &tmf_scene::RenderSceneExtras,
    solid: &dyn Fn(&str) -> Option<std::sync::Arc<SolidLights>>,
) -> (Vec<BlockLight>, usize) {
    let (placed, missed) = placed_solids(scene, extras, solid, |sl| !sl.lights.is_empty());
    let mut out = Vec::new();
    for (root, sl) in placed {
        for l in &sl.lights {
            let m = root * l.local;
            let half = |deg: f32| if l.ball { -2.0 } else { (deg.to_radians() * 0.5).cos() };
            out.push(BlockLight {
                pos: m.w_axis.truncate(),
                dir: m.z_axis.truncate().normalize_or(Vec3::NEG_Y),
                diffuse: l.diffuse,
                radius: l.radius,
                k1: l.k1,
                k2: l.k2,
                one_minus_d2: l.one_minus_d2,
                cos_inner: half(l.cone_deg[0]),
                cos_outer: half(l.cone_deg[1]),
                falloff: l.falloff,
                night_only: l.night_only,
                source_size: l.source_size,
            });
        }
    }
    (out, missed)
}

/// Lens flares of every placed solid. A solid used by several corpora at one spot (detail levels) yields one flare
/// per light; different lights at the same node (a mast's flood and screen light) keep their own.
pub fn place_flares(
    scene: &tmf_scene::RenderScene,
    extras: &tmf_scene::RenderSceneExtras,
    solid: &dyn Fn(&str) -> Option<std::sync::Arc<SolidLights>>,
) -> Vec<BlockFlare> {
    let (placed, _) = placed_solids(scene, extras, solid, |sl| !sl.flares.is_empty());
    let mut out: Vec<BlockFlare> = Vec::new();
    for (root, sl) in placed {
        for f in &sl.flares {
            let m = root * f.local;
            let pos = m.w_axis.truncate();
            if out.iter().any(|o| {
                o.pos.distance_squared(pos) < 1e-4
                    && o.texture == f.texture
                    && o.size == f.size
                    && o.cone_deg == f.cone_deg
                    && o.intensity == f.intensity
                    && o.color == f.color
            }) {
                continue;
            }
            out.push(BlockFlare {
                pos,
                dir: m.z_axis.truncate().normalize_or(Vec3::NEG_Y),
                size: f.size,
                radius: f.radius,
                bias_z: f.bias_z,
                color: f.color,
                intensity: f.intensity,
                cone_deg: f.cone_deg,
                texture: f.texture.clone(),
                night_only: f.night_only,
            });
        }
    }
    out
}

/// World placement (`instance transform × inverse(visual chain)`) of every corpus whose solid passes `keep`.
fn placed_solids(
    scene: &tmf_scene::RenderScene,
    extras: &tmf_scene::RenderSceneExtras,
    solid: &dyn Fn(&str) -> Option<std::sync::Arc<SolidLights>>,
    keep: impl Fn(&SolidLights) -> bool,
) -> (Vec<(Mat4, std::sync::Arc<SolidLights>)>, usize) {
    let mut by_corpus: Vec<Vec<usize>> = vec![Vec::new(); extras.corpora.len()];
    for (i, c) in extras.instance_corpus.iter().enumerate() {
        if let Some(c) = c
            && let Some(v) = by_corpus.get_mut(*c as usize)
        {
            v.push(i);
        }
    }
    let mut out = Vec::new();
    let mut missed = 0;
    for (k, corpus) in extras.corpora.iter().enumerate() {
        if corpus.solid_path.is_empty() {
            continue;
        }
        let Some(sl) = solid(&corpus.solid_path) else { continue };
        if !keep(&sl) {
            continue;
        }
        let root = by_corpus[k].iter().find_map(|&i| {
            let inst = &scene.instances[i];
            let mesh = scene.meshes.get(inst.mesh as usize)?;
            let first = mesh.vertices.first()?.position;
            sl.visuals
                .iter()
                .find(|(n, p, _)| *n == mesh.vertices.len() && (Vec3::from_array(*p) - Vec3::from_array(first)).abs().max_element() < 1e-3)
                .map(|(_, _, chain)| Mat4::from_cols_array_2d(&inst.transform) * chain.inverse())
        });
        let Some(root) = root else {
            missed += 1;
            continue;
        };
        out.push((root, sl));
    }
    (out, missed)
}

/// Tree chain of a `GmIso4` list as read from the solid (outermost first).
pub fn chain(locations: &[[f32; 12]]) -> Mat4 {
    locations.iter().fold(Mat4::IDENTITY, |acc, l| acc * iso4(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lamp() -> BlockLight {
        // PlatFormLamp.Light.Gbx: colour (1, 0.941, 0.769), radius 64, k2 0.00198, cone 70/140, falloff 1
        BlockLight {
            pos: Vec3::new(0.0, 10.0, 0.0),
            dir: Vec3::NEG_Y,
            diffuse: [1.0, 0.941, 0.769],
            radius: 64.0,
            k1: 0.0,
            k2: 0.001_982_7,
            one_minus_d2: false,
            cos_inner: 35f32.to_radians().cos(),
            cos_outer: 70f32.to_radians().cos(),
            falloff: 1.0,
            night_only: true,
            source_size: 0.0,
        }
    }

    #[test]
    fn spot_on_the_axis_is_hyperbolic_times_n_dot_l() {
        let c = lamp().contribution(Vec3::ZERO, Vec3::Y);
        let a = 1.0 / (1.0 + 100.0 * 0.001_982_7);
        assert!((c.x - a).abs() < 1e-5 && (c.z - a * 0.769).abs() < 1e-5, "{c}");
    }

    #[test]
    fn ball_has_no_cone() {
        // RaceAmbientBall.Light.Gbx (Rally start): colour (0.933, 0.722, 0.4), radius 48, mode 8 (1 - (d/r)^2)
        let b = BlockLight {
            pos: Vec3::new(0.0, 4.0, 0.0),
            dir: Vec3::Z,
            diffuse: [0.933, 0.722, 0.4],
            radius: 48.0,
            k1: 0.0,
            k2: 0.003_524_8,
            one_minus_d2: true,
            cos_inner: -2.0,
            cos_outer: -2.0,
            falloff: 0.0,
            night_only: true,
            source_size: 0.0,
        };
        let p = Vec3::new(-20.0, 0.0, 0.0);
        let d = (400f32 + 16.0).sqrt();
        let want = (1.0 - (d / 48.0) * (d / 48.0)) * (4.0 / d) * 0.933;
        assert!((b.contribution(p, Vec3::Y).x - want).abs() < 1e-5);
        assert_eq!(b.contribution(Vec3::new(0.0, 4.0, 49.0), Vec3::Y), Vec3::ZERO);
    }

    #[test]
    fn spot_cone_and_range() {
        let l = lamp();
        // 80° off the axis: outside the 140° cone
        assert_eq!(l.contribution(Vec3::new(56.7, 0.0, 0.0), Vec3::Y), Vec3::ZERO);
        // between the half angles 35° and 70°: linear ramp with falloff 1
        let p = Vec3::new(10.0, 0.0, 0.0); // 45° off the axis
        let cos = 45f32.to_radians().cos();
        let ramp = (cos - l.cos_outer) / (l.cos_inner - l.cos_outer);
        let d = 200f32.sqrt();
        let want = ramp / (1.0 + d * d * l.k2) * cos;
        assert!((l.contribution(p, Vec3::Y).x - want).abs() < 1e-5);
        // beyond the radius
        assert_eq!(l.contribution(Vec3::new(0.0, -60.0, 0.0), Vec3::Y), Vec3::ZERO);
        // facing away
        assert_eq!(l.contribution(Vec3::ZERO, Vec3::NEG_Y), Vec3::ZERO);
    }
}
