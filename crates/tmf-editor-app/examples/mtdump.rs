//! `mtdump <frame path> [id]`: prints the control tree of an interface frame with absolute positions.
use tmf_menu::archive::{Library, Options, Value};
use tmf_menu::model::{self, Item, NodeRef};

fn show(it: &Item, depth: usize, max: usize) {
    let n = it.node.node().unwrap();
    let mut extra = String::new();
    let all = std::env::var_os("TMF_ALL_FIELDS").is_some();
    let keys: Vec<&str> = if all {
        n.fields.iter().map(|(k, _)| *k).collect()
    } else {
        vec!["box", "style_id", "text_id", "label", "substyle", "valign", "halign", "script", "quad_mode", "icon", "button_id", "text_size"]
    };
    for k in keys {
        if let Some(v) = n.get(k) {
            match v {
                Value::Floats(f) => extra += &format!(" {k}={f:?}"),
                Value::Str(s) if !s.is_empty() => extra += &format!(" {k}={s:?}"),
                Value::U32(u) => extra += &format!(" {k}={u}"),
                Value::Node(u) => extra += &format!(" {k}=#{u}"),
                Value::F32(x) => extra += &format!(" {k}={x}"),
                _ => {}
            }
        }
    }
    println!(
        "{}{} {:?} pos=({:.3},{:.3},{:.3}) sc=({:.2},{:.2}){extra}",
        "  ".repeat(depth),
        tmf_menu::classes::name(it.class),
        it.id.as_deref().unwrap_or(""),
        it.pos[0],
        it.pos[1],
        it.pos[2],
        it.scale[0],
        it.scale[1]
    );
    if depth < max {
        for c in &it.children {
            show(c, depth + 1, max);
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).cloned().unwrap_or_else(|| r"Interface\Mobil\Control\UIMediaTracker.Frame.Gbx".into());
    let max: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(99);
    let dir = tmf_paths::find_packs(None).ok_or("no packs")?;
    let packs = tmf_pak::PackSet::open(&dir)?;
    let mut lib = Library::new(&packs, Options::default());
    let root = if let Some(name) = path.strip_prefix("menu:") {
        let game = tmf_paths::game_dir_of(&dir);
        let set = tmf_menu::set::MenuSet::load(&packs, &game, "de")?;
        set.frame(name).ok_or("no such frame")?.clone()
    } else {
        let a = lib.load(&path)?;
        model::build(&mut lib, NodeRef { archive: a, index: 0 }).ok_or("build failed")?
    };
    match args.get(2).filter(|s| s.as_str() != "-") {
        Some(id) => show(root.find(id).ok_or("id not found")?, 0, max),
        None => show(&root, 0, max),
    }
    Ok(())
}
