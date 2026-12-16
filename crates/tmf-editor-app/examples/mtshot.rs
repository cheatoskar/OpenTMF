//! `mtshot <out.png> [hide,ids,..] [frame]`: draws an original interface frame offscreen (layout checks).
//! Frame is `mt` (default, the MediaTracker) or a menu frame id such as `FramePaintVehicle`.
use tmf_editor_app::orig::{NOMINAL, OrigUi, icon_defaults};
use tmf_menu::scene::{self, Runtime};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).cloned().unwrap_or_else(|| "mtshot.png".into());
    let hide: Vec<String> = args.get(2).map(|s| s.split(',').filter(|x| !x.is_empty()).map(String::from).collect()).unwrap_or_default();
    let which = args.get(3).cloned().unwrap_or_else(|| "mt".into());
    let packs = tmf_paths::find_packs(None).ok_or("no packs")?;
    let mut orig = OrigUi::load(&packs, "de")?;
    for w in &orig.warnings {
        eprintln!("warning: {w}");
    }
    let root = if which == "mt" { orig.media_tracker.clone().ok_or("no media tracker frame")? } else { orig.set.frame(&which).ok_or("no such frame")?.clone() };
    let mut rt = Runtime::default();
    for h in hide {
        rt.hide(&h);
    }
    icon_defaults(&mut orig.set, &root, &mut rt);
    if std::env::var_os("TMF_DEBUG").is_some() {
        for id in ["ButtonFirstFrame", "ButtonAddClip", "ButtonCamResetDir"] {
            let it = root.find(id).unwrap();
            let st = scene::style_of(&orig.set.assets, it);
            eprintln!("{id}: style {:?} atlas {:?} idx {:?}", st.map(|s| s.name.clone()), st.and_then(|s| s.atlas.as_ref()).map(|a| (a.name.clone(), a.order.len(), a.icons.len())), it.field("button_16c"));
        }
        let mut icons: Vec<_> = rt.icons.iter().collect();
        icons.sort();
        eprintln!("{icons:?}");
    }
    let mut list = scene::draw_over_scene(&root, &orig.set.assets, &rt, NOMINAL.0, NOMINAL.1, &Default::default());
    list.textures = orig.set.textures.clone();
    list.clear = [0.12, 0.14, 0.18, 1.0];
    let gpu = tmf_menu::render::offscreen_gpu()?;
    let img = tmf_menu::render::render(&gpu, &list)?;
    tmf_menu::render::save_png(&img, std::path::Path::new(&out))?;
    println!("{} quads, {} textures -> {out}", list.quads.len(), list.textures.len());
    Ok(())
}
