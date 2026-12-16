//! Chunk layouts of the menu classes, from `Chunk()` of each class in the original.
//!
//! A parser returns `Ok(false)` for a chunk it does not know (skipped if it has a `SKIP` block).

use crate::archive::{Reader, Value};
use crate::classes;

type F = Vec<(&'static str, Value)>;
type R = Result<bool, String>;

fn put(f: &mut F, name: &'static str, v: Value) {
    f.push((name, v));
}

fn u32(r: &mut Reader, f: &mut F, name: &'static str) -> Result<u32, String> {
    let v = r.u32()?;
    put(f, name, Value::U32(v));
    Ok(v)
}

fn bool(r: &mut Reader, f: &mut F, name: &'static str) -> Result<u32, String> {
    let v = r.bool()?;
    put(f, name, Value::U32(v));
    Ok(v)
}

fn real(r: &mut Reader, f: &mut F, name: &'static str) -> Result<f32, String> {
    let v = r.f32()?;
    put(f, name, Value::F32(v));
    Ok(v)
}

fn reals(r: &mut Reader, f: &mut F, name: &'static str, n: usize) -> Result<Vec<f32>, String> {
    let v = r.floats(n)?;
    put(f, name, Value::Floats(v.clone()));
    Ok(v)
}

fn string(r: &mut Reader, f: &mut F, name: &'static str) -> Result<String, String> {
    let v = r.string()?;
    put(f, name, Value::Str(v.clone()));
    Ok(v)
}

fn id(r: &mut Reader, f: &mut F, name: &'static str) -> Result<Option<String>, String> {
    let v = r.id()?;
    put(f, name, v.clone().map(Value::Str).unwrap_or(Value::Null));
    Ok(v)
}

fn nodref(r: &mut Reader, f: &mut F, name: &'static str) -> Result<u32, String> {
    let v = r.nodref()?;
    put(f, name, Value::Node(v));
    Ok(v)
}

fn nodes(r: &mut Reader, f: &mut F, name: &'static str) -> Result<(), String> {
    let n = r.count()?;
    let mut v = Vec::with_capacity(n as usize);
    for _ in 0..n {
        v.push(Value::Node(r.nodref()?));
    }
    put(f, name, Value::List(v));
    Ok(())
}

/// Archive of a style sheet element (`CControlBase`): style id, or (if no id) a node.
fn style_elem(r: &mut Reader, f: &mut F, id_name: &'static str, node_name: &'static str) -> Result<(), String> {
    let v = id(r, f, id_name)?;
    if v.is_none() {
        nodref(r, f, node_name)?;
    }
    Ok(())
}

pub fn parse(r: &mut Reader, f: &mut F, class: u32, chunk: u32) -> R {
    if family(r, f, class, chunk)? {
        return Ok(true);
    }
    if crate::spec::known(chunk) {
        return crate::spec::parse(r, f, chunk);
    }
    Ok(false)
}

fn family(r: &mut Reader, f: &mut F, class: u32, chunk: u32) -> R {
    match chunk & 0xffff_f000 {
        0x0100_1000 => mw_nod(r, f, chunk),
        0x0a00_5000 => scene_object(r, f, chunk),
        0x0a01_1000 => scene_mobil(r, f, chunk),
        0x0600_3000 => hms_item(r, f, chunk),
        0x0700_1000 => control_base(r, f, class, chunk),
        0x0700_2000 => control_container(r, f, class, chunk),
        0x0703_1000 => control_text(r, f, chunk),
        0x0700_6000 => control_label(r, f, chunk),
        0x0700_7000 => control_button(r, f, chunk),
        0x0700_a000 => control_enum(r, f, chunk),
        0x0701_6000 => control_frame(r, f, chunk),
        0x0300_b000 => game_menu_frame(r, f, chunk),
        0x0300_9000 => game_menu(r, f, chunk),
        _ => Ok(false),
    }
}

fn mw_nod(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0100_1000 => {
            string(r, f, "nod_name")?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn scene_object(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0a00_5000 => {}
        0x0a00_5001 => {
            id(r, f, "id")?;
        }
        0x0a00_5002 => {
            bool(r, f, "obj_bool")?;
        }
        0x0a00_5003 => {
            nodref(r, f, "obj_node")?;
        }
        0x0a00_5004 => {
            u32(r, f, "obj_nat")?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn scene_mobil(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0a01_1000..=0x0a01_1002 => {}
        0x0a01_1003 => nodes(r, f, "mobil_objects")?,
        0x0a01_1004 => {
            nodref(r, f, "mobil_node")?;
        }
        0x0a01_1005 => {
            // CControlBase overrides this chunk (bool before the item archive); controls are the
            // only mobils in menu files.
            if bool(r, f, "has_item")? != 0 {
                let n = r.embedded(0x0600_3000)?;
                put(f, "item", Value::Node(n));
            }
        }
        0x0a01_1006 => {
            nodref(r, f, "message_handler")?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn hms_item(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0600_3001 => {
            nodref(r, f, "solid")?;
        }
        0x0600_3002 => nodes(r, f, "item_nodes")?,
        0x0600_3000 => {
            u32(r, f, "item_nat")?;
            for _ in 0..3 {
                r.bool()?;
            }
        }
        0x0600_3003 => {
            u32(r, f, "item_nat")?;
            for _ in 0..4 {
                r.bool()?;
            }
        }
        0x0600_3004..=0x0600_3006 => {
            u32(r, f, "item_nat")?;
            let bools = (c - 0x0600_3001) as usize;
            for _ in 0..bools {
                r.bool()?;
            }
            r.bytes(1)?;
        }
        0x0600_3009 => {
            r.bytes(4)?;
        }
        0x0600_300a => {
            r.bytes(8)?;
        }
        0x0600_300b..=0x0600_3011 => {
            r.bytes(10)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Bit 0x20 of the `CControlBase` flags (script attached) after construction; the most derived
/// constructor that touches it wins (base value 0x268).
fn default_script_flag(class: u32) -> bool {
    let mut c = class;
    for _ in 0..16 {
        let v = match c {
            0x0700_2000 | 0x0700_6000 | 0x0701_b000 | 0x0702_f000 | 0x0701_3000 => Some(false),
            0x0700_f000 | 0x0701_9000 | 0x0702_9000 | 0x0703_0000 | 0x0309_a000 | 0x0701_4000
            | 0x0702_4000 | 0x030d_e000 | 0x030d_f000 => Some(true),
            classes::CCONTROL_BASE => Some(true),
            _ => None,
        };
        if let Some(v) = v {
            return v;
        }
        match classes::parent(c) {
            Some(p) => c = p,
            None => break,
        }
    }
    true
}

fn base_flags(f: &F, class: u32) -> u32 {
    f.iter()
        .rev()
        .find(|(n, _)| *n == "base_flags")
        .and_then(|(_, v)| v.as_u32())
        .unwrap_or(if default_script_flag(class) { 0x268 } else { 0x248 })
}

fn control_base(r: &mut Reader, f: &mut F, class: u32, c: u32) -> R {
    match c {
        0x0700_1000..=0x0700_1008 => {}
        0x0700_1009 => {
            let v = u32(r, f, "flags_old")?;
            let old = base_flags(f, class);
            let keep2 = if v & 2 == 0 || v & 0x100 != 0 { 2 } else { 0 };
            let mut n = (old & !1) | ((v >> 14) & 1);
            n = (((((v >> 5) & 0x180) | (v & 0x40)) >> 1 | (v & 0x200)) >> 1 | (v & 0x80)) >> 2
                | keep2
                | (n & 0xffff_ff81);
            put(f, "base_flags", Value::U32(n));
            nodref(r, f, "func_enum")?;
            nodref(r, f, "base_node_a")?;
            if n & 0x20 != 0 {
                return Err("CControlBase 009 with script stack".into());
            }
            nodref(r, f, "base_node_b")?;
            nodref(r, f, "base_node_c")?;
            nodref(r, f, "base_node_d")?;
        }
        0x0700_100a => {
            reals(r, f, "size", 2)?;
        }
        0x0700_100b => {
            reals(r, f, "size", 2)?;
            nodref(r, f, "base_node_23")?;
        }
        0x0700_100c => {
            let v = u32(r, f, "flags")?;
            let old = base_flags(f, class);
            let n = v ^ ((old ^ v) & 0x120);
            put(f, "base_flags", Value::U32(n));
            nodref(r, f, "func_enum")?;
            nodref(r, f, "base_node_a")?;
            if n & 0x20 != 0 {
                nodref(r, f, "script_node")?;
                string(r, f, "script")?;
            }
        }
        0x0700_100d => {
            reals(r, f, "box", 6)?;
            nodref(r, f, "base_node_23")?;
        }
        0x0700_100e => {
            reals(r, f, "box", 6)?;
            nodref(r, f, "base_node_23")?;
            // Alignment codes, vertical first.
            u32(r, f, "valign")?;
            u32(r, f, "halign")?;
        }
        0x0700_100f => {
            string(r, f, "text_id")?;
        }
        0x0700_1010 => style_elem(r, f, "style_id", "style")?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn control_container(r: &mut Reader, f: &mut F, class: u32, c: u32) -> R {
    match c {
        0x0700_2000..=0x0700_2004 => {}
        0x0700_2005 => {
            let anchor = bool(r, f, "anchor")?;
            bool(r, f, "container_bool_150")?;
            nodref(r, f, "create_script")?;
            if anchor == 0 {
                let childs = archive_childs(r, class)?;
                put(f, "childs", childs);
            }
        }
        0x0700_2006 => {
            let v = u32(r, f, "container_006")?;
            if v == 0 {
                bool(r, f, "container_bool_134")?;
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Archive of a `CControlContainer`'s children: version, count, then the container's virtual
/// `ArchiveChild` per child.
pub fn archive_childs(r: &mut Reader, class: u32) -> Result<Value, String> {
    let version = r.u32()?;
    if version != 0 {
        return Err(format!("ArchiveChilds version {version}"));
    }
    let n = r.count()?;
    let mut list = Vec::with_capacity(n as usize);
    for _ in 0..n {
        list.push(Value::Struct(archive_child(r, class)?));
    }
    Ok(Value::List(list))
}

fn archive_child(r: &mut Reader, class: u32) -> Result<F, String> {
    let mut g = Vec::new();
    if classes::is_kind_of(class, classes::CGAME_MENU_FRAME) {
        g.push(("menu_frame_nat", Value::U32(r.u32()?)));
    }
    if classes::is_kind_of(class, classes::CCONTROL_FRAME) {
        g.push(("frame_nat", Value::U32(r.u32()?)));
        container_child(r, &mut g)?;
        g.push(("location", Value::Floats(r.floats(12)?)));
    } else if classes::is_kind_of(class, classes::CCONTROL_GRID) {
        let v = r.u32()?;
        container_child(r, &mut g)?;
        let n = if v == 0 { 2 } else { 3 };
        g.push(("grid_pos", Value::Floats(r.floats(n)?)));
    } else if classes::is_kind_of(class, classes::CCONTROL_UI_DOCKABLE) {
        return Err(format!("ArchiveChild of {}", classes::name(class)));
    } else {
        container_child(r, &mut g)?;
    }
    Ok(g)
}

/// Archive of one child of a `CControlContainer`: version 1 is a plain node ref, otherwise a mobil pointer.
fn container_child(r: &mut Reader, g: &mut F) -> Result<(), String> {
    let version = r.u32()?;
    let node = match version {
        1 => r.nodref()?,
        v => r.mobil_ptr(v != 2)?,
    };
    g.push(("node", Value::Node(node)));
    Ok(())
}

/// `ArchiveOwnDataOld` of an instance created from `model` (`InternalDoMobilPtr`).
pub fn own_data_old(r: &mut Reader, f: &mut F, class: u32, model: u32) -> Result<(), String> {
    scene_mobil_own_data_old(r, f)?;
    if !classes::is_kind_of(class, classes::CCONTROL_CONTAINER) {
        return Ok(());
    }
    let version = u32(r, f, "instance_version")?;
    let (_, anchors, _) = r.model_info(model)?;
    let n = r.count()?;
    let mut list = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let id = r.id()?;
        let k = id
            .as_deref()
            .and_then(|id| anchors.iter().position(|a| a.0.as_deref() == Some(id)))
            .unwrap_or(0);
        let aclass = anchors
            .get(k)
            .map(|a| a.1)
            .ok_or_else(|| format!("instance of #{model} has no anchor for {id:?}"))?;
        let childs = archive_childs(r, aclass)?;
        list.push(Value::Struct(vec![
            ("id", id.map(Value::Str).unwrap_or(Value::Null)),
            ("anchor", Value::U32(k as u32)),
            ("childs", childs),
        ]));
    }
    put(f, "anchors", Value::List(list));
    if version > 2 {
        terminal_instance_data(r, f)?;
    }
    if classes::is_kind_of(class, classes::CGAME_MENU_FRAME) {
        let v = r.u32()?;
        nodref(r, f, "on_before_show_script")?;
        nodref(r, f, "on_show_script")?;
        nodref(r, f, "on_hide_script")?;
        if v > 0 {
            id(r, f, "frame_instance_id")?;
        }
    }
    Ok(())
}

/// Old own-data archive of a `CSceneMobil`.
fn scene_mobil_own_data_old(r: &mut Reader, f: &mut F) -> Result<(), String> {
    let version = r.u32()?;
    match version {
        0 => {
            id(r, f, "instance_id")?;
            return Ok(());
        }
        1 => {}
        2 => loop {
            // Class blocks; every menu class has an empty handler.
            let class = r.u32()?;
            if class == u32::MAX {
                break;
            }
            let v = r.u32()?;
            // Only the card control (`CGameControlCardGeneric`) reads anything.
            if class == classes::CGAME_CONTROL_CARD_GENERIC && v != 2 {
                let a = match v {
                    0..=3 => 0,
                    4 => 1,
                    _ => 2,
                };
                crate::spec::card_local_data(r, f, a)?;
            }
        },
        v => return Err(format!("mobil own data version {v}")),
    }
    id(r, f, "instance_id")?;
    nodes(r, f, "instance_objects")?;
    Ok(())
}

/// Terminal instance data of a `CControlContainer` (the `CControlBase` part is empty): per
/// child id a length-prefixed sub archive, kept as raw bytes.
fn terminal_instance_data(r: &mut Reader, f: &mut F) -> Result<(), String> {
    let mut list = Vec::new();
    while let Some(id) = r.id()? {
        let b = r.bytes(1)?;
        let len = r.count()?;
        let data = r.bytes(len as usize)?;
        list.push(Value::Struct(vec![
            ("id", Value::Str(id)),
            ("flag", Value::U32(b[0] as u32)),
            ("data", Value::Bytes(data)),
        ]));
    }
    put(f, "terminal_data", Value::List(list));
    Ok(())
}

fn control_text(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0703_1000 => {
            u32(r, f, "text_128")?;
            real(r, f, "text_max_width")?;
            u32(r, f, "text_124")?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn control_label(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0700_6000 => {
            // Old inline style (forked from the shared one): font, two reals, colour.
            nodref(r, f, "label_font")?;
            reals(r, f, "label_font_reals", 2)?;
            reals(r, f, "label_color", 4)?;
        }
        0x0700_6001 => {
            string(r, f, "label")?;
        }
        0x0700_6002 => {
            string(r, f, "label")?;
            bool(r, f, "label_translate")?;
        }
        0x0700_6003 => {
            u32(r, f, "text_128")?;
        }
        0x0700_6004 => {
            u32(r, f, "text_128")?;
            real(r, f, "text_max_width")?;
        }
        0x0700_6005..=0x0700_6007 => {
            string(r, f, "label")?;
            nodref(r, f, "label_node")?;
            bool(r, f, "label_translate")?;
            if c == 0x0700_6005 {
                u32(r, f, "text_128")?;
                real(r, f, "text_max_width")?;
            } else if c == 0x0700_6006 {
                u32(r, f, "text_128")?;
                real(r, f, "text_max_width")?;
                u32(r, f, "text_124")?;
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn control_button(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0700_7000 => {
            nodref(r, f, "label_font")?;
            reals(r, f, "label_font_reals", 2)?;
            reals(r, f, "label_color", 4)?;
            nodref(r, f, "button_style_node")?;
            nodref(r, f, "button_func_enum")?;
        }
        0x0700_7001 | 0x0700_7004 => {
            nodref(r, f, "button_func_enum")?;
        }
        0x0700_7002 => {
            string(r, f, "label")?;
        }
        0x0700_7003 => {
            for name in ["icon_normal", "icon_focus", "icon_pushed", "icon_disabled"] {
                nodref(r, f, name)?;
            }
        }
        0x0700_7005 => {
            string(r, f, "label")?;
            u32(r, f, "button_14c")?;
            nodref(r, f, "button_func_enum")?;
        }
        0x0700_7006 => style_elem(r, f, "icon_style_id", "icon_style")?,
        0x0700_7007 => {
            style_elem(r, f, "icon_style_id", "icon_style")?;
            u32(r, f, "button_16c")?;
        }
        0x0700_7008 => {
            nodref(r, f, "button_154")?;
        }
        0x0700_7009 => {
            real(r, f, "text_max_width")?;
        }
        0x0700_700a => {
            u32(r, f, "text_124")?;
        }
        0x0700_700b => {
            style_elem(r, f, "icon_style_id", "icon_style")?;
            u32(r, f, "button_16c")?;
            u32(r, f, "button_170")?;
        }
        0x0700_700c => {
            id(r, f, "button_id")?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn control_enum(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0700_a006..=0x0700_a009 => {
            bool(r, f, "enum_13c")?;
            u32(r, f, "enum_130")?;
            if c >= 0x0700_a008 {
                u32(r, f, "enum_134")?;
            }
            if c == 0x0700_a009 {
                u32(r, f, "text_124")?;
                nodref(r, f, "enum_138")?;
                real(r, f, "text_max_width")?;
            }
        }
        0x0700_a00a => {
            let n = r.count()?;
            let mut v = Vec::with_capacity(n as usize);
            for _ in 0..n {
                v.push(r.id()?.map(Value::Str).unwrap_or(Value::Null));
            }
            put(f, "enum_values", Value::List(v));
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn control_frame(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0701_6000 => {
            // One location per child already read (07002005); no count in the stream.
            let n = f
                .iter()
                .rev()
                .find(|(k, _)| *k == "childs")
                .and_then(|(_, v)| v.as_list())
                .map_or(0, |l| l.len());
            let mut v = Vec::new();
            for _ in 0..n {
                v.push(Value::Floats(r.floats(12)?));
            }
            put(f, "child_locations", Value::List(v));
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn game_menu_frame(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0300_b000 => {
            nodref(r, f, "updown_sound")?;
            nodref(r, f, "show_sound")?;
            reals(r, f, "anim", 2)?;
            reals(r, f, "anim2", 2)?;
        }
        0x0300_b001 => {
            nodref(r, f, "updown_sound")?;
            nodref(r, f, "show_sound")?;
            nodref(r, f, "frame_scene")?;
            reals(r, f, "anim", 2)?;
            reals(r, f, "anim2", 2)?;
        }
        0x0300_b002 => {
            nodref(r, f, "updown_sound")?;
            nodref(r, f, "show_sound")?;
            nodref(r, f, "on_hide_script")?;
            nodref(r, f, "frame_scene")?;
            reals(r, f, "anim", 2)?;
            reals(r, f, "anim2", 2)?;
        }
        0x0300_b003 => {
            nodref(r, f, "updown_sound")?;
            nodref(r, f, "show_sound")?;
            nodref(r, f, "on_show_script")?;
            nodref(r, f, "on_hide_script")?;
            nodref(r, f, "frame_scene")?;
            reals(r, f, "anim", 2)?;
            reals(r, f, "anim2", 2)?;
        }
        0x0300_b004 => {
            nodref(r, f, "updown_sound")?;
            nodref(r, f, "show_sound")?;
            nodref(r, f, "frame_scene")?;
            nodref(r, f, "on_before_show_script")?;
            nodref(r, f, "on_show_script")?;
            nodref(r, f, "on_hide_script")?;
            reals(r, f, "anim", 2)?;
            reals(r, f, "anim2", 2)?;
        }
        0x0300_b005 => {
            nodref(r, f, "updown_sound")?;
            nodref(r, f, "show_sound")?;
            nodref(r, f, "frame_scene")?;
            reals(r, f, "anim4", 4)?;
        }
        0x0300_b006 => {
            id(r, f, "frame_id")?;
        }
        0x0300_b007 => {
            reals(r, f, "frame_vec2", 2)?;
        }
        0x0300_b008 => {
            bool(r, f, "frame_bool")?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn game_menu(r: &mut Reader, f: &mut F, c: u32) -> R {
    match c {
        0x0300_9003 => {
            let n = r.count()?;
            let mut v = Vec::with_capacity(n as usize);
            for _ in 0..n {
                match r.mobil_ptr(false) {
                    Ok(x) => v.push(Value::Node(x)),
                    Err(e) => {
                        // Keep the frames read so far for partial use.
                        put(f, "frames", Value::List(v));
                        return Err(e);
                    }
                }
            }
            put(f, "frames", Value::List(v));
            u32(r, f, "current_frame")?;
            nodref(r, f, "menu_node_14")?;
        }
        0x0300_9006 => {
            nodref(r, f, "menu_node_006")?;
            reals(r, f, "menu_reals_006", 3)?;
            bool(r, f, "menu_bool_006")?;
            let n = f
                .iter()
                .rev()
                .find(|(k, _)| *k == "frames")
                .and_then(|(_, v)| v.as_list())
                .map_or(0, |l| l.len());
            let mut v = Vec::new();
            for _ in 0..n {
                let a = r.floats(12)?;
                let b = r.floats(12)?;
                let flag = r.bool()?;
                v.push(Value::Struct(vec![
                    ("shown", Value::Floats(a)),
                    ("hidden", Value::Floats(b)),
                    ("flag", Value::U32(flag)),
                ]));
            }
            put(f, "frame_locations", Value::List(v));
        }
        0x0300_9004 => {
            nodref(r, f, "fid_a")?;
            real(r, f, "menu_real_34")?;
        }
        0x0300_9005 => {
            if bool(r, f, "has_box")? != 0 {
                reals(r, f, "box", 6)?;
            }
        }
        0x0300_9007 => {
            nodref(r, f, "menu_node_18")?;
        }
        0x0300_9008 => {
            reals(r, f, "menu_vec2", 2)?;
        }
        0x0300_9009 => {
            if bool(r, f, "menu_bool")? == 0 {
                if bool(r, f, "has_box")? != 0 {
                    reals(r, f, "box", 6)?;
                }
                u32(r, f, "menu_int")?;
            }
        }
        0x0300_900a => {
            nodref(r, f, "fid_a")?;
            nodref(r, f, "fid_b")?;
            real(r, f, "menu_real_34")?;
        }
        0x0300_900b => {
            nodref(r, f, "fid_a")?;
            nodref(r, f, "fid_b")?;
            reals(r, f, "menu_reals", 3)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
