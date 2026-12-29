//! `menu-demo --screenshot <png> [--screen main|solo|...] [--frame <id>] [--size 1920x1080]
//! [--lang de] [--focus <card id>]`: renders one screen of the original menus offscreen (no
//! window, no audio). `--frame` draws a raw frame without runtime values.

use std::collections::HashMap;
use std::path::PathBuf;

use tmf_menu::interact::MenuState;
use tmf_menu::render;
use tmf_menu::scene;
use tmf_menu::screens::{self, Screen};
use tmf_menu::set::MenuSet;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let arg = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let out = PathBuf::from(arg("--screenshot").ok_or_else(|| anyhow::anyhow!("usage: menu-demo --screenshot <png>"))?);
    let (w, h) = arg("--size")
        .and_then(|s| s.split_once('x').map(|(a, b)| (a.parse().ok(), b.parse().ok())))
        .and_then(|(a, b)| Some((a?, b?)))
        .unwrap_or((1920u32, 1080u32));
    let lang = arg("--lang").unwrap_or_else(|| "de".into());

    let dir = tmf_paths::find_packs(None).ok_or_else(|| anyhow::anyhow!("TrackMania Packs folder not found"))?;
    let packs = tmf_pak::PackSet::open(&dir)?;
    let game = tmf_paths::game_dir_of(&dir);
    let mut set = MenuSet::load(&packs, &game, &lang)?;
    for w in &set.warnings {
        eprintln!("{w}");
    }
    // `TMF_MENU_TINT=r,g,b` (0..1): tint of the still background, to see translucent quads over a bright scene.
    if let Ok(t) = std::env::var("TMF_MENU_TINT") {
        let v: Vec<f32> = t.split(',').filter_map(|c| c.trim().parse().ok()).collect();
        if let [r, g, b] = v[..] {
            set.assets.background_tint = [r, g, b, 1.0];
        }
    }
    if std::env::var_os("TMF_MENU_STYLES").is_some() {
        print_styles(&set);
    }
    let screen = match (arg("--frame"), arg("--screen")) {
        (Some(f), _) => Screen::new(&set, &f).ok_or_else(|| anyhow::anyhow!("frame {f} not found"))?,
        (None, s) => screens::by_name(&mut set, &packs, &game, s.as_deref().unwrap_or("main"))
            .ok_or_else(|| anyhow::anyhow!("unknown screen; frames: {:?}", set.frame_ids().collect::<Vec<_>>()))?,
    };
    let mut screen = screen;
    // `--front <title> [--front-text <t>] [--front-card <a|b>] [--front-picture <jpg>] [--front-points <a|b#c|d>]`: a page in the middle of the main menu.
    if let Some(title) = arg("--front") {
        let picture = arg("--front-picture").and_then(|p| std::fs::read(p).ok()).and_then(|b| screens::front_picture(&b, [640, 360])).map(|i| set.add_texture(i));
        let card = arg("--front-card").and_then(|c| c.split_once('|').map(|(a, b)| [a.to_string(), b.to_string()]));
        let text = arg("--front-text").unwrap_or_default().replace("\\n", "\n");
        let mut page = screens::FrontPage { title, picture, text, card, ..Default::default() };
        // Points as `heading|text`, separated by `#`.
        if let Some(p) = arg("--front-points") {
            let points: Vec<_> = p.split('#').filter_map(|p| p.split_once('|')).map(|(a, b)| (a.to_string(), b.to_string())).collect();
            page = screens::front_pages(&set, &page, &points, [w, h]).into_iter().next().unwrap_or(page);
        }
        println!("fits: {}", screens::front_fits(&set, &page, [w, h]));
        screen.front(&page, w as f32 / h as f32);
    }
    if let Some(f) = arg("--grey") {
        screen.grey_unavailable(&f);
    }
    // `TMF_MENU_STYLE=<name>`: the text states of a style (colour per state).
    if let Ok(n) = std::env::var("TMF_MENU_STYLE") {
        match set.assets.styles.get(&n) {
            Some(st) => println!("style {n}: size {:?} text states {:?}", st.text_size, st.text.iter().map(|t| t.color).collect::<Vec<_>>()),
            None => println!("style {n}: none"),
        }
        // `TMF_MENU_ICON=<icon>`: shading and the mean colour of the icon's normal cell in the style's atlas.
        if let (Ok(icon), Some(atlas)) = (std::env::var("TMF_MENU_ICON"), set.assets.styles.get(&n).and_then(|s| s.atlas.clone())) {
            if let (Some(i), Some(tex)) = (atlas.icons.get(&icon), atlas.texture.and_then(|t| set.textures.get(t))) {
                let cell = i.cell(0).unwrap_or(0);
                let uv = atlas.cell_uv(cell);
                let (x0, x1) = ((uv[0] * tex.width as f32) as usize, (uv[2] * tex.width as f32) as usize);
                let (y0, y1) = ((uv[1] * tex.height as f32) as usize, (uv[3] * tex.height as f32) as usize);
                let mut sum = [0u64; 4];
                let mut count = 0u64;
                for y in y0..y1.min(tex.height as usize) {
                    for x in x0..x1.min(tex.width as usize) {
                        let p = (y * tex.width as usize + x) * 4;
                        for k in 0..4 {
                            sum[k] += u64::from(tex.pixels[p + k]);
                        }
                        count += 1;
                    }
                }
                let m: Vec<u64> = sum.iter().map(|v| v / count.max(1)).collect();
                let cp = (((y0 + y1) / 2) * tex.width as usize + (x0 + x1) / 2) * 4;
                println!("centre rgba {:?}", &tex.pixels[cp..cp + 4]);
                println!("icon {icon}: shading {:?}, cell {cell}, texels {count}, mean rgba {m:?}", atlas.shading);
            }
        }
    }
    // `TMF_MENU_ATLAS=<style>=<png>`: the style's atlas texture as loaded (v as in the image).
    if let Some((n, p)) = std::env::var("TMF_MENU_ATLAS").ok().as_deref().and_then(|v| v.split_once('='))
        && let Some(tex) = set.assets.styles.get(n).and_then(|s| s.atlas.clone()).and_then(|a| a.texture).and_then(|t| set.textures.get(t))
    {
        render::save_png(tex, std::path::Path::new(p)).map_err(anyhow::Error::msg)?;
    }
    // `TMF_MENU_BAR_ATLAS=<style>=<png>`: the same for a slider style's bar atlas, with its icon names.
    if let Some((n, p)) = std::env::var("TMF_MENU_BAR_ATLAS").ok().as_deref().and_then(|v| v.split_once('='))
        && let Some(a) = set.assets.styles.get(n).and_then(|s| s.bar_atlas.clone())
    {
        let mut icons: Vec<_> = a.icons.iter().map(|(n, i)| format!("{n}={:?}/{:?}", i.cells.map(|c| c as i32), i.border)).collect();
        icons.sort();
        println!("bar atlas {} {}x{}: {}", a.name, a.columns, a.rows, icons.join(" "));
        if let Some(tex) = a.texture.and_then(|t| set.textures.get(t)) {
            render::save_png(tex, std::path::Path::new(p)).map_err(anyhow::Error::msg)?;
        }
    }
    // `TMF_MENU_TREE=1`: the screen's controls with class, position and kind of content.
    if std::env::var_os("TMF_MENU_TREE").is_some() {
        fn dump(it: &tmf_menu::model::Item, depth: usize) {
            let g = scene::geometry(it).map(|(c, h)| format!("c=({:.3},{:.3}) half=({:.3},{:.3})", c[0], c[1], h[0], h[1])).unwrap_or_default();
            let f = |k: &str| it.field(k).map(|v| format!(" {k}={v:?}")).unwrap_or_default();
            println!("{}{:08x} {:?} z={:.3} {g}{}{}{}", "  ".repeat(depth), it.class, it.id, it.pos[2], f("style_id"), f("substyle"), f("button_id"));
            let wanted = std::env::var("TMF_MENU_TREE").unwrap_or_default();
            let all = it.id.as_deref().is_some_and(|i| wanted.len() > 1 && i.contains(wanted.as_str()));
            if all || it.class == tmf_menu::classes::CCONTROL_LIST {
                if let Some(n) = it.node.node() {
                    for (k, v) in &n.fields {
                        println!("{}  . {k} = {v:?}", "  ".repeat(depth));
                    }
                }
            }
            for c in &it.children {
                dump(c, depth + 1);
            }
        }
        dump(&screen.root, 0);
    }
    // Activatable controls of the screen (for the button inventory of the docs).
    if std::env::var_os("TMF_MENU_TARGETS").is_some() {
        for t in tmf_menu::interact::targets(&screen.root, &screen.runtime) {
            let vp = scene::Viewport::new(w, h);
            let (p0, p1) = (vp.px(t.rect[2], t.rect[3]), vp.px(t.rect[0], t.rect[1]));
            println!("target {}{} px x {:.0}..{:.0} y {:.0}..{:.0}", t.id, if t.enabled { "" } else { " (grey)" }, p0[0], p1[0], p0[1], p1[1]);
        }
    }
    if let Ok(ids) = std::env::var("TMF_MENU_SELECT") {
        screen.runtime.selected.extend(ids.split(',').map(String::from));
    }
    let mut visuals = HashMap::new();
    if let Some(card) = arg("--focus").or_else(|| screen.runtime.focus.clone()) {
        let mut st = MenuState::with_runtime(&screen.root, &screen.runtime);
        st.focus_id(&card);
        visuals = st.visuals();
    }
    let mut list = scene::draw_with(&screen.root, &set.assets, &screen.runtime, w, h, &visuals);
    list.textures = set.textures.clone();
    let gpu = render::offscreen_gpu().map_err(anyhow::Error::msg)?;
    let img = render::render(&gpu, &list).map_err(anyhow::Error::msg)?;
    render::save_png(&img, &out).map_err(anyhow::Error::msg)?;
    println!("{} quads, {} textures, {} -> {}", list.quads.len(), list.textures.len(), gpu.adapter, out.display());
    Ok(())
}

fn print_styles(set: &MenuSet) {
    let mut names: Vec<_> = set.assets.styles.styles.iter().collect();
    names.sort_by_key(|(k, _)| k.as_str());
    for (k, st) in names {
        let a = st.atlas.as_ref().map(|a| (a.name.clone(), a.columns, a.rows, a.icons.len(), a.texture, a.shading));
        eprintln!("style {k}: size {:?} width {:?} text {:?} atlas {a:?}", st.text_size, st.text_width, st.text);
        if let Some(at) = &st.atlas {
            let mut icons: Vec<_> = at.icons.iter().map(|(n, i)| format!("{n}={:?}/{:?}", i.cells.map(|c| c as i32), i.border)).collect();
            icons.sort();
            eprintln!("  icons {}", icons.join(" "));
        }
    }
}
