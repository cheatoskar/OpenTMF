//! Which render instances show which block skin (pictures and videos alike).
//!
//! The render scene from ForeverValidator knows the block name of each instance but not the placed block.
//! A block's footprint grows from its grid position into +x/+y/+z for every direction (the position is the
//! minimum corner), so an instance belongs to the block of the same name whose corner lies at or below the
//! instance's centre and is nearest to it. Measured on C12-Obstacle: the screens of `StadiumPlatformWallPub2`
//! at (13, 7, 11) East have their centre at (446.7, 64.0, 368.0) = cell (13.96, 8, 11.5).

use std::collections::HashMap;
use std::path::PathBuf;

use tmf_scene::{InstanceSkin, RenderScene};

/// File behind a skin path.
#[derive(Clone, Debug)]
pub enum SkinFile {
    /// Bink video on disk.
    Video(PathBuf),
    /// Image file bytes (DDS, TGA, PNG, JPG): a loose file or the only image of a skin `.zip`.
    Picture(Vec<u8>),
}

#[derive(Clone, Debug, Default)]
pub struct MapSkins {
    /// Instances that show a skin whose file was found.
    pub instances: Vec<InstanceSkin>,
    /// By skin path as the map stores it.
    pub files: HashMap<String, SkinFile>,
    /// Skin paths without a usable file, with the reason.
    pub missing: Vec<(String, String)>,
}

/// One block of the map (every block of a skinned name, skinned or not).
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedBlock {
    pub name: String,
    /// Grid position as stored in the map (minimum corner).
    pub pos: [u8; 3],
    /// Skin path as the map stores it, `None` for blocks without a picture.
    pub skin: Option<String>,
    /// Where the author published the skin file; empty when the map names no address.
    pub url: String,
}

/// Instance `instance` shows the skin of `blocks[block]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    pub instance: u32,
    pub block: usize,
}

/// How far (in cells) a centre may lie below a block's corner and still count as inside (geometry that
/// hangs over the cell edge).
const SLACK: f32 = 0.25;

/// Grid cell (x, y, z) in metres per environment collection, measured from ForeverValidator instance
/// translations against map block positions in the stock campaigns. Rally is 8 m high, not 16.
pub fn cell_size(environment: &str) -> Option<[f32; 3]> {
    Some(match environment {
        "Stadium" | "Bay" | "Rally" => [32.0, 8.0, 32.0],
        "Island" => [64.0, 8.0, 64.0],
        "Coast" => [16.0, 4.0, 16.0],
        "Alpine" | "Snow" | "Speed" | "Desert" => [32.0, 16.0, 32.0],
        _ => return None,
    })
}

/// World-space AABB centre of every instance (mesh bounds through the instance transform).
pub fn instance_centers(scene: &RenderScene) -> Vec<[f32; 3]> {
    let bounds: Vec<Option<([f32; 3], [f32; 3])>> = scene
        .meshes
        .iter()
        .map(|m| {
            let mut it = m.vertices.iter().map(|v| v.position);
            let first = it.next()?;
            Some(it.fold((first, first), |(lo, hi), p| {
                (
                    std::array::from_fn(|k| lo[k].min(p[k])),
                    std::array::from_fn(|k| hi[k].max(p[k])),
                )
            }))
        })
        .collect();
    scene
        .instances
        .iter()
        .map(|inst| {
            let Some(Some((lo, hi))) = bounds.get(inst.mesh as usize) else {
                return [
                    inst.transform[3][0],
                    inst.transform[3][1],
                    inst.transform[3][2],
                ];
            };
            let c: [f32; 3] = std::array::from_fn(|k| (lo[k] + hi[k]) * 0.5);
            let m = &inst.transform;
            std::array::from_fn(|r| m[0][r] * c[0] + m[1][r] * c[1] + m[2][r] * c[2] + m[3][r])
        })
        .collect()
}

/// Instances that show a skin. `names[i]` is the block name of instance `i` ("" if not from a block),
/// `centers[i]` its world centre; `cell` the grid cell size (x, y, z) in metres (Stadium 32, 8, 32).
pub fn bind_skins(
    names: &[String],
    centers: &[[f32; 3]],
    blocks: &[PlacedBlock],
    cell: [f32; 3],
) -> Vec<Bound> {
    let skinned: std::collections::HashSet<&str> = blocks
        .iter()
        .filter(|b| b.skin.is_some())
        .map(|b| b.name.as_str())
        .collect();
    let mut out = Vec::new();
    for (i, (name, c)) in names.iter().zip(centers).enumerate() {
        if !skinned.contains(name.as_str()) {
            continue;
        }
        let g: [f32; 3] = std::array::from_fn(|k| c[k] / cell[k]);
        let best = blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| b.name == *name)
            .filter_map(|(bi, b)| {
                let d: [f32; 3] = std::array::from_fn(|k| g[k] - f32::from(b.pos[k]));
                d.iter()
                    .all(|&v| v >= -SLACK)
                    .then(|| (bi, d.iter().map(|v| v * v).sum::<f32>()))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((bi, _)) = best
            && blocks[bi].skin.is_some()
        {
            out.push(Bound {
                instance: i as u32,
                block: bi,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str, pos: [u8; 3], skin: Option<&str>) -> PlacedBlock {
        PlacedBlock {
            name: name.into(),
            pos,
            skin: skin.map(Into::into),
            url: String::new(),
        }
    }

    /// Screen instances and blocks of C12-Obstacle (scene-dump of the stock map, world AABB centres).
    #[test]
    fn c12_screens_find_their_blocks() {
        let pub2 = "StadiumPlatformWallPub2";
        let blocks = vec![
            block(
                pub2,
                [13, 7, 11],
                Some("Skins\\Any\\Advertisement\\SignUp.bik"),
            ),
            block(
                pub2,
                [13, 7, 13],
                Some("Skins\\Any\\Advertisement\\SignDown.bik"),
            ),
            block(
                pub2,
                [6, 7, 14],
                Some("Skins\\Any\\Advertisement\\SignDown.bik"),
            ),
            block(
                pub2,
                [6, 7, 12],
                Some("Skins\\Any\\Advertisement\\SignUp.bik"),
            ),
            block(pub2, [13, 7, 20], None),
            block("StadiumRoadMain", [13, 7, 11], None),
        ];
        let names = vec![
            pub2.to_string(),
            pub2.to_string(),
            pub2.to_string(),
            "StadiumRoadMain".into(),
            pub2.to_string(),
            String::new(),
        ];
        let centers = vec![
            [446.655, 64.0, 368.0],
            [446.655, 64.0, 432.0],
            [193.345, 64.0, 464.0],
            [430.0, 57.0, 360.0],
            [446.655, 64.0, 656.0],
            [446.0, 64.0, 368.0],
        ];
        let b = bind_skins(&names, &centers, &blocks, [32.0, 8.0, 32.0]);
        assert_eq!(
            b,
            vec![
                Bound {
                    instance: 0,
                    block: 0
                },
                Bound {
                    instance: 1,
                    block: 1
                },
                Bound {
                    instance: 2,
                    block: 2
                }
            ]
        );
    }

    #[test]
    fn centre_through_transform() {
        use tmf_scene::{Instance, Mesh, RenderLayer, Vertex};
        let v = |p: [f32; 3]| Vertex {
            position: p,
            ..Default::default()
        };
        let scene = RenderScene {
            meshes: vec![Mesh {
                vertices: vec![v([0.0, 0.0, 0.0]), v([2.0, 4.0, 6.0])],
                indices: vec![],
            }],
            instances: vec![Instance {
                mesh: 0,
                material: 0,
                transform: [
                    [0.0, 0.0, -1.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0, 0.0],
                    [100.0, 10.0, 50.0, 1.0],
                ],
                layer: RenderLayer::World,
                visible: true,
                lod_level: 0,
                lod_far_distance: 0.0,
            }],
            ..Default::default()
        };
        assert_eq!(instance_centers(&scene), vec![[103.0, 12.0, 49.0]]);
    }
}
