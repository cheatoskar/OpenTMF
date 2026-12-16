//! Exploration tool: unpack the GBX body and store it; fetch the embedded challenge from replays.
//! Usage: gbx-explore <file> <output folder>

use tmf_lightmap::gbx::{Gbx, Reader, find_skippable};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = &args[1];
    let out = std::path::Path::new(&args[2]);
    std::fs::create_dir_all(out).unwrap();
    let bytes = std::fs::read(path).unwrap();
    let g = Gbx::parse(&bytes).unwrap();
    println!(
        "class {:08X}, nodes {}, ext. refs {}, body {} B",
        g.class_id,
        g.num_nodes,
        g.num_external_refs,
        g.body.len()
    );
    for h in &g.header_chunks {
        println!(
            "  header chunk {:08X} {} B heavy={}",
            h.id,
            h.data.len(),
            h.heavy
        );
    }
    std::fs::write(out.join("body.bin"), &g.body).unwrap();
    // replay: chunk 0x03093002 = embedded challenge (u32 size + GBX file)
    if g.class_id == 0x0309_3000 || g.class_id == 0x2403_F000 || g.class_id == 0x2407_E000 {
        let mut r = Reader::new(&g.body);
        // first chunk is usually 0x03093002
        let id = r.u32().unwrap();
        println!("first body chunk {id:08X}");
        if id == 0x0309_3002 {
            let n = r.u32().unwrap() as usize;
            let map = r.take(n).unwrap();
            std::fs::write(out.join("embedded.Challenge.Gbx"), map).unwrap();
            println!("challenge {n} B stored");
        }
    }
    for id in [0x0304_303D_u32, 0x0304_3030, 0x0304_3018] {
        if let Some(p) = find_skippable(&g.body, id) {
            println!("Chunk {id:08X}: {} B", p.len());
            std::fs::write(out.join(format!("chunk_{id:08X}.bin")), p).unwrap();
        }
    }
}
