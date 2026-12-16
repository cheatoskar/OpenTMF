//! Decodes pack files (body after a parser stop without further feedback) and prints them as hex.
//! `mood-probe [--fb class=value ...] <pack path>...`

use std::collections::HashMap;

use tmf_gbx::archive::{Options, read_archive_with};
use tmf_pak::PackSet;

fn main() {
    let mut opts = Options {
        decode_tail: true,
        ..Default::default()
    };
    let mut paths = Vec::new();
    let mut out_dir: Option<String> = None;
    let mut fb_at: Vec<(usize, u32)> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--fb" {
            let v = args.next().unwrap();
            let (c, f) = v.split_once('=').unwrap();
            opts.feedback_overrides.insert(
                u32::from_str_radix(c, 16).unwrap(),
                u32::from_str_radix(f, 16).unwrap(),
            );
        } else if a == "--fbat" {
            let v = args.next().unwrap();
            let (o, f) = v.split_once('=').unwrap();
            fb_at.push((usize::from_str_radix(o, 16).unwrap(), u32::from_str_radix(f, 16).unwrap()));
        } else if a == "--out" {
            out_dir = args.next();
        } else {
            paths.push(a);
        }
    }
    let _: &HashMap<u32, u32> = &opts.feedback_overrides;
    let set = PackSet::open(tmf_paths::find_packs(None).expect("packs folder")).expect("packs");
    for p in paths {
        let s = match set.open_stream(&p) {
            Ok(s) => s,
            Err(e) => {
                println!("=== {p}: {e}");
                continue;
            }
        };
        if !fb_at.is_empty() {
            let mut s = s;
            let mut pos = 0usize;
            let mut buf = Vec::new();
            for &(o, v) in &fb_at {
                let mut b = vec![0u8; o - pos];
                s.read(&mut b).unwrap();
                buf.extend_from_slice(&b);
                pos = o;
                s.feedback_u32(v);
            }
            let rest = s.finish().unwrap();
            for (i, ch) in rest[0x2f0.min(rest.len())..].chunks(16).enumerate() {
                let hex: Vec<String> = ch.iter().map(|b| format!("{b:02x}")).collect();
                println!("{:5x}: {}", 0x2f0 + i * 16, hex.join(" "));
            }
            continue;
        }
        let a = read_archive_with(s, &opts);
        let bytes = a.bytes.clone().or(a.unverified_bytes.clone()).unwrap_or_default();
        println!(
            "=== {p} class {:08x} size {} parsed {} complete {} stop {:?}",
            a.class_id(),
            a.size,
            a.parsed,
            a.complete,
            a.stop.as_ref().map(|s| s.message.clone())
        );
        for (i, r) in a.refs.refs.iter().enumerate() {
            println!("  ref {i}: node {} {:?}", r.node_index, a.refs.declared_path(r));
        }
        if let Some(d) = &out_dir {
            let name = p.replace(['\\', '/'], "_");
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(format!("{d}/{name}"), &bytes).unwrap();
        }
        for (i, ch) in bytes.chunks(16).enumerate() {
            let hex: Vec<String> = ch.iter().map(|b| format!("{b:02x}")).collect();
            let asc: String = ch
                .iter()
                .map(|&b| if (32..127).contains(&b) { b as char } else { '.' })
                .collect();
            println!("{:5x}: {:<48} {asc}", i * 16, hex.join(" "));
        }
    }
}
