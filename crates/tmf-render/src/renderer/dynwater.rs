//! Water among the map parts of the editor ([`ShadowRoles::map`]). The track of a race is static, so the water level, the
//! mirror and the pool floor's picture came from the static scene alone: painted water had none of the three.

use std::collections::HashSet;

use super::*;

#[derive(Default)]
pub(super) struct DynWater {
    /// Heights of the static scene's water ([`water_heights`]).
    pub scene: HashMap<i32, u32>,
    /// The map parts `on` and the water level belong to; 0 after a scene load.
    pub key: u64,
    pub on: bool,
    /// One of them reads the refraction target.
    pub refracts: bool,
}

impl SceneRenderer {
    /// Before the targets are chosen: the water level of static scene and map parts together.
    pub(super) fn sync_dyn_water(&mut self, dynamic: &[DynamicObject]) {
        if self.nested.is_some() {
            return;
        }
        let roles = self.shadow_roles.clone();
        let key = ShadowRoles::map_key(roles.as_ref(), dynamic);
        if key == self.dyn_water.key {
            return;
        }
        self.dyn_water.key = key;
        let mut heights = self.dyn_water.scene.clone();
        let (mut on, mut refracts) = (false, false);
        for (_, o) in dynamic.iter().enumerate().filter(|&(i, _)| ShadowRoles::role(roles.as_ref(), i) == ROLE_MAP) {
            let Some(dm) = self.dyn_meshes.get(o.mesh.0 as usize) else { continue };
            if self.dyn_materials[dm.material as usize].class != MaterialClass::Water {
                continue;
            }
            on = true;
            refracts |= self.materials.get(self.scene_material_count + dm.material as usize).is_none_or(|m| m.flags & NO_REFRACTION == 0);
            let r = dm.range;
            let used: HashSet<u32> = self.dyn_idx[r.first_index as usize..(r.first_index + r.index_count) as usize].iter().copied().collect();
            for i in used {
                let v = &self.dyn_verts[(r.base_vertex + i as i32) as usize];
                add_height(&mut heights, o.transform.transform_point3(Vec3::from_array(v.pos)).y);
            }
        }
        if !on && !self.dyn_water.on {
            return;
        }
        (self.dyn_water.on, self.dyn_water.refracts) = (on, refracts);
        self.water_level = common_height(&heights);
    }

    /// The map parts of one `WATER_LISTS` entry, after its static groups.
    pub(super) fn encode_dyn_water_list(&self, pass: &mut wgpu::RenderPass<'_>, bind0: &wgpu::BindGroup, k: usize, pipe: &wgpu::RenderPipeline, st: &mut FrameStats) {
        let want = WATER_LISTS[k].0;
        if !self.dyn_water.on || want == MaterialClass::Sky {
            return;
        }
        let mut set = false;
        for (d, &(mesh, first, class, glass, _)) in self.dyn_draws.iter().enumerate() {
            if class != want || glass {
                continue;
            }
            let end = self.dyn_draws.get(d + 1).map_or(self.dyn_scratch.len() as u32, |n| n.1);
            let dm = &self.dyn_meshes[mesh as usize];
            let r = dm.range;
            let mut from = first;
            while from < end {
                if self.dyn_roles[from as usize] != ROLE_MAP {
                    from += 1;
                    continue;
                }
                let to = (from..end).find(|&i| self.dyn_roles[i as usize] != ROLE_MAP).unwrap_or(end);
                if !set {
                    pass.set_pipeline(pipe);
                    pass.set_bind_group(0, bind0, &[]);
                    pass.set_vertex_buffer(0, self.dyn_vbuf.slice(..));
                    pass.set_vertex_buffer(1, self.dyn_inst_buf.slice(..));
                    pass.set_vertex_buffer(2, self.dyn_mask_buf.slice(..));
                    pass.set_index_buffer(self.dyn_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    set = true;
                }
                pass.set_bind_group(1, self.mat_bind(Some((self.scene_material_count + dm.material as usize) as u32)), &[]);
                pass.draw_indexed(r.first_index..r.first_index + r.index_count, r.base_vertex, from..to);
                st.draw_calls += 1;
                st.triangles += u64::from(to - from) * u64::from(r.index_count / 3);
                from = to;
            }
        }
    }

    /// Cars, opponents and moving parts that reach below the water level, into the refraction target: the water surface
    /// is opaque, so what is missing here is invisible from above.
    pub(super) fn encode_dyn_refraction(&self, pass: &mut wgpu::RenderPass<'_>, bind0: &wgpu::BindGroup, st: &mut FrameStats) {
        let Some(level) = self.water_level else { return };
        let mut set = false;
        for blended in [false, true] {
            for (d, &(mesh, first, class, glass, _)) in self.dyn_draws.iter().enumerate() {
                let pipe = match class {
                    MaterialClass::Opaque | MaterialClass::Underwater | MaterialClass::AlphaTest if !blended => 0,
                    MaterialClass::AlphaBlend if blended => 1 + usize::from(glass),
                    _ => continue,
                };
                let end = self.dyn_draws.get(d + 1).map_or(self.dyn_scratch.len() as u32, |n| n.1);
                let dm = &self.dyn_meshes[mesh as usize];
                let r = dm.range;
                for i in first..end {
                    let t = &self.dyn_scratch[i as usize].rows;
                    let up = Vec4::from_array(t[1]);
                    let scale = [0, 1, 2].map(|c| Vec3::new(t[0][c], t[1][c], t[2][c]).length()).into_iter().fold(0.0, f32::max);
                    if self.dyn_roles[i as usize] == ROLE_MAP || up.dot(r.center.extend(1.0)) - r.radius * scale >= level {
                        continue;
                    }
                    if !set {
                        pass.set_bind_group(0, bind0, &[]);
                        pass.set_vertex_buffer(0, self.dyn_vbuf.slice(..));
                        pass.set_vertex_buffer(1, self.dyn_inst_buf.slice(..));
                        pass.set_vertex_buffer(2, self.dyn_mask_buf.slice(..));
                        pass.set_index_buffer(self.dyn_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                        set = true;
                    }
                    pass.set_pipeline(&self.pipes.refract_moving[pipe]);
                    pass.set_bind_group(1, self.mat_bind(Some((self.scene_material_count + dm.material as usize) as u32)), &[]);
                    pass.draw_indexed(r.first_index..r.first_index + r.index_count, r.base_vertex, i..i + 1);
                    st.draw_calls += 1;
                    st.triangles += u64::from(r.index_count / 3);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::{Material, Mesh, Vertex};

    fn quad(corners: [[f32; 3]; 4], normal: [f32; 3]) -> Mesh {
        let v = |position| Vertex { position, normal, color: [1.0; 4], uv0: [0.0; 2] };
        Mesh { vertices: corners.map(v).to_vec(), indices: vec![0, 1, 2, 0, 2, 3] }
    }

    fn flat(y: f32, r: f32) -> Mesh {
        quad([[-r, y, -r], [-r, y, r], [r, y, r], [r, y, -r]], [0.0, 1.0, 0.0])
    }

    /// Floor, a wall that stands out of the water, water.
    fn pool() -> [(Mesh, u32); 3] {
        [(flat(0.0, 20.0), 0), (quad([[-20.0, 0.0, 20.0], [-20.0, 15.0, 20.0], [20.0, 15.0, 20.0], [20.0, 0.0, 20.0]], [0.0, 0.0, -1.0]), 0), (flat(5.0, 20.0), 1)]
    }

    fn scene(parts: &[(Mesh, u32)]) -> RenderScene {
        RenderScene {
            meshes: parts.iter().map(|p| p.0.clone()).collect(),
            materials: vec![Material { source_path: "Wall".into(), ..Default::default() }, Material { source_path: "Pool".into(), water: true, ..Default::default() }],
            instances: (0..parts.len() as u32)
                .map(|i| tmf_scene::Instance {
                    mesh: i,
                    material: parts[i as usize].1,
                    transform: Mat4::IDENTITY.to_cols_array_2d(),
                    layer: tmf_scene::RenderLayer::World,
                    visible: true,
                    lod_level: 0,
                    lod_far_distance: 0.0,
                })
                .collect(),
            ..Default::default()
        }
    }

    /// A pool painted in the editor and the same pool in a loaded track: same water level, same targets, same picture.
    /// Needs a GPU adapter, skips without one.
    #[test]
    fn painted_water_looks_like_loaded_water() {
        const SIZE: (u32, u32) = (320, 200);
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: crate::wanted_features(&adapter),
            required_limits: crate::wanted_limits(&adapter),
            ..Default::default()
        })) else {
            return;
        };
        let far = (quad([[900.0, 0.0, 900.0]; 4], [0.0, 1.0, 0.0]), 0);
        let camera = Camera::look_at(Vec3::new(0.0, 18.0, -45.0), Vec3::new(0.0, 4.0, 5.0), 1.0, 1.6, 0.3, 5000.0);
        let draw = |painted: bool| {
            let mut r = SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, Settings::default(), Some(&adapter));
            r.resize(SIZE.0, SIZE.1);
            let mut parts = vec![far.clone()];
            if !painted {
                parts.extend(pool());
            }
            r.load_scene(&scene(&parts), Arc::new(crate::texture::NoTextures));
            let mut objects = Vec::new();
            if painted {
                for (mesh, mat) in pool() {
                    let class = if mat == 1 { MaterialClass::Water } else { MaterialClass::Opaque };
                    let id = r.add_dynamic_mesh(&mesh, DynamicMaterial { class, color: [1.0; 4], texture: None });
                    assert!(r.use_scene_material(id, mat));
                    // The host gives the colour (the editor's `dynamic_material`).
                    let table = r.scene_material_count + r.dyn_meshes[id.0 as usize].material as usize;
                    r.materials[table].color = r.materials[mat as usize].color;
                    r.dyn_dirty = true;
                    objects.push(DynamicObject { mesh: id, transform: Mat4::IDENTITY, tint: [1.0; 4] });
                }
                r.set_shadow_roles(Some(ShadowRoles { cars: 0..0, map: 0..objects.len() }));
            }
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: SIZE.0, height: SIZE.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let frame = |r: &mut SceneRenderer, objects: &[DynamicObject]| {
                let mut enc = device.create_command_encoder(&Default::default());
                r.render(&mut enc, &t.create_view(&Default::default()), &camera, objects);
                (enc, r.stats.triangles)
            };
            let (enc, _) = frame(&mut r, &objects);
            queue.submit([enc.finish()]);
            let (mut enc, triangles) = frame(&mut r, &objects);
            let targets = r.reflection.as_ref().map(|r| r.size);
            if painted {
                // Taken away again: as before.
                queue.submit([enc.finish()]);
                r.set_shadow_roles(Some(ShadowRoles::default()));
                queue.submit([frame(&mut r, &[]).0.finish()]);
                assert!(r.water_level.is_none() && r.reflection.is_none() && !r.dyn_water.on);
                r.set_shadow_roles(Some(ShadowRoles { cars: 0..0, map: 0..objects.len() }));
                enc = frame(&mut r, &objects).0;
            }
            (r.water_level, targets, triangles, read_back(&device, &queue, enc, &t, wgpu::TextureFormat::Rgba8Unorm).unwrap())
        };
        let (loaded, painted) = (draw(false), draw(true));
        assert_eq!(loaded.0, Some(5.0));
        assert_eq!((loaded.0, loaded.1), (painted.0, painted.1));
        let off = loaded.3.iter().zip(&painted.3).filter(|(a, b)| a.abs_diff(**b) > 2).count();
        println!("{} and {} triangles, {off} of {} values differ", loaded.2, painted.2, loaded.3.len());
        // `encode_dynamic` counts no triangles: the pool's six of the main pass are missing, mirror and floor are the same.
        assert_eq!(loaded.2, painted.2 + 6);
        assert!(off * 200 < loaded.3.len(), "{off}");
    }

    fn picture(device: &wgpu::Device, queue: &wgpu::Queue, r: &mut SceneRenderer, camera: &Camera, objects: &[DynamicObject]) -> Vec<u8> {
        let t = device.create_texture(&wgpu::TextureDescriptor {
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
        let mut enc = device.create_command_encoder(&Default::default());
        r.render(&mut enc, &t.create_view(&Default::default()), camera, objects);
        read_back(device, queue, enc, &t, wgpu::TextureFormat::Rgba8Unorm).unwrap()
    }

    /// A car, a blended opponent and a moving part below the water show through the surface; above it they change
    /// nothing in the refraction. Needs a GPU adapter, skips without one.
    #[test]
    fn what_moves_shows_through_the_water() {
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: crate::wanted_features(&adapter),
            required_limits: crate::wanted_limits(&adapter),
            ..Default::default()
        })) else {
            return;
        };
        let mut r = SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, Settings::default(), Some(&adapter));
        r.resize(320, 200);
        r.load_scene(&scene(&pool()), Arc::new(crate::texture::NoTextures));
        // Straight down: nothing but water in the middle of the picture.
        let camera = Camera::look_at(Vec3::new(0.0, 30.0, -1.0), Vec3::new(0.0, 0.0, 0.0), 0.8, 1.6, 0.3, 5000.0);
        let id = r.add_dynamic_mesh(&flat(0.0, 4.0), DynamicMaterial { class: MaterialClass::Opaque, color: [1.0, 0.0, 0.0, 1.0], texture: None });
        let at = |y: f32, alpha: f32| [DynamicObject { mesh: id, transform: Mat4::from_translation(Vec3::new(0.0, y, 0.0)), tint: [1.0, 1.0, 1.0, alpha] }];
        let middle = (100 * 320 + 160) * 4;
        picture(&device, &queue, &mut r, &camera, &[]);
        let empty = picture(&device, &queue, &mut r, &camera, &[]);
        let red = |p: &[u8]| i32::from(p[middle]) - i32::from(p[middle + 1]);
        for (name, roles) in [("car", ShadowRoles { cars: 0..1, map: 0..0 }), ("moving part", ShadowRoles::default())] {
            r.set_shadow_roles(Some(roles));
            let solid = picture(&device, &queue, &mut r, &camera, &at(2.0, 1.0));
            let ghost = picture(&device, &queue, &mut r, &camera, &at(2.0, 0.5));
            println!("{name}: red over green {} without, {} solid, {} blended", red(&empty), red(&solid), red(&ghost));
            assert!(red(&solid) > red(&empty) + 30, "{name}");
            assert!(red(&ghost) > red(&empty) + 10 && red(&ghost) < red(&solid), "{name}");
            // Above the level it is no part of what lies below: the water beside it stays as it was.
            let above = picture(&device, &queue, &mut r, &camera, &at(9.0, 1.0));
            let corner = (4 * 320 + 4) * 4;
            assert_eq!(above[corner..corner + 3], empty[corner..corner + 3], "{name}");
        }
    }
}
