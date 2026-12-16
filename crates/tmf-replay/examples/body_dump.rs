//! `body_dump <replay> [offset] [len]`: hex dump of the decompressed GBX body (format research).

use tmf_replay::gbx::Container;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&a[0]).unwrap();
    let c = Container::parse(&bytes).unwrap();
    let off: usize = a.get(1).map_or(0, |s| s.parse().unwrap());
    let len: usize = a.get(2).map_or(512, |s| s.parse().unwrap());
    println!("class {:08x} body {} bytes", c.class_id, c.body.len());
    let end = (off + len).min(c.body.len());
    for (i, ch) in c.body[off..end].chunks(16).enumerate() {
        let hex: Vec<String> = ch.iter().map(|b| format!("{b:02x}")).collect();
        let asc: String = ch.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }).collect();
        println!("{:06x}  {:<48} {asc}", off + i * 16, hex.join(" "));
    }
}
