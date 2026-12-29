//! What the editor does for the openings (`cutting.rs`): clicks, the preview and the block of the track that gives way.

use std::sync::Arc;

use glam::Vec3;
use tmf_editor::catalog::WaypointType;
use tmf_place::Text;
use tmf_render::DynamicObject;
use tmf_track3d::pieces::{GameBlock, Ground, Piece, Pose, Shape};

use crate::cutting::{Cutting, NOT_THIS, Source, Work};
use crate::pieces::OwnBlocks;
use crate::{App, blockmesh};

impl Work {
    /// The edges of the opening in the world.
    pub(crate) fn lines(&self) -> Vec<(Vec3, Vec3)> {
        let Some(o) = self.opening() else { return Vec::new() };
        let m = self.piece.pose.matrix();
        let ends = o.ends().map(|e| e.into_iter().map(|p| m.transform_point3(p)).collect::<Vec<_>>());
        let n = ends[0].len();
        let around = ends.iter().flat_map(|e| (0..n).map(|i| (e[i], e[(i + 1) % n])));
        // Of a bow four lines along it are enough.
        around.chain((0..n).step_by((n / 4).max(1)).map(|i| (ends[0][i], ends[1][i]))).collect()
    }
}

impl OwnBlocks {
    /// The gates in the openings, without those of the piece that is being cut.
    pub(crate) fn doors(&self) -> Vec<tmf_modes::objects::Object> {
        let mut p = self.pieces.clone();
        let away = self.previewed();
        let mut n = 0..;
        p.list.retain(|_| n.next().is_none_or(|n| !away.contains(&n)));
        tmf_track3d::pieces::doors::gates(&p)
    }

    /// The gates of the preview.
    pub(crate) fn coming_doors(&self) -> Vec<tmf_modes::objects::Object> {
        if let Some(d) = self.tunnel().and_then(|t| t.made.as_ref()) {
            return d.new.iter().filter_map(|(s, pose)| Some((s.file.bore()?, pose))).flat_map(|(b, pose)| tmf_track3d::pieces::doors::tunnel_gates(&b, pose)).collect();
        }
        self.work().and_then(Work::door).into_iter().collect()
    }

    /// The pieces that give way to the preview.
    pub(crate) fn previewed(&self) -> Vec<usize> {
        if let Some(d) = self.tunnel().and_then(|t| t.made.as_ref()) {
            return d.gone.clone();
        }
        let one = self.work().filter(|w| w.shown().is_some()).and_then(|w| if let Source::Piece(i) = w.source { Some(i) } else { None });
        one.into_iter().collect()
    }

    /// The preview: shapes and where they stand.
    fn previews(&self) -> Vec<(Arc<Shape>, Pose)> {
        if let Some(d) = self.tunnel().and_then(|t| t.made.as_ref()) {
            return d.new.clone();
        }
        self.work().and_then(|w| Some((w.shown()?.clone(), w.piece.pose))).into_iter().collect()
    }
}

impl App {
    /// Before the interface of the frame, after the pointer was looked at.
    pub(crate) fn cut_frame(&mut self) {
        self.tunnel_frame();
        let Some(o) = self.pieces.as_mut() else { return };
        let gone = o.work().is_some_and(|w| match &w.source {
            Source::Piece(i) => o.pieces.list.get(*i) != Some(&w.piece),
            Source::Track(i, b) => self.state.map.blocks().get(*i) != Some(b),
        });
        if gone {
            o.cut_escape();
        }
        if o.work().is_some_and(|w| w.moving) {
            let on = o.hit.map(|h| (h.point, h.normal));
            o.cut_point(on);
        }
        o.cut_poll();
        let one = o.work().filter(|w| w.shown().is_some()).and_then(|w| if let Source::Track(i, _) = w.source { Some(i) } else { None });
        self.state.hidden = o.tunnel().and_then(|t| t.made.as_ref()).map_or(one.into_iter().collect(), |d| d.track.clone());
    }

    pub(crate) fn cut_leave(&mut self) {
        if let Some(o) = self.pieces.as_mut() {
            o.cut_escape();
        }
        self.state.hidden.clear();
    }

    /// The left button over the picture; `true`: it was for the tool.
    pub(crate) fn cut_click(&mut self, down: bool) -> bool {
        if self.pieces.as_ref().is_some_and(|o| o.tunnel().is_some()) {
            return self.tunnel_click(down);
        }
        let ray = self.pieces_ray();
        let Some(o) = self.pieces.as_mut() else { return false };
        if let Some(w) = o.work_mut() {
            w.moving = down;
        } else if !o.choosing() || !down {
            return false;
        }
        if down && let Some(p) = &self.placing {
            o.point(ray, &p.placer.world);
        }
        if !o.choosing() {
            return true;
        }
        match (o.over, o.hit) {
            (Some(i), Some(h)) => {
                let Some(p) = o.pieces.list.get(i) else { return true };
                let back = p.pose.rotation.inverse();
                let at = (back * (h.point - p.pose.position) / p.pose.scale, back * h.normal);
                o.cut_piece(i, at.0, at.1);
            }
            (None, Some(h)) => self.cut_block(h.point, h.normal),
            _ => {}
        }
        true
    }

    /// Opens the tool on the block of the track that has a face there.
    pub(crate) fn cut_block(&mut self, point: Vec3, normal: Vec3) {
        let st = &self.state;
        let inside = point - normal * 0.3;
        let size = Vec3::new(st.map.grid.square_size, st.map.grid.square_height, st.map.grid.square_size);
        let cell = (inside / size).floor().as_ivec3().to_array();
        let found = st.block_at(cell).map(|i| (i, st.map.blocks()[i].clone()));
        let usable = |b: &tmf_editor::challenge::Block| st.cat.get(&b.name).is_some_and(|i| i.waypoint == WaypointType::None && !i.is_terrain() && !i.is_clip()) && !b.is_free();
        let Some(o) = self.pieces.as_mut() else { return };
        let Some((i, b)) = found.filter(|(_, b)| usable(b)) else {
            o.notice = Some(Text::new(NOT_THIS));
            return;
        };
        let Some(to) = blockmesh::block_transform(&st.cat, &b, &st.map.grid) else { return };
        let block = GameBlock { environment: self.env.clone(), name: b.name.clone(), variant: b.variant(), ground: b.is_ground() };
        // Only the shape knows how the block lies in its cells.
        let shape = match tmf_track3d::pieces::build::shape(&std::sync::Arc::new(tmf_track3d::pieces::ModelFile::of_block(&block))) {
            Ok(s) => s,
            Err(why) => {
                o.notice = Some(crate::pieces::told(&why));
                return;
            }
        };
        let (_, rotation, corner) = to.to_scale_rotation_translation();
        let pose = Pose { position: corner - rotation * shape.corner().unwrap_or_default(), rotation, scale: 1.0 };
        let back = rotation.inverse();
        let first = (back * (point - pose.position), back * normal);
        o.cut_open(Source::Track(i, b), Piece { model: 0, pose, ground: Ground::Named }, block, Vec::new(), first);
    }

    /// Cuts what is shown. A block of the track goes and the free one comes: one step for the player.
    pub(crate) fn cut_finish(&mut self) {
        if self.pieces.as_ref().is_some_and(|o| o.tunnel().is_some()) {
            return self.tunnel_finish();
        }
        self.note_steps();
        let Some(o) = self.pieces.as_mut() else { return };
        let Some(source) = o.cut_done() else { return };
        self.state.hidden.clear();
        if let Source::Track(i, b) = source
            && self.state.map.blocks().get(i) == Some(&b)
        {
            self.state.checkpoint();
            self.state.map.remove(i);
            self.state.changed();
            self.note_steps();
            self.order.join();
        }
    }

    /// The blocks with the opening, in meshes that are used again for every new shape.
    pub(crate) fn show_cut(&mut self) {
        let Some(src) = self.textures.get() else { return };
        let (Some(o), Some(g)) = (&self.pieces, self.gfx.as_mut()) else { return };
        let all = o.previews();
        if all.is_empty() {
            return;
        }
        let s = &mut self.pieces_shown;
        let ids: Vec<u128> = all.iter().map(|(shape, _)| shape.file.id).collect();
        let new = s.changed != ids;
        s.changed = ids;
        let mut free: Vec<_> = s.changing.clone();
        for (shape, pose) in &all {
            for i in &shape.visual.instances {
                let (Some(material), Some(mesh)) = (shape.visual.materials.get(i.material as usize), shape.visual.meshes.get(i.mesh as usize)) else { continue };
                let id = match free.iter().position(|f| f.0 == material.source_path) {
                    Some(n) => {
                        let id = free.remove(n).1;
                        if new {
                            g.scene.replace_dynamic_mesh(id, mesh);
                        }
                        id
                    }
                    None => {
                        let Some(id) = self.view.add_piece_mesh(&mut g.scene, src.as_ref(), mesh, material) else { continue };
                        s.changing.push((material.source_path.clone(), id));
                        id
                    }
                };
                s.ghost.push(DynamicObject { mesh: id, transform: pose.matrix(), tint: [1.0; 4] });
            }
        }
    }

    /// For the script commands.
    pub(crate) fn cut_wait(&mut self, longest: std::time::Duration) -> Result<(), String> {
        let end = std::time::Instant::now() + longest;
        while std::time::Instant::now() < end {
            self.cut_frame();
            let Some(o) = &self.pieces else { break };
            match &o.cutting {
                Cutting::Open(w) if w.ready() => return Ok(()),
                Cutting::Open(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                _ => break,
            }
        }
        Err(format!("no preview: {:?}", self.pieces.as_ref().map(|o| &o.notice)))
    }
}
