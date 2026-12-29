//! Chunk layouts written as token lists (from `Chunk()` of each class in the original, see
//! NOTIZEN.md). Values are stored as `<token name>` when named (`name=token`), otherwise as
//! `<class>_<chunk>_<index>` (e.g. `07017_01b_0`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::archive::{Reader, Value};

type F = Vec<(&'static str, Value)>;

/// Simple layouts; conditional ones are handled in [`special`].
const TABLE: &[(u32, &str)] = &[
    // CControlQuad
    (0x0701_b000, "f32 f32"),
    (0x0701_b001, "f32 f32 bool f32 f32"),
    (0x0701_b002, "f32 f32 u32"),
    (0x0701_b003, "f32 f32 u32 bool bool"),
    (0x0701_b004, "quad_mode=u32 bool bool"),
    (0x0701_b005, "quad_uv=f32 f32"),
    (0x0701_b006, "substyle=id"),
    // CControlStyle
    (0x0701_7000, "nodref*5"),
    (0x0701_7001, "nodref f32 f32 color nodref f32 f32 color"),
    (0x0701_7002, "nodref"),
    (0x0701_7003, "f32 nodref*5"),
    (0x0701_7004, "nodref"),
    (0x0701_7005, "nodref*3 u32 f32 f32 f32"),
    (0x0701_7006, "f32 f32 nodref*5"),
    (0x0701_7007, "bool nodref nodref f32*4"),
    (0x0701_7008, "nodref f32 f32 color nodref f32 f32 color nodref f32 f32 color"),
    (0x0701_7009, "nodref"),
    (0x0701_700a, "bool nodref nodref f32*4 nodref"),
    (0x0701_700b, "bool u32 u32"),
    (0x0701_700c, "style_name=id"),
    (0x0701_700d, "nodref nodref u32 f32 f32"),
    (0x0701_700e, "nodref f32 f32 func_enum=nodref"),
    (0x0701_700f, "bool nodref*3 f32*4 nodref"),
    (0x0701_7010, "nodref nodref u32 f32 f32 u32 icon_enum=nodref"),
    (0x0701_7011, "f32 f32 nodref*4 color color"),
    (0x0701_7012, "bool f32 f32 color color"),
    (0x0701_7013, "string*3"),
    (0x0701_7014, "bool bool f32 f32 color*3"),
    (0x0701_7015, "bool bool f32 f32 color color vec2 vec2"),
    (0x0701_7016, "effect=nodref"),
    (0x0701_7017, "bool bool f32 f32 color color vec2 vec2 f32"),
    (0x0701_7018, "color color"),
    (0x0701_7019, "u32 nodref f32 f32 u32 color string ts_old ts_old"),
    (0x0701_701a, "bool nodref*4 f32*4 nodref f32"),
    (0x0701_701b, "font=nodref text_size=f32 text_width=f32 text_state=ts*3"),
    (0x0701_701c, "f32*4 nodref*3"),
    (0x0701_701d, "bool nodref*4 f32*4 nodref f32"),
    (0x0701_701e, "default_substyle=id"),
    // CControlStyleSheet
    (0x0702_7000, "fid"),
    (0x0702_7001, "fid fid"),
    (0x0702_7002, "nodref"),
    (0x0702_7003, "nodref"),
    (0x0702_7004, "e16"),
    (0x0702_7005, "e12 e4"),
    // CControlFrameStyled
    (0x0702_6000, "nodref"),
    (0x0702_6001, "stylesheet=nodref"),
    // CControlList
    (0x0700_f002, "e4"),
    (0x0700_f004, "nodref"),
    (0x0700_f005, "nodref f32"),
    (0x0700_f006, "f32 f32 f32 u32 bool nodref"),
    (0x0700_f008, "f32 f32 f32 u32 bool nodref f32 f32"),
    (0x0700_f009, "f32 f32 f32 u32 bool nodref f32 f32 bool"),
    (0x0700_f00a, "f32 f32 f32 u32 bool style f32 f32 bool"),
    // CControlListItem
    (0x0700_d000, "string*11 u32*7 f32*3 nodref*3 f32*4 id"),
    // CControlEntry
    (0x0700_9000, ""),
    (0x0700_9001, ""),
    (0x0700_9002, ""),
    (0x0700_9003, "nodref f32 f32 color nodref bool bool u32"),
    (0x0700_9004, "bool bool u32"),
    (0x0700_9005, "bool bool u32 u32"),
    (0x0700_9006, "bool bool u32 u32 f32"),
    (0x0700_9007, "u32"),
    (0x0700_9008, "bool bool u32 u32 u32 f32 u32"),
    (0x0700_9009, "bool bool bool"),
    (0x0700_900a, "u32 u32"),
    // CControlEnum (older chunks)
    (0x0700_a000, "nodref f32 f32 color bool nodref"),
    (0x0700_a001, "u32 u32 nodes"),
    (0x0700_a002, "u32 nodes"),
    (0x0700_a005, "u32 nodref nodref u32 f32 f32 f32"),
    // CControlSlider
    (0x0700_b000, "nodref f32 f32 f32"),
    (0x0700_b001, "nodref*4"),
    (0x0700_b002, "u32"),
    (0x0700_b003, "id id"),
    (0x0700_b004, "bool"),
    // CControlGrid
    (0x0701_5001, "nodref bool bool f32 f32"),
    (0x0701_5002, "e4"),
    (0x0701_5003, "e4 bool"),
    (0x0701_5004, "bool bool"),
    (0x0701_5005, "f32 f32"),
    // CControlPager
    (0x0703_0000, "mobil*7 style style"),
    (0x0703_0001, "string"),
    // CControlImage
    (0x0702_f000, "u32"),
    (0x0702_f001, "image=nodref"),
    (0x0702_f002, "f32 f32 u32 bool bool"),
    (0x0702_f003, ""),
    // CControlUiRange, CControlOverlay, CControlCredit
    (0x0701_4000, "id"),
    (0x0701_3000, ""),
    (0x0701_3001, "nodref f32 f32"),
    (0x0701_d000, "style*4 f32 nodref"),
    (0x0701_d001, "nodref"),
    // CControlListMap, CControlListMap2
    (0x0702_8000, "f32*4 string nodref"),
    (0x0702_8001, "rect string string nodref"),
    (0x0702_9000, "nodref rect style*3 string*6"),
    (0x0702_9001, "style string string"),
    (0x0702_9002, "style*4 string"),
    (0x0702_9003, "u32 u32"),
    (0x0702_9004, "nodref"),
    // Effects
    (0x0701_c000, "nodref*9"),
    (0x0701_c001, "bool u32"),
    (0x0701_c002, "effect_modes=nodref*10"),
    (0x0701_c003, "nodref"),
    (0x0701_1000, "nodref id nodref f32"),
    (0x0701_1001, "f32*10"),
    (0x0702_5001, "f32*3"),
    (0x0700_3000, "nodref"),
    (0x0702_3000, "nodref"),
    // CControlColorChooser, CControlTimeLine2, CControlMediaItem, CControlLayout, UiElement, Radar
    (0x0701_e000, "f32"),
    (0x0701_e001, "nodref"),
    (0x0701_e002, "f32 f32"),
    (0x0701_e003, "u32"),
    (0x0702_2000, "f32*6 color*4 f32*6 nodref*4"),
    (0x0702_2001, "f32"),
    (0x0702_2002, "f32 f32 nodref*3"),
    (0x0702_2003, "f32 f32"),
    (0x0702_2004, "nodref"),
    (0x0702_2005, "u32"),
    (0x0702_e001, "id"),
    (0x0700_c000, "u32 u32 f32 f32"),
    (0x0700_c001, "u32 u32 f32 f32 f32 f32"),
    (0x0700_4000, "nodref"),
    // CFuncEnum
    (0x0500_e000, "nodes"),
    (0x0500_e001, "u32 nodes"),
    (0x0500_e002, "id"),
    (0x0500_e003, "u32"),
    (0x0500_e004, "u32 enum_nodes=nodes enum_name=id columns=u32 rows=u32 e4"),
    (0x0500_e005, "u32 enum_nodes=nodes enum_name=id columns=u32 rows=u32 e4 uv0=vec2 uv1=vec2"),
    (0x0500_e006, "icon_index=nodref"),
    (0x0500_e007, "f32 f32"),
    // Cards
    (0x0309_a000, "bool"),
    (0x0309_a001, "bool bool"),
    (0x0309_a002, "bool bool bool"),
    (0x030b_d000, "u32"),
    (0x0309_b000, "fbuf"),
    (0x0309_b001, "fbuf"),
    (0x030b_c000, "u32"),
    (0x030c_8000, "bool"),
    (0x030c_5000, "string"),
    (0x030c_1000, "bool"),
    (0x030c_1001, "bool bool"),
    (0x030d_b000, "nodref*3"),
    (0x030d_b001, "nodref"),
    (0x030d_b002, ""),
    (0x2408_f000, "bool"),
    (0x2408_f001, ""),
    (0x2409_0000, ""),
    // CGameControlGrid, CGameControlGridCard, CGameControlDataType
    (0x030b_9000, "u32*4 nodref*5"),
    (0x030b_9001, "nodref*2"),
    (0x030b_9002, "bool"),
    (0x030b_9003, "bool"),
    (0x030b_9004, "nodref bool bool"),
    (0x030b_9005, "mobil bool bool"),
    (0x030b_a000, "fbuf"),
    (0x030b_a001, "nodref"),
    (0x030b_a002, "nodref bool string u32"),
    (0x030b_a003, "nodref bool string u32 bool"),
    (0x030b_a004, "nodref bool string u32 bool bool"),
    (0x0309_c000, "string nodref"),
    (0x0309_c001, "string u32 nodref"),
    // CGameMenuScaleEffect
    (0x0303_2000, "u32 f32*5 u32 bool bool"),
    (0x0303_2001, "bool bool"),
    (0x0303_2002, "bool"),
    // CPlugFontBitmap
    (0x0904_e000, "nodref u32 i32 e24"),
    (0x0904_e001, "nodref u32 i32 e24 bool"),
    (0x0904_e002, "nodref bool u32 i32 e24"),
    (0x0904_e003, "font_height=u32 font_ascent=i32 letters=e32 pages=pages"),
    (0x0904_e004, "font_colors=e16 e2"),
    (0x0904_e006, "font_bbox=rect"),
    // CScene2d
    (0x0a00_2000, "rect nodref"),
    // CMwRefBuffer
    (0x0102_6000, "u32 bool fbuf"),
];

fn table() -> &'static HashMap<u32, &'static str> {
    static T: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    T.get_or_init(|| TABLE.iter().copied().collect())
}

pub fn known(chunk: u32) -> bool {
    table().contains_key(&chunk) || special_known(chunk)
}

fn intern(s: String) -> &'static str {
    static I: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut m = I.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = m.get(&s) {
        return v;
    }
    let v: &'static str = Box::leak(s.clone().into_boxed_str());
    m.insert(s, v);
    v
}

fn auto_name(chunk: u32, i: usize) -> &'static str {
    intern(format!("{:05x}_{:03x}_{i}", chunk >> 12, chunk & 0xfff))
}

/// Reads one token; returns the value to store.
fn token(r: &mut Reader, t: &str) -> Result<Value, String> {
    Ok(match t {
        "u8" => Value::U32(r.bytes(1)?[0] as u32),
        "u16" => {
            let b = r.bytes(2)?;
            Value::U32(u16::from_le_bytes([b[0], b[1]]) as u32)
        }
        "u32" | "i32" => Value::U32(r.u32()?),
        "data4" => Value::Bytes(r.bytes(4)?),
        "f32" => Value::F32(r.f32()?),
        "bool" => Value::U32(r.bool()?),
        "id" => r.id()?.map(Value::Str).unwrap_or(Value::Null),
        "nodref" => Value::Node(r.nodref()?),
        "fid" => Value::U32(r.u32()?),
        "mobil" => Value::Node(r.mobil_ptr(true)?),
        "string" => Value::Str(r.string()?),
        "color" | "rect" => Value::Floats(r.floats(4)?),
        "vec2" => Value::Floats(r.floats(2)?),
        "abox" => Value::Floats(r.floats(6)?),
        "mat3" => Value::Floats(r.floats(9)?),
        "iso4" => Value::Floats(r.floats(12)?),
        "style" => {
            // CStyleSheetElem<T>: id, or a node if the id is empty.
            match r.id()? {
                Some(s) => Value::Str(s),
                None => Value::Node(r.nodref()?),
            }
        }
        "nodes" => {
            let n = r.count()?;
            Value::List((0..n).map(|_| r.nodref().map(Value::Node)).collect::<Result<_, _>>()?)
        }
        "fbuf" => {
            r.u32()?;
            let n = r.count()?;
            Value::List((0..n).map(|_| r.nodref().map(Value::Node)).collect::<Result<_, _>>()?)
        }
        "pages" => {
            // Archive_PageFidOrNods: per page a bool (fid) then a fid index or a node.
            let n = r.count()?;
            let mut v = Vec::new();
            for _ in 0..n {
                let is_fid = r.bool()?;
                let x = r.u32()?;
                if is_fid != 0 || x == u32::MAX {
                    v.push(Value::Node(x));
                } else {
                    v.push(Value::Node(r.nodref_from(x)?));
                }
            }
            Value::List(v)
        }
        "ts" => {
            // analysis of the original executable
            let mut v = vec![Value::U32(r.u32()?), Value::U32(r.u32()?)];
            v.push(Value::Floats(r.floats(4)?));
            v.push(Value::Str(r.string()?));
            Value::List(v)
        }
        "ts_old" => {
            let mut v = vec![Value::U32(r.u32()?), Value::Node(r.nodref()?)];
            v.push(Value::Floats(r.floats(2)?));
            v.push(Value::U32(r.u32()?));
            v.push(Value::Floats(r.floats(4)?));
            v.push(Value::Str(r.string()?));
            Value::List(v)
        }
        _ if t.starts_with('e') => {
            let size: usize = t[1..].parse().map_err(|_| format!("token {t}"))?;
            let n = r.count()? as usize;
            Value::Bytes(r.bytes(n * size)?)
        }
        _ => return Err(format!("spec token {t}")),
    })
}

pub fn run(r: &mut Reader, f: &mut F, chunk: u32, spec: &'static str) -> Result<(), String> {
    let mut i = 0;
    for tok in spec.split_whitespace() {
        let (name, t) = match tok.split_once('=') {
            Some((n, t)) => (Some(n), t),
            None => (None, tok),
        };
        let (t, times) = match t.split_once('*') {
            Some((t, k)) => (t, k.parse::<usize>().map_err(|_| format!("spec {tok}"))?),
            None => (t, 1),
        };
        for _ in 0..times {
            let v = token(r, t)?;
            f.push((name.unwrap_or_else(|| auto_name(chunk, i)), v));
            i += 1;
        }
    }
    Ok(())
}

pub fn parse(r: &mut Reader, f: &mut F, chunk: u32) -> Result<bool, String> {
    if let Some(spec) = table().get(&chunk) {
        run(r, f, chunk, spec)?;
        return Ok(true);
    }
    special(r, f, chunk)
}

fn special_known(chunk: u32) -> bool {
    matches!(
        chunk,
        0x0700_a003
            | 0x0700_a004
            | 0x0700_f000
            | 0x0700_f001
            | 0x0700_f003
            | 0x0700_f007
            | 0x0701_5000
            | 0x030b_d001..=0x030b_d004
            | 0x0904_e005
            | 0x0904_e007
            | 0x0702_b000..=0x0702_b002
            | 0x0701_0000..=0x0701_0005
            | 0x0702_5000
            | 0x0301_9000
            | 0x0702_e000
            | 0x0702_d000
            | 0x0a00_2001..=0x0a00_2003
    )
}

fn special(r: &mut Reader, f: &mut F, c: u32) -> Result<bool, String> {
    match c {
        0x0700_a003 | 0x0700_a004 => {
            if r.u32()? == 1 {
                let spec = if c == 0x0700_a004 { "nodref nodref u32 f32 f32 f32" } else { "nodref nodref u32 f32" };
                run(r, f, c, spec)?;
            }
        }
        0x0700_f000 | 0x0700_f001 | 0x0700_f003 | 0x0700_f007 => {
            let (head, counts, item): (&'static str, usize, &'static str) = match c {
                0x0700_f000 => ("u32 u32 f32 nodref string", 4, "string f32 nodref"),
                0x0700_f001 => ("u32 u32 u32 f32", 3, "string f32 nodref"),
                0x0700_f003 => ("u32 u32 u32 f32", 5, "string f32 nodref id bool"),
                _ => ("u32 u32 u32", 5, "string f32 nodref id bool"),
            };
            run(r, f, c, head)?;
            let n = r.count()?;
            for _ in 1..counts {
                r.u32()?;
            }
            for _ in 0..n {
                run(r, f, c, item)?;
            }
        }
        0x0701_5000 => {
            let n = f
                .iter()
                .rev()
                .find(|(k, _)| *k == "childs")
                .and_then(|(_, v)| v.as_list())
                .map_or(0, |l| l.len());
            for _ in 0..n {
                r.floats(2)?;
            }
        }
        0x030b_d001..=0x030b_d004 => {
            let a = match c {
                0x030b_d003 => 1,
                0x030b_d004 => 2,
                _ => 0,
            };
            card_local_data(r, f, a)?;
        }
        0x0904_e005 => {
            let n = r.count()?;
            if n > 0 {
                r.u32()?;
                r.bytes(n as usize * 8)?;
            }
        }
        0x0904_e007 => {
            run(r, f, c, "font_height=u32 font_ascent=i32 letters=e32")?;
            let s = r.nodref()?;
            f.push(("font_shader", Value::Node(s)));
            if s != u32::MAX {
                let n = r.count()?;
                let mut v = Vec::new();
                for _ in 0..n {
                    v.push(Value::U32(r.u32()?));
                }
                f.push(("font_page_fids", Value::List(v)));
            } else {
                let v = token(r, "pages")?;
                f.push(("pages", v));
            }
        }
        0x0702_b000..=0x0702_b002 => {
            run(r, f, c, "icon_id=id icon_cells=u32*6")?;
            if c >= 0x0702_b001 {
                run(r, f, c, "u32")?;
            }
            if c == 0x0702_b002 {
                run(r, f, c, "u32 icon_border=f32 icon_border_y=f32")?;
            }
        }
        0x0701_0000..=0x0701_0005 => {
            let v = (c & 0xf).min(3);
            let n = r.count()?;
            let keys = (0..n).map(|_| Ok(Value::Floats(r.floats(6 + [0, 1, 2, 6][v as usize])?))).collect::<Result<_, String>>()?;
            f.push(("effect_keys", Value::List(keys)));
            let tail = match c & 0xf {
                0..=2 => "bool",
                3 => "bool u32",
                4 => "bool u32 bool",
                _ => "bool u32 effect_loop=bool bool",
            };
            run(r, f, c, tail)?;
        }
        0x0702_5000 => {
            run(r, f, c, "bool f32 f32 f32")?;
            let n = r.count()?;
            r.floats(2 * n as usize)?;
        }
        0x0301_9000 => {
            let n = r.count()?;
            for _ in 0..n {
                run(r, f, c, "nodref u32 f32 f32")?;
            }
            if n > 0 {
                run(r, f, c, "f32 u32 bool*8")?;
            }
        }
        0x0702_e000 | 0x0702_d000 => {
            if r.u32()? == 0 {
                run(r, f, c, if c == 0x0702_e000 { "fid" } else { "nodref" })?;
            }
        }
        0x0a00_2001..=0x0a00_2003 => {
            run(r, f, c, "rect nodref")?;
            if c == 0x0a00_2003 {
                r.u32()?;
            }
            let n = match c {
                0x0a00_2001 => 2,
                _ => 4,
            };
            for k in 0..n {
                scene_object_buffer(r, c == 0x0a00_2003 && k == 0)?;
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Archive of the scene object buffer of a `CScene`.
fn scene_object_buffer(r: &mut Reader, mobils: bool) -> Result<(), String> {
    if mobils {
        let n = r.count()?;
        for _ in 0..n {
            r.mobil_ptr(true)?;
        }
    } else {
        r.u32()?;
        let n = r.count()?;
        for _ in 0..n {
            r.nodref()?;
        }
    }
    let m = r.count()?;
    for _ in 0..m {
        r.nodref()?;
        r.floats(12)?;
    }
    Ok(())
}

/// Local data of a `CGameControlCardGeneric` (texts of a card: strings, i18n strings, numbers).
pub fn card_local_data(r: &mut Reader, f: &mut F, a: u8) -> Result<(), String> {
    let c = 0x030b_d004;
    let v = if a > 0 { r.bytes(1)?[0] } else { 0 };
    if r.bool()? != 0 {
        run(r, f, c, "card_strings=string*3 card_texts=string*4")?;
        if v > 1 {
            run(r, f, c, "card_texts2=string*3")?;
        }
        run(r, f, c, "card_nats=u32*3 card_reals=f32*3")?;
    }
    Ok(())
}
