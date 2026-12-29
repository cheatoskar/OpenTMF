//! The sea water's own fog and the picture of a camera below the surface.
//!
//! Sources (Nations exe with its map file): analysis of the original executable (end of `RenderZoneElems`),
//! analysis of the original executable, `Techno\Media\Texture\SeaRenderRefraction.Texture.Gbx` (512 x 512,
//! FogMaxDepth 30 m, water fog) and its `SeaWaterFog` (across: time of day, down: way through the water).

use super::*;
use crate::env::WATER_FOG_ROWS;

/// FogMaxDepth (chunk 0x09087006): from this way through the water on, its fog is at its densest (m).
const FOG_MAX_DEPTH: f32 = 30.0;
/// Side of the original's refraction picture; from above ours is finer.
const SIDE: u32 = 512;

/// The camera's near plane reaches below the water.
#[derive(Clone, Copy, Debug)]
pub(super) struct Under {
    /// Height of the near plane above the water at the middle of the picture, and what it gains per NDC x and y. Only its
    /// sign counts.
    pub plane: Vec3,
    /// All of it is below.
    pub whole: bool,
}

/// The column of the mood's time of day. Rally's and Desert's waters have a picture of their own (`WaterFog`).
pub(super) fn water_fog(source: &dyn TextureSource, mood: &tmf_mood::MoodParams) -> Option<[[f32; 4]; WATER_FOG_ROWS]> {
    if !["Island", "Bay", "Coast", "Stadium"].iter().any(|e| mood.environment.eq_ignore_ascii_case(e)) {
        return None;
    }
    let image = source.load(r"Techno\Media\Texture\SeaWaterFog.Texture.gbx").ok()?;
    column(&prepare(image, false, TextureQuality::Full).ok()?, mood.day_x.value)
}

fn column(image: &PreparedTexture, x: f32) -> Option<[[f32; 4]; WATER_FOG_ROWS]> {
    let (w, h) = (image.width as usize, image.height as usize);
    let px = image.mips.first().filter(|p| image.format == TexFormat::Rgba8 && w > 1 && h > 1 && p.len() >= w * h * 4)?;
    let at = (x * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let (left, part) = ((at as usize).min(w - 2), at - (at as usize).min(w - 2) as f32);
    Some(std::array::from_fn(|k| {
        let row = (k * (h - 1) + (WATER_FOG_ROWS - 1) / 2) / (WATER_FOG_ROWS - 1);
        std::array::from_fn(|c| {
            let v = |x: usize| f32::from(px[(row * w + x) * 4 + c]) / 255.0;
            v(left) + (v(left + 1) - v(left)) * part
        })
    }))
}

/// Clear colour of the refraction target: the deepest row, alpha 0 (nothing drawn).
pub(super) fn clear(fog: Option<&[[f32; 4]; WATER_FOG_ROWS]>, format: wgpu::TextureFormat) -> wgpu::Color {
    let Some(d) = fog.map(|f| f[WATER_FOG_ROWS - 1]) else { return wgpu::Color::TRANSPARENT };
    let v = |c: f32| {
        let c = f64::from(c);
        if !linear_target(format) {
            c
        } else if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    wgpu::Color { r: v(d[0]), g: v(d[1]), b: v(d[2]), a: 0.0 }
}

/// Pixels of the refraction target that the picture below the water takes.
pub(super) fn size(target: (u32, u32)) -> [f32; 2] {
    [target.0.min(SIDE) as f32, target.1.min(SIDE) as f32]
}

impl SceneRenderer {
    /// TMVS brings its own view below the water (`PS_Underwater`).
    pub(super) fn under_water(&self, cam: &Camera) -> Option<Under> {
        self.env.water_fog?;
        if self.water.is_empty() || self.tmvs_chain().is_some() {
            return None;
        }
        let inv = (cam.proj * cam.view).inverse();
        let near = |x: f32, y: f32| inv * Vec4::new(x, y, 0.0, 1.0);
        let (mid, right, up) = (near(0.0, 0.0), near(1.0, 0.0), near(0.0, 1.0));
        let y = |p: Vec4| p.y / p.w;
        let reach = (y(right) - y(mid)).abs() + (y(up) - y(mid)).abs();
        // The near plane of the picture in a portal is the wall it hangs on, which stands between two cells.
        let ahead = self.nested.map_or(Vec3::ZERO, |n| n.plane.truncate().normalize_or_zero() * 0.5);
        let top = self.water.over(mid.truncate() / mid.w + ahead, reach)?;
        // Times w: across a slanting near plane the height itself is not linear.
        let height = |p: Vec4| (p.y - top * p.w) / mid.w;
        let plane = Vec3::new(height(mid), height(right) - height(mid), height(up) - height(mid));
        let reach = plane.y.abs() + plane.z.abs();
        (plane.x < reach).then_some(Under { plane, whole: plane.x + reach < 0.0 })
    }

    pub(super) fn sea_globals(&self) -> [f32; 4] {
        let part = match (&self.under, &self.reflection) {
            (Some(_), Some(r)) => {
                let s = size(r.size);
                [s[0] / r.size.0 as f32, s[1] / r.size.1 as f32]
            }
            _ => [1.0; 2],
        };
        [self.env.water_fog.map_or(0.0, |_| 1.0 / FOG_MAX_DEPTH), part[0], part[1], 0.0]
    }

    /// After everything else of the 3D image. Portals come after it: the original has none, and below it they would be gone.
    pub(super) fn encode_under_water(&self, pass: &mut wgpu::RenderPass<'_>, st: &mut FrameStats) {
        if self.under.is_none() || self.reflection.is_none() {
            return;
        }
        pass.set_pipeline(&self.pipes.under);
        pass.set_bind_group(0, &self.bind0, &[]);
        pass.set_bind_group(1, self.mat_bind(None), &[]);
        pass.draw(0..3, 0..1);
        st.draw_calls += 1;
        if let Some(p) = &self.portals {
            st.draw_calls += p.encode(pass, &self.bind0, false) + p.encode(pass, &self.bind0, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::{Instance, Material, Mesh, RenderLayer, Vertex};

    /// `SeaWaterFog` with the values of the original at noon, in both halves.
    struct Fog;
    const ROWS: [[u8; 4]; 9] = [
        [242, 249, 250, 4],
        [157, 219, 212, 23],
        [112, 179, 176, 51],
        [96, 157, 158, 83],
        [86, 140, 143, 119],
        [73, 117, 124, 156],
        [60, 84, 95, 190],
        [56, 71, 83, 222],
        [54, 68, 79, 253],
    ];
    impl TextureSource for Fog {
        fn load(&self, path: &str) -> Result<TextureImage, crate::texture::TextureError> {
            if !path.ends_with("SeaWaterFog.Texture.gbx") {
                return crate::texture::NoTextures.load(path);
            }
            let px = ROWS.iter().flat_map(|r| [*r, *r]).flatten().collect();
            Ok(TextureImage { width: 2, height: 9, format: TexFormat::Rgba8, mips: vec![px], cube: false })
        }
    }

    fn flat(y: f32, r: f32) -> Mesh {
        let v = |x: f32, z: f32| Vertex { position: [x, y, z], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] };
        Mesh { vertices: vec![v(-r, -r), v(-r, r), v(r, r), v(r, -r)], indices: vec![0, 1, 2, 0, 2, 3] }
    }

    /// Water at 5 m over a floor at 0 m.
    fn sea(water: bool) -> RenderScene {
        let part = |mesh: u32| Instance {
            mesh,
            material: mesh,
            transform: Mat4::IDENTITY.to_cols_array_2d(),
            layer: RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        };
        RenderScene {
            meshes: vec![flat(0.0, 200.0), flat(5.0, 200.0)],
            materials: vec![Material { source_path: "Wall".into(), ..Default::default() }, Material { source_path: r"Stadium\Media\Material\StadiumWater.Material.Gbx".into(), ..Default::default() }],
            instances: if water { vec![part(0), part(1)] } else { vec![part(0)] },
            ..Default::default()
        }
    }

    struct Bench {
        device: wgpu::Device,
        queue: wgpu::Queue,
        r: SceneRenderer,
    }

    impl Bench {
        fn new(water: bool) -> Option<Bench> {
            let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
            let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                required_features: crate::wanted_features(&adapter),
                required_limits: crate::wanted_limits(&adapter),
                ..Default::default()
            }))
            .ok()?;
            let mut r = SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, Settings::default(), Some(&adapter));
            r.resize(320, 200);
            r.set_mood(Some(&tmf_mood::MoodParams::defaults("Island", tmf_mood::Mood::Day)));
            r.load_scene(&sea(water), Arc::new(Fog));
            Some(Bench { device, queue, r })
        }

        fn picture(&mut self, at: Vec3, to: Vec3) -> Vec<u8> {
            let camera = Camera::look_at(at, to, 1.0, 1.6, 0.3, 5000.0);
            let t = self.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: 320, height: 200, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let mut enc = self.device.create_command_encoder(&Default::default());
            self.r.render(&mut enc, &t.create_view(&Default::default()), &camera, &[]);
            read_back(&self.device, &self.queue, enc, &t, wgpu::TextureFormat::Rgba8Unorm).unwrap()
        }
    }

    fn at(p: &[u8], x: usize, y: usize) -> [i32; 3] {
        [0, 1, 2].map(|c| i32::from(p[(y * 320 + x) * 4 + c]))
    }

    #[test]
    fn the_fog_goes_from_the_surface_down() {
        let image = Fog.load(r"Techno\Media\Texture\SeaWaterFog.Texture.gbx").unwrap();
        let f = column(&prepare(image, false, TextureQuality::Full).unwrap(), 0.65).unwrap();
        assert!((f[0][3] - 4.0 / 255.0).abs() < 1e-5 && (f[32][3] - 253.0 / 255.0).abs() < 1e-5);
        let c = clear(Some(&f), wgpu::TextureFormat::Rgba8Unorm);
        assert!((c.r * 255.0 - 54.0).abs() < 0.01 && (c.b * 255.0 - 79.0).abs() < 0.01 && c.a == 0.0);
        assert_eq!(clear(None, wgpu::TextureFormat::Rgba8Unorm), wgpu::Color::TRANSPARENT);
        assert_eq!((size((960, 540)), size((640, 360))), ([512.0, 512.0], [512.0, 360.0]));
    }

    /// Needs a GPU adapter, skips without one.
    #[test]
    fn below_the_water_the_picture_is_the_seas() {
        let Some(mut b) = Bench::new(true) else { return };
        // Level, 2 m below the surface: above the horizon the deep colour, no sky and no surface from below.
        let deep = b.picture(Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, 3.0, 10.0));
        assert!(b.r.under.is_some_and(|u| u.whole));
        println!("above the horizon {:?} and {:?}, floor {:?}", at(&deep, 160, 10), at(&deep, 20, 90), at(&deep, 160, 190));
        for (x, y) in [(160, 10), (20, 90), (300, 10)] {
            let c = at(&deep, x, y);
            assert!(c.iter().zip([54, 68, 79]).all(|(a, b)| (a - b).abs() <= 1), "{c:?}");
        }
        let floor = at(&deep, 160, 190);
        assert!(floor[0] > 60, "the floor near the camera shows: {floor:?}");
        // The near plane decides: just above the water nothing of it, across the surface the lower part.
        let dry = b.picture(Vec3::new(0.0, 5.5, 0.0), Vec3::new(0.0, 5.5, 10.0));
        assert!(b.r.under.is_none());
        assert_ne!(at(&dry, 160, 10), at(&deep, 160, 10));
        let half = b.picture(Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, 5.0, 10.0));
        assert!(b.r.under.is_some_and(|u| !u.whole));
        let sky = at(&half, 160, 10);
        assert!(sky.iter().zip(at(&dry, 160, 10)).all(|(a, b)| (a - b).abs() <= 3), "{sky:?}");
        assert_ne!(at(&half, 160, 190), at(&dry, 160, 190));
    }

    /// Without water in the scene nothing changes, wherever the camera is. Needs a GPU adapter, skips without one.
    #[test]
    fn without_water_nothing_is_under_it() {
        let Some(mut b) = Bench::new(false) else { return };
        b.picture(Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, 3.0, 10.0));
        assert!(b.r.under.is_none() && b.r.reflection.is_none());
    }
}
