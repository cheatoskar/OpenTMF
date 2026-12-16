//! `menu-dump <path> [--tree] [--feedback cls=val,..] [--probe cls]`: read a menu GBX and print
//! how far the reader got, the node tree, or probe a class's feedback value.

use std::collections::HashMap;

use tmf_menu::archive::{self, Archive, Options, Value};
use tmf_menu::classes;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--letters") {
        // --letters <font path> <codes..>: print SLetter records.
        let dir = tmf_paths::find_packs(None).ok_or_else(|| anyhow::anyhow!("no packs"))?;
        let packs = tmf_pak::PackSet::open(dir)?;
        let a = archive::read(&packs, &args[2], &Options::default()).map_err(anyhow::Error::msg)?;
        let n = a.root().unwrap();
        for (k, v) in &n.fields {
            if !matches!(v, Value::Bytes(_) | Value::List(_)) {
                eprintln!("{k} = {v:?}");
            }
        }
        if let Some(Value::Bytes(b)) = n.get("font_colors") {
            for rec in b.chunks(16).take(40) {
                let w: Vec<String> = rec.chunks(4).map(|x| format!("{:08x}", u32::from_le_bytes(x.try_into().unwrap()))).collect();
                eprintln!("font_colors {}", w.join(" "));
            }
            eprintln!("font_colors: {} records", b.len() / 16);
        }
        if let Some(Value::Bytes(b)) = n.get("letters") {
            for rec in b.chunks(32) {
                let code = u32::from_le_bytes(rec[0..4].try_into()?);
                if args[3..].iter().any(|c| u32::from_str_radix(c, 16).ok() == Some(code)) || args.len() == 3 && code < 0x30 {
                    let f: Vec<f32> = (0..4).map(|k| f32::from_le_bytes(rec[4 + 4 * k..8 + 4 * k].try_into().unwrap())).collect();
                    let h: Vec<i16> = (0..6).map(|k| i16::from_le_bytes(rec[20 + 2 * k..22 + 2 * k].try_into().unwrap())).collect();
                    println!("{code:04x} uv={f:?} rest={h:?}");
                }
            }
        }
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--raw") {
        // --raw <pack path>: print a non-GBX pack file (shader sources) to stdout.
        let dir = tmf_paths::find_packs(None).ok_or_else(|| anyhow::anyhow!("no packs"))?;
        let packs = tmf_pak::PackSet::open(dir)?;
        let loc = archive::locate(&packs, &args[2]).ok_or_else(|| anyhow::anyhow!("not found"))?;
        let bytes = packs.read_located(&loc)?;
        println!("{}", String::from_utf8_lossy(&bytes));
        return Ok(());
    }
    #[cfg(feature = "render")]
    if args.get(1).map(String::as_str) == Some("--image") {
        // --image <file> <out.png>: decode a DDS/TGA (loose file) to PNG.
        let bytes = std::fs::read(&args[2])?;
        let img = tmf_gbx::image::decode_image(&bytes)?;
        let rgba = tmf_menu::texture::to_rgba(&img).ok_or_else(|| anyhow::anyhow!("format"))?;
        println!("{}x{} {:?}", rgba.width, rgba.height, img.format);
        tmf_menu::render::save_png(&rgba, std::path::Path::new(&args[3])).map_err(anyhow::Error::msg)?;
        return Ok(());
    }
    let path = args.get(1).cloned().unwrap_or_else(|| r"Menu\Menu\TrackManiaUnited.Menu.Gbx".into());
    let dir = tmf_paths::find_packs(None).ok_or_else(|| anyhow::anyhow!("TrackMania Packs folder not found"))?;
    let packs = tmf_pak::PackSet::open(dir)?;
    let mut opts = Options::default();
    let mut tree = false;
    let mut probe = None;
    let mut hex: Option<(usize, usize)> = None;
    let mut bytes: Option<(usize, usize)> = None;
    let mut trace = 0usize;
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--tree" => tree = true,
            "--log-feedback" => opts.log_feedback = true,
            "--trace" => {
                i += 1;
                trace = args[i].parse()?;
            }
            "--bytes" => {
                bytes = Some((args[i + 1].parse()?, args[i + 2].parse()?));
                i += 2;
            }
            "--hex" => {
                hex = Some((args[i + 1].parse()?, args[i + 2].parse()?));
                i += 2;
            }
            "--feedback" => {
                i += 1;
                for kv in args[i].split(',') {
                    let (k, v) = kv.split_once('=').unwrap_or((kv, "0"));
                    opts.feedback.insert(u32::from_str_radix(k, 16)?, u32::from_str_radix(v, 16)?);
                }
            }
            "--probe" => {
                i += 1;
                probe = Some(u32::from_str_radix(&args[i], 16)?);
            }
            _ => {}
        }
        i += 1;
    }
    if args.iter().any(|a| a == "--layout") {
        let want = args.iter().position(|a| a == "--layout").and_then(|i| args.get(i + 1)).cloned();
        let mut lib = archive::Library::new(&packs, opts.clone());
        let a = lib.load(&path).map_err(anyhow::Error::msg)?;
        let frames: Vec<u32> = a
            .root()
            .and_then(|n| n.get("frames"))
            .and_then(Value::as_list)
            .map(|l| l.iter().filter_map(Value::as_node).collect())
            .unwrap_or_default();
        for f in frames {
            let Some(item) = tmf_menu::model::build(&mut lib, tmf_menu::model::NodeRef { archive: a.clone(), index: f }) else {
                continue;
            };
            if want.as_deref().is_some_and(|w| item.id.as_deref() != Some(w)) {
                println!("frame {:?}", item.id);
                continue;
            }
            print_item(&item, 0);
        }
        return Ok(());
    }
    if path == "--find" {
        // --find <text>: pack paths (plain names where known) containing text, with class.
        let q = args.get(2).cloned().unwrap_or_default().to_ascii_lowercase();
        let catalog = tmf_gbx::PathCatalog::build(&packs);
        let mut hits: Vec<String> = packs
            .list()
            .iter()
            .map(|e| (catalog.plain_path(e.file_ref).unwrap_or(e.path).to_string(), e.class_id))
            .filter(|(p, _)| p.to_ascii_lowercase().contains(&q))
            .map(|(p, c)| format!("{p} ({})", classes::name(c)))
            .collect();
        hits.sort();
        hits.dedup();
        for h in hits {
            println!("{h}");
        }
        return Ok(());
    }
    if path == "--all" {
        let filter = args.get(2).cloned().unwrap_or_default().to_ascii_lowercase();
        // Hashed files are read under their plain name where the catalog knows it: relative refs
        // are resolved from the plain path, as in the game.
        let catalog = tmf_gbx::PathCatalog::build(&packs);
        let mut files: Vec<(String, u32)> = packs
            .list()
            .iter()
            .filter(|e| {
                let p = e.path.to_ascii_lowercase();
                (p.starts_with("menu\\") || p.starts_with("menuforever\\")) && p.contains(&filter)
            })
            .map(|e| (catalog.plain_path(e.file_ref).unwrap_or(e.path).to_string(), e.class_id))
            .collect();
        files.sort();
        files.dedup();
        let (mut done, mut bytes, mut total) = (0, 0usize, 0usize);
        let mut stops: HashMap<String, usize> = HashMap::new();
        for (f, cls) in &files {
            match archive::read(&packs, f, &opts) {
                Ok(a) => {
                    total += a.size;
                    bytes += if a.complete() { a.size } else { a.parsed };
                    if a.complete() {
                        done += 1;
                        println!("OK   {f} ({}) {}", classes::name(*cls), a.size);
                    } else {
                        let m = a.stop.as_ref().map(|s| s.message.clone()).unwrap_or_default();
                        let key: String = m.split(" at ").next().unwrap_or("").chars().take(60).collect();
                        *stops.entry(key).or_default() += 1;
                        println!("STOP {f} ({}) {} of {}: {m:.150}", classes::name(*cls), a.parsed, a.size);
                    }
                }
                Err(e) => println!("ERR  {f}: {e}"),
            }
        }
        println!(
            "{done} of {} files complete; {bytes} of {total} bytes ({:.1} %)",
            files.len(),
            100.0 * bytes as f64 / total.max(1) as f64
        );
        let mut sv: Vec<_> = stops.into_iter().collect();
        sv.sort_by_key(|x| std::cmp::Reverse(x.1));
        for (k, n) in sv.iter().take(25) {
            println!("  {n:4} {k}");
        }
        return Ok(());
    }
    if let Ok(spec) = std::env::var("TMF_BRUTE2") {
        // TMF_BRUTE2=<class1>,<class2>,<threshold>: every pair of class ids as their feedback.
        let p: Vec<&str> = spec.split(',').collect();
        let (c1, c2) = (u32::from_str_radix(p[0], 16)?, u32::from_str_radix(p[1], 16)?);
        let thr: usize = p[2].parse()?;
        let ids: Vec<u32> = classes::all_ids().chain([0]).collect();
        for &a in &ids {
            for &b in &ids {
                let mut o = opts.clone();
                o.feedback.insert(c1, a);
                o.feedback.insert(c2, b);
                let ar = archive::read(&packs, &path, &o).map_err(anyhow::Error::msg)?;
                if ar.parsed > thr {
                    println!("{a:08x} {b:08x} parsed {} {}", ar.parsed, ar.stop.map(|s| s.message).unwrap_or_default());
                }
            }
        }
        return Ok(());
    }
    if let Ok(spec) = std::env::var("TMF_BRUTE") {
        // TMF_BRUTE=<class>:<offset>:<len>: try every effective feedback value for <class>
        // (only bits 0x55 of each byte matter) and print printable results at offset.
        let p: Vec<&str> = spec.split(':').collect();
        let class = u32::from_str_radix(p[0], 16)?;
        let (off, len): (usize, usize) = (p[1].parse()?, p[2].parse()?);
        for k in 0..65536u32 {
            let mut v = 0u32;
            for bit in 0..16 {
                if k & (1 << bit) != 0 {
                    v |= 1 << (2 * bit);
                }
            }
            let mut o = opts.clone();
            if std::env::var("TMF_BRUTE_END").is_ok() {
                o.end_feedback = Some(v);
            } else if std::env::var("TMF_BRUTE_EXTRA").is_ok() {
                o.extra_feedback.insert(class, v);
            } else if std::env::var("TMF_BRUTE_PARENT").is_ok() {
                for c in classes::all_ids() {
                    if classes::feedback(c) == Some(class) && !o.feedback.contains_key(&c) {
                        o.feedback.insert(c, v);
                    }
                }
            } else {
                o.feedback.insert(class, v);
            }
            let a = archive::read(&packs, &path, &o).map_err(anyhow::Error::msg)?;
            if off == 0 {
                if a.parsed > len {
                    println!("{v:08x} parsed {} {}", a.parsed, a.stop.map(|s| s.message).unwrap_or_default());
                }
                continue;
            }
            if a.data.len() >= off + len {
                let b = &a.data[off..off + len];
                let ok2 = match (p.get(3), p.get(4)) {
                    (Some(o2), Some(l2)) => {
                        let (o2, l2): (usize, usize) = (o2.parse()?, l2.parse()?);
                        a.data.len() >= o2 + l2 && a.data[o2..o2 + l2].iter().all(|c| c.is_ascii_alphanumeric())
                    }
                    _ => true,
                };
                if ok2 && b.iter().all(|c| c.is_ascii_alphanumeric()) {
                    println!("{v:08x} {} parsed {}", String::from_utf8_lossy(b), a.parsed);
                }
            }
        }
        return Ok(());
    }
    if let Some(class) = probe {
        let mut cands: Vec<u32> = vec![0];
        let mut c = class;
        while let Some(p) = classes::parent(c) {
            cands.push(p);
            c = p;
        }
        if std::env::var("TMF_PROBE_ALL").is_ok() {
            cands.extend(classes::all_ids());
        }
        cands.extend([class, 0x0100_1000, 0x0701_6000, 0x0700_2000, 0x0700_1000, 0x0a01_2000, 0x0a01_1000, 0x0a00_5000, 0x0703_1000]);
        let mut res = Vec::new();
        for v in cands {
            let mut o = opts.clone();
            if std::env::var("TMF_BRUTE_EXTRA").is_ok() {
                o.extra_feedback.insert(class, v);
            } else if std::env::var("TMF_BRUTE_PARENT").is_ok() {
                for c in classes::all_ids() {
                    if classes::feedback(c) == Some(class) && !o.feedback.contains_key(&c) {
                        o.feedback.insert(c, v);
                    }
                }
            } else {
                o.feedback.insert(class, v);
            }
            let a = archive::read(&packs, &path, &o).map_err(anyhow::Error::msg)?;
            res.push((a.parsed, v, a.stop.map(|s| s.message).unwrap_or_default()));
        }
        res.sort_by_key(|x| std::cmp::Reverse(x.0));
        for (p, v, m) in res {
            println!("{v:08x} {:28} parsed {p:7} {m}", classes::name(v));
        }
        return Ok(());
    }
    let t = std::time::Instant::now();
    let a = archive::read(&packs, &path, &opts).map_err(anyhow::Error::msg)?;
    println!(
        "{} ({}) {} of {} bytes, {} nodes, {:.1} ms, unknown feedback: {:?}",
        a.path,
        classes::name(a.class),
        a.parsed,
        a.size,
        a.nodes.len(),
        t.elapsed().as_secs_f64() * 1000.0,
        a.unknown_feedback.iter().map(|c| classes::name(*c)).collect::<Vec<_>>()
    );
    if let Some(s) = &a.stop {
        println!("STOP: {s}");
    }
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for n in a.nodes.values() {
        *counts.entry(n.class).or_default() += 1;
    }
    let mut cv: Vec<_> = counts.into_iter().collect();
    cv.sort_by_key(|x| std::cmp::Reverse(x.1));
    for (c, n) in cv {
        println!("  {n:5} {}", classes::name(c));
    }
    if tree {
        print_node(&a, 0, 0);
    }
    for (off, node, chunk) in a.trace.iter().rev().take(trace).rev() {
        println!("  @{off:7} #{node:<4} {chunk:08x}");
    }
    if let Some((off, len)) = bytes {
        let end = (off + len).min(a.data.len());
        for (k, line) in a.data[off.min(end)..end].chunks(16).enumerate() {
            let hx: Vec<String> = line.iter().map(|b| format!("{b:02x}")).collect();
            let txt: String = line.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
            println!("  {:7} {:48} {txt}", off + k * 16, hx.join(" "));
        }
    }
    if let Some((off, len)) = hex {
        let end = (off + len).min(a.data.len());
        for (k, w) in a.data[off.min(end)..end].chunks(4).enumerate() {
            let v = w.iter().rev().fold(0u32, |acc, b| (acc << 8) | *b as u32);
            let f = f32::from_bits(v);
            let txt: String = w.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
            println!("  {:7} {v:08x} {f:>14.6e} {txt}", off + k * 4);
        }
    }
    Ok(())
}

fn print_node(a: &Archive, idx: u32, depth: usize) {
    let pad = "  ".repeat(depth);
    if let Some(p) = a.external.get(&idx) {
        println!("{pad}#{idx} -> {p}");
        return;
    }
    let Some(n) = a.node(idx) else {
        println!("{pad}#{idx} ?");
        return;
    };
    let mut line = format!("{pad}#{idx} {}", classes::name(n.class));
    for (k, v) in &n.fields {
        match v {
            Value::Node(_) => {}
            Value::List(l) => {
                if !l.iter().any(|x| matches!(x, Value::Node(_) | Value::Struct(_))) {
                    line += &format!(" {k}={l:?}");
                }
            }
            Value::Floats(fl) => line += &format!(" {k}={fl:?}"),
            Value::Str(s) => line += &format!(" {k}={s:?}"),
            Value::U32(u) => line += &format!(" {k}={u}"),
            Value::Bytes(b) => {
                line += &format!(" {k}=[{} bytes:", b.len());
                for w in b.chunks(4).take(48) {
                    line += &format!(" {}", w.iter().map(|x| format!("{x:02x}")).collect::<String>());
                }
                line += "]";
            }
            Value::F32(x) => line += &format!(" {k}={x}"),
            _ => {}
        }
    }
    println!("{line}");
    for (k, v) in &n.fields {
        match v {
            Value::Node(c) if *c != u32::MAX && depth < 40 => {
                println!("{pad}  .{k}:");
                print_node(a, *c, depth + 2);
            }
            Value::List(l) => {
                for item in l {
                    match item {
                        Value::Node(c) if *c != u32::MAX => print_node(a, *c, depth + 1),
                        Value::Struct(_) => {
                            if let Some(c) = item.field("node").and_then(Value::as_node) {
                                let loc = item.field("location").and_then(Value::as_floats).map(|l| &l[9..12]);
                                println!("{pad}  child at {loc:?}:");
                                print_node(a, c, depth + 2);
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn print_item(it: &tmf_menu::model::Item, depth: usize) {
    let pad = "  ".repeat(depth);
    let n = it.node.node().unwrap();
    let mut extra = String::new();
    if std::env::var_os("TMF_ALL_FIELDS").is_some() {
        for (k, v) in &n.fields {
            match v {
                Value::Floats(f) => extra += &format!(" {k}={f:?}"),
                Value::Str(s) => extra += &format!(" {k}={s:?}"),
                Value::U32(u) => extra += &format!(" {k}={u}"),
                Value::F32(x) => extra += &format!(" {k}={x}"),
                Value::Node(x) => extra += &format!(" {k}=#{x}"),
                _ => {}
            }
        }
    }
    for k in ["box", "size", "valign", "halign", "style_id", "label", "text_id", "substyle", "quad_mode", "quad_uv", "text_max_width", "text_124", "text_128"] {
        if let Some(v) = n.get(k) {
            match v {
                Value::Floats(f) => extra += &format!(" {k}={f:?}"),
                Value::Str(s) => extra += &format!(" {k}={s:?}"),
                Value::U32(u) => extra += &format!(" {k}={u}"),
                Value::F32(x) => extra += &format!(" {k}={x}"),
                Value::Node(x) => extra += &format!(" {k}=#{x}"),
                _ => {}
            }
        }
    }
    println!(
        "{pad}{} {:?} pos=({:.3},{:.3},{:.3}) sc=({:.2},{:.2}){extra}",
        classes::name(it.class),
        it.id.as_deref().unwrap_or(""),
        it.pos[0],
        it.pos[1],
        it.pos[2],
        it.scale[0],
        it.scale[1]
    );
    if let Some(g) = &it.grid {
        println!("{pad}  grid {g:?}");
    }
    if let Some(t) = &it.template {
        println!("{pad}  template:");
        print_item(t, depth + 2);
    }
    for c in &it.children {
        print_item(c, depth + 1);
    }
}
