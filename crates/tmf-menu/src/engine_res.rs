//! Built-in engine resource references (`resource:<N>`).
//!
//! In GBX reference tables, entries with the resource flag set (`0x4000_0000 | N`) index a fixed
//! 45-slot virtual file table the original builds at startup. The resource bit is masked via
//! `id ^ 0x40000000`, and the mapped file is then loaded from the packs/GameData.

use std::sync::Arc;

use crate::archive::{Archive, Library};
use crate::model::NodeRef;
use crate::scene::Font;
use crate::style::{self, Style};
use crate::texture::Textures;

pub const RESOURCE_COUNT: usize = 45;
pub const RESOURCE_BIT: u32 = 0x4000_0000;

/// Fixed 45-slot path table of the original.
/// Slots `0`, `1`, and `44` are initialized to empty strings and discarded.
pub const TABLE: [Option<&'static str>; RESOURCE_COUNT] = [
    None,
    None,
    Some(r"Media\Texture\HotGrid.Texture.gbx"),
    Some(r"Media\Texture\MeshDefault.Texture.gbx"),
    Some(r"Media\Texture\NoBitmap.Texture.gbx"),
    Some(r"Media\Font\Arial.Font.gbx"),
    Some(r"Media\Texture\Light.Texture.gbx"),
    Some(r"Media\Text\Vsh\Sprites.vsh.txt"),
    Some(r"Media\Text\Vsh\SpriteOrtho.vsh.txt"),
    Some(r"Media\Solid\Cube.Solid.Gbx"),
    Some(r"Media\Solid\BrowsedShader.Solid.Gbx"),
    Some(r"Media\Solid\Location.Solid.Gbx"),
    Some(r"Media\Solid\Camera.Solid.Gbx"),
    Some(r"Media\Solid\LightPoint.Solid.Gbx"),
    Some(r"Media\Solid\LightDirectional.Solid.Gbx"),
    Some(r"Media\Solid\LightFrustum.Solid.Gbx"),
    Some(r"Media\Solid\Sound.Solid.Gbx"),
    Some(r"Media\Solid\Music.Solid.Gbx"),
    Some(r"Media\Solid\LinkPortal.Solid.Gbx"),
    Some(r"Media\Solid\LinkPath.Solid.Gbx"),
    Some(r"Media\Solid\LinkStreet.Solid.Gbx"),
    Some(r"Media\Text\Vsh\Blend2.vsh.txt"),
    Some(r"Media\Solid\Field.Solid.Gbx"),
    Some(r"Media\Texture\CubeNormalsZPos.Texture.gbx"),
    Some(r"Media\Texture\Arial.Texture.gbx"),
    Some(r"Media\Texture\WhiteFlare1.Texture.gbx"),
    Some(r"Media\Texture\RenderEnv2D1.Texture.gbx"),
    Some(r"Media\Texture\RenderEnv2D2.Texture.gbx"),
    Some(r"Media\Texture\RenderEnvCube1.Texture.gbx"),
    Some(r"Media\Shader\Default.ShaderSprite.gbx"),
    Some(r"Media\Text\Vsh\ShadowSmooth1.vsh.txt"),
    Some(r"Media\Text\Vsh\Projector1.vsh.txt"),
    Some(r"Media\ControlStyle\Default.ControlStyle.Gbx"),
    Some(r"Media\Text\VHlsl\Common.VHlsl.txt"),
    Some(r"Media\Text\PHlsl\Common.PHlsl.txt"),
    Some(r"Media\Text\PHlsl\ShadowBufferSoft.PHlsl.Cry"),
    Some(r"Media\Texture\Arrow.Texture.gbx"),
    Some(r"Required\Camera.SuperTree.Gbx"),
    Some(r"Required\LightSpot.SuperTree.Gbx"),
    Some(r"Required\LightOmIn.SuperTree.Gbx"),
    Some(r"Required\LightDirectional.SuperTree.Gbx"),
    Some(r"Required\Sprite1.Texture.gbx"),
    Some(r"Required\preferences.gbx"),
    Some(r"Required\Locator.Texture.gbx"),
    None,
];

/// Parses a `"resource:<N>"` external reference into its unmasked table index.
pub fn parse_id(spec: &str) -> Option<u32> {
    let raw: u32 = spec.strip_prefix("resource:")?.parse().ok()?;
    Some(raw & !RESOURCE_BIT)
}

/// Maps a resource index (with or without `RESOURCE_BIT`) to its pack/GameData path.
pub fn path(id: u32) -> Option<&'static str> {
    TABLE.get((id & !RESOURCE_BIT) as usize).copied().flatten()
}

/// Resolves `"resource:<N>"` to its pack path; returns `None` for non-resource strings or empty slots.
pub fn resolve_path(spec: &str) -> Option<&'static str> {
    parse_id(spec).and_then(path)
}

/// Resolves `"resource:<N>"` to its pack path, or returns `spec` unchanged if it is already a path.
pub fn resolve_or_self(spec: &str) -> &str {
    resolve_path(spec).unwrap_or(spec)
}

/// Loads an archive referenced by `"resource:<N>"` or a pack path.
pub fn load_archive(lib: &mut Library, spec: &str) -> Option<Arc<Archive>> {
    let p = resolve_or_self(spec);
    if p.starts_with("resource:") {
        return None;
    }
    let ext = lib.load(p).ok()?;
    ext.root()?;
    Some(ext)
}

/// Resolves `"resource:<N>"` or a pack path to the root [`NodeRef`] of that archive.
pub fn load_node(lib: &mut Library, spec: &str) -> Option<NodeRef> {
    Some(NodeRef { archive: load_archive(lib, spec)?, index: 0 })
}

/// Loads a `CPlugBitmap` or plain image referenced by `"resource:<N>"` or a pack path.
pub fn load_texture(tex: &mut Textures, spec: &str) -> Option<usize> {
    let p = resolve_or_self(spec);
    if p.starts_with("resource:") {
        return None;
    }
    if p.len() >= 4 && p[p.len() - 4..].eq_ignore_ascii_case(".gbx") {
        tex.get(p)
    } else {
        tex.get_image(p)
    }
}

/// Loads a `CControlStyle` referenced by `"resource:<N>"` (e.g. `resource:32`) or a pack path.
pub fn load_style(lib: &mut Library, tex: &mut Textures, spec: &str) -> Option<Style> {
    let r = load_node(lib, spec)?;
    Some(style::load_style(lib, tex, &r))
}

/// Loads a `CPlugFontBitmap` referenced by `"resource:<N>"` (e.g. `resource:5`), resolving
/// any `resource:<N>` page textures (e.g. `resource:24` in `Media\Font\Arial.Font.Gbx`).
pub fn load_font(lib: &mut Library, tex: &mut Textures, spec: &str) -> Option<Font> {
    let p = resolve_or_self(spec);
    if p.starts_with("resource:") {
        return None;
    }
    Font::load(lib, tex, p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Value;

    #[test]
    fn table_resolves_known_menu_resources() {
        assert_eq!(resolve_path("resource:5"), Some(r"Media\Font\Arial.Font.gbx"));
        assert_eq!(resolve_path("resource:24"), Some(r"Media\Texture\Arial.Texture.gbx"));
        assert_eq!(resolve_path("resource:32"), Some(r"Media\ControlStyle\Default.ControlStyle.Gbx"));
        assert_eq!(path(0x4000_0005), Some(r"Media\Font\Arial.Font.gbx"));
        assert_eq!(path(0x4000_0018), Some(r"Media\Texture\Arial.Texture.gbx"));
        assert_eq!(path(0x4000_0020), Some(r"Media\ControlStyle\Default.ControlStyle.Gbx"));
    }

    #[test]
    fn empty_and_invalid_slots_return_none() {
        assert_eq!(resolve_path("resource:0"), None);
        assert_eq!(resolve_path("resource:1"), None);
        assert_eq!(resolve_path("resource:44"), None);
        assert_eq!(resolve_path("resource:45"), None);
        assert_eq!(resolve_path("resource:abc"), None);
        assert_eq!(resolve_path(r"Menu\Media\Font\United.Font.Gbx"), None);
        assert_eq!(resolve_or_self(r"Menu\Media\Font\United.Font.Gbx"), r"Menu\Media\Font\United.Font.Gbx");
        assert_eq!(resolve_or_self("resource:5"), r"Media\Font\Arial.Font.gbx");
    }

    #[test]
    #[ignore]
    fn load_menu_engine_resources_from_packs() {
        let dir = tmf_paths::find_packs(None).expect("packs");
        let packs = tmf_pak::PackSet::open(dir).expect("open packs");
        let mut lib = Library::new(&packs, crate::archive::Options::default());
        let mut tex = Textures::new(&packs);

        let tex_idx = load_texture(&mut tex, "resource:24").expect("resource:24 texture");
        let img = &tex.images[tex_idx];
        assert!(img.width > 0 && img.height > 0);

        let font = load_font(&mut lib, &mut tex, "resource:5").expect("resource:5 Arial font");
        assert!(font.glyphs.len() > 200, "glyphs={}", font.glyphs.len());
        assert_eq!(font.pages.len(), 1);
        assert!(font.pages[0].is_some(), "Arial page 0 should resolve resource:24");

        let style = load_style(&mut lib, &mut tex, "resource:32").expect("resource:32 Default.ControlStyle");
        assert_eq!(style.text_size, Some(0.05));
        assert_eq!(style.text.len(), 3);
        assert_eq!(style.font.as_deref(), Some(r"Media\Font\Arial.Font.gbx"));
    }

    #[test]
    #[ignore]
    fn audit_all_pack_menu_style_font_resource_refs() {
        let dir = tmf_paths::find_packs(None).expect("packs");
        let packs = tmf_pak::PackSet::open(dir).expect("open packs");
        let catalog = tmf_gbx::PathCatalog::build(&packs);
        let mut lib = Library::new(&packs, crate::archive::Options::default());

        let mut paths: Vec<String> = packs
            .list()
            .iter()
            .filter(|e| matches!(
                e.class_id,
                crate::classes::CGAME_MENU
                    | crate::classes::CCONTROL_FRAME
                    | crate::classes::CCONTROL_FRAME_STYLED
                    | crate::classes::CCONTROL_STYLE
                    | crate::classes::CPLUG_FONT_BITMAP
            ))
            .map(|e| catalog.plain_path(e.file_ref).unwrap_or(e.path).to_string())
            .collect();
        paths.sort();
        paths.dedup();

        let mut found = Vec::new();
        for p in &paths {
            let Ok(a) = lib.load(p) else { continue };
            let mut exts: Vec<(u32, String)> = a
                .external
                .iter()
                .filter(|(_, v)| v.starts_with("resource:"))
                .map(|(k, v)| (*k, v.clone()))
                .collect();
            exts.sort_by_key(|(k, _)| *k);
            for (idx, res) in exts {
                let resolved = resolve_path(&res);
                let mut owners = Vec::new();
                for (nid, node) in &a.nodes {
                    for (fk, fv) in &node.fields {
                        let hits = match fv {
                            Value::Node(x) => *x == idx,
                            Value::List(l) => l.iter().any(|v| v.as_node() == Some(idx)),
                            _ => false,
                        };
                        if hits {
                            let label = node.str("id").or_else(|| node.str("style_name")).unwrap_or("");
                            owners.push(format!("#{nid}({} {label:?}).{fk}", crate::classes::name(node.class)));
                        }
                    }
                }
                eprintln!("{p} #{idx} -> {res} => {resolved:?} | used by: {}", owners.join(", "));
                assert!(resolved.is_some(), "unresolved resource in {p}: {res}");
                found.push((p.clone(), res));
            }
        }
        assert!(!found.is_empty(), "expected at least the known resource refs");
    }
}
