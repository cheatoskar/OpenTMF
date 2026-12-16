//! `samples_tail <replay>`: header and tail words of every ghost sample archive (format research).

use std::io::Read;

use tmf_replay::gbx::Container;

fn main() {
    let path = std::env::args().nth(1).unwrap();
    let c = Container::parse(&std::fs::read(path).unwrap()).unwrap();
    let b = &c.body;
    let w = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    for at in 0..b.len().saturating_sub(12) {
        if w(at) != 0x0303_F005 {
            continue;
        }
        let n = w(at + 8) as usize;
        if at + 12 + n > b.len() {
            continue;
        }
        let mut data = Vec::new();
        if flate2::read::ZlibDecoder::new(&b[at + 12..at + 12 + n]).read_to_end(&mut data).is_err() {
            continue;
        }
        let d = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
        println!("chunk at {at}: {} bytes decompressed", data.len());
        let head: Vec<String> = (0..6).map(|i| format!("{:#x}", d(i * 4))).collect();
        println!("  head {}", head.join(" "));
        let states = d(20) as usize;
        let tail = &data[24 + states..];
        let words: Vec<String> = tail.chunks(4).take(16).map(|x| format!("{:#x}", u32::from_le_bytes(x.try_into().unwrap_or([0; 4])))).collect();
        if std::env::args().nth(2).is_some() && states.is_multiple_of(61) {
            let f = |i: usize, o: usize| f32::from_le_bytes(data[24 + i * 61 + o..24 + i * 61 + o + 4].try_into().unwrap());
            for i in 0..states / 61 {
                println!("   s{i}: {:.1} {:.1} {:.1}", f(i, 0), f(i, 4), f(i, 8));
            }
        }
        println!("  states {states}, tail {} bytes: {}", tail.len(), words.join(" "));
    }
}
