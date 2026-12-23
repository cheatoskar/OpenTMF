//! Models of the end pieces that close open block sides ([`tmf_editor::clips`]), read from the clip blocks' own solids.
//!
//! The solid's frame is the clip cell with the open block at +Z; `ClipSideTransform` of ForeverValidator turns it to
//! the other sides, as a block's direction does.

use std::collections::HashMap;

use glam::{Mat4, Vec3};
use tmf_editor::BlockCatalog;
use tmf_editor::catalog::Grid;
use tmf_editor::challenge::Dir;
use tmf_editor::clips::ClipCell;
use tmf_gbx::archive::{Archive, NodeDump, NodeRef, Value, read_archive};
use tmf_pak::PackSet;

use crate::blockmesh::dir_transform;
use crate::pylon::{Part, load_solid};

#[derive(Default)]
pub struct Kit {
    /// By clip block and whether it stands on the ground.
    models: HashMap<(String, bool), Vec<Part>>,
}

impl Kit {
    pub fn load(set: &PackSet, cat: &BlockCatalog) -> Kit {
        let mut models = HashMap::new();
        for info in cat.blocks.values().filter(|i| i.is_clip()) {
            for (ground, n) in [(true, info.ground_variants), (false, info.air_variants)] {
                if n > 0
                    && let Some(parts) = solid_of(set, &info.pack_path, ground).and_then(|p| load_solid(set, &p))
                {
                    models.insert((info.name.clone(), ground), parts);
                }
            }
        }
        Kit { models }
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    #[cfg(test)]
    pub fn has(&self, clip: &str, ground: bool) -> bool {
        self.models.get(&(clip.to_string(), ground)).is_some_and(|p| !p.is_empty())
    }

    pub fn parts(&self) -> impl Iterator<Item = &Part> {
        self.models.values().flatten()
    }

    /// The parts of a clip cell with their places in the world.
    pub fn place<'a>(&'a self, c: &'a ClipCell, grid: &Grid) -> impl Iterator<Item = (&'a Part, Mat4)> {
        let [x, y, z] = c.cell.map(|v| v as f32);
        let at = Mat4::from_translation(Vec3::new(x * grid.square_size, y * grid.square_height, z * grid.square_size));
        let turned: [Mat4; 4] = std::array::from_fn(|s| at * dir_transform([1, 1, 1], Dir::from_u8(s as u8), grid));
        c.sides.iter().enumerate().flat_map(move |(s, clip)| {
            let parts = clip.as_ref().and_then(|n| self.models.get(&(n.clone(), c.ground)));
            parts.into_iter().flatten().map(move |p| (p, turned[s] * p.local))
        })
    }
}

fn node<'a>(a: &'a Archive, v: Option<&'a Value>) -> Option<&'a NodeDump> {
    a.nodes.get(&v?.as_node()?.index()?)
}

/// Pack path of the solid in the first mobil of a block info's ground or air list.
fn solid_of(set: &PackSet, info: &str, ground: bool) -> Option<String> {
    let path = info.split_once(':').map_or(info, |p| p.1);
    let a = read_archive(set.open_stream_ref(set.resolve(info)?).ok()?);
    let root = a.root()?;
    let list = root.field(if ground { "ground_mobils" } else { "air_mobils" })?.as_list()?;
    let mobils = list.first()?.as_struct()?.iter().find(|f| f.name == "mobils")?.value.as_list()?;
    match mobils.first()?.as_node()? {
        NodeRef::External(i) => {
            let file = path_of(&a, path, i)?;
            let m = read_archive(set.open_stream_ref(set.resolve(&file)?).ok()?);
            // A few mobil files stop parsing before their item; they name one solid.
            mobil_solid(&m, &file, m.root()?).or_else(|| {
                let mut solids = m.refs.refs.iter().filter_map(|r| path_of(&m, &file, r.node_index)).filter(|p| p.to_ascii_lowercase().ends_with(".solid.gbx"));
                solids.next().filter(|_| solids.next().is_none())
            })
        }
        r => mobil_solid(&a, path, a.nodes.get(&r.index()?)?),
    }
}

fn mobil_solid(a: &Archive, path: &str, mobil: &NodeDump) -> Option<String> {
    let v = node(a, mobil.field("item"))?.field("solid")?;
    if let Some(NodeRef::External(i)) = v.as_node() {
        return path_of(a, path, i);
    }
    path_of(a, path, node(a, Some(v))?.field("model_file")?.as_u32()?)
}

/// Files with hashed names do not know their folder: their references start at the pack's root folder.
fn path_of(a: &Archive, path: &str, i: u32) -> Option<String> {
    a.ref_path(path, i).or_else(|| Some(format!("{}\\{}", path.split('\\').next()?.rsplit(':').next()?, a.external_path(i)?)))
}
