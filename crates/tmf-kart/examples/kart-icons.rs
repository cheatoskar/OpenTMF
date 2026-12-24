//! `kart-icons <folder> [side]`: every picture as a PNG file, named like the word of the item.

use tmf_modes::items::Item;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(args.next().ok_or("folder?")?);
    let side: usize = args.next().map_or(Ok(256), |s| s.parse())?;
    std::fs::create_dir_all(&folder)?;
    for i in Item::ALL {
        let t = std::time::Instant::now();
        let pixels = tmf_kart::icon::of(i, side);
        println!("{} {:.1} ms, {} triangles", i.word(), t.elapsed().as_secs_f32() * 1000.0, tmf_kart::models::posed(i).0.len());
        let file = std::fs::File::create(folder.join(i.word()).with_extension("png"))?;
        let mut e = png::Encoder::new(file, side as u32, side as u32);
        e.set_color(png::ColorType::Rgba);
        e.write_header()?.write_image_data(&pixels)?;
    }
    Ok(())
}
