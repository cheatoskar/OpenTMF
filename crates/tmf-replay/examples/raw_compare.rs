//! `raw_compare <file1> [file2 ...]`: dumps every container, header, body and ghost field with raw flags.

use std::io::Read;
use tmf_replay::gbx::{Container, FACADE, Reader, SKIP, normalize_class};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

fn dump_lookback(r: &mut Reader<'_>, started: &mut bool, names: &mut Vec<String>) -> String {
    let mut prefix = String::new();
    if !*started {
        let v = r.u32().unwrap();
        *started = true;
        prefix = format!("[lb_v={v}] ");
    }
    let raw = r.u32().unwrap();
    if raw == 0xFFFF_FFFF {
        format!("{prefix}Empty(0xffffffff)")
    } else if raw & 0xC000_0000 == 0 {
        format!("{prefix}Num({raw:#x})")
    } else {
        let flag = raw & 0xC000_0000;
        let idx = raw & 0x3FFF_FFFF;
        if idx == 0 {
            let s = r.string().unwrap();
            names.push(s.clone());
            format!("{prefix}New(flag={flag:#010x}, idx={}, {:?})", names.len(), s)
        } else {
            let s = names.get(idx as usize - 1).cloned().unwrap_or_else(|| "?".into());
            format!("{prefix}Ref(flag={flag:#010x}, idx={idx}, {:?})", s)
        }
    }
}

fn dump_file(path: &str) {
    println!("================================================================");
    println!("FILE: {path}");
    let bytes = std::fs::read(path).unwrap();
    println!("total_bytes={}", bytes.len());
    let c = Container::parse(&bytes).unwrap();
    let mut hr = Reader::new(&bytes);
    let magic = std::str::from_utf8(hr.take(3).unwrap()).unwrap();
    let ver = hr.u16().unwrap();
    let fmt = std::str::from_utf8(hr.take(4).unwrap()).unwrap();
    let raw_class = hr.u32().unwrap();
    let ud_len = hr.u32().unwrap();
    println!("header: magic={magic} ver={ver} fmt={fmt} raw_class={raw_class:#010x} (norm={:#010x}) ud_len={ud_len} num_nodes={} header_chunks={}", normalize_class(raw_class), c.num_nodes, c.header_chunks.len());
    for h in &c.header_chunks {
        println!("  hchunk id={:#010x} heavy={} len={}", h.id, h.heavy, h.data.len());
        if normalize_class(h.id) == 0x0309_3000 {
            let mut r = Reader::new(&h.data);
            let v = r.u32().unwrap();
            let mut st = false;
            let mut names = Vec::new();
            let id1 = dump_lookback(&mut r, &mut st, &mut names);
            let id2 = dump_lookback(&mut r, &mut st, &mut names);
            let id3 = dump_lookback(&mut r, &mut st, &mut names);
            let time = r.u32().unwrap();
            let nick = r.string().unwrap();
            let login = if v >= 6 { r.string().unwrap() } else { String::new() };
            let rest = r.remaining();
            println!("    v={v} map=({id1}, {id2}, {id3}) time={time:#x} ({time}) nick={nick:?} (bytes={}) login={login:?} rest={rest}", hex(nick.as_bytes()));
        } else if normalize_class(h.id) == 0x0309_3001 {
            let mut r = Reader::new(&h.data);
            let s = r.string().unwrap();
            println!("    xml={s:?} rest={}", r.remaining());
        } else {
            println!("    raw={}", hex(&h.data));
        }
    }

    let mut r = Reader::new(&c.body);
    loop {
        let raw_id = r.u32().unwrap();
        let id = normalize_class(raw_id);
        if id == 0x0309_3002 {
            let n = r.u32().unwrap() as usize;
            let ch = r.take(n).unwrap();
            let mut cr = Reader::new(ch);
            let _ = cr.take(3);
            let cv = cr.u16().unwrap_or(0);
            let cf = String::from_utf8_lossy(cr.take(4).unwrap_or(b"????")).to_string();
            let cc = cr.u32().unwrap_or(0);
            println!("  body chunk {raw_id:#010x} (norm {id:#010x}): embedded_challenge len={n} (ver={cv} fmt={cf} class={cc:#010x})");
        } else if id == 0x0309_3014 {
            let ver = r.u32().unwrap();
            let cnt = r.u32().unwrap();
            println!("  body chunk {raw_id:#010x}: ghost_list ver={ver} count={cnt}");
            let mut st = false;
            let mut names = Vec::new();
            for gi in 0..cnt {
                let node = r.u32().unwrap();
                let gclass = r.u32().unwrap();
                println!("    ghost[{gi}] node={node} raw_class={gclass:#010x}");
                loop {
                    let gcid_raw = r.u32().unwrap();
                    if gcid_raw == FACADE {
                        println!("      FACADE01");
                        break;
                    }
                    let gcid = normalize_class(gcid_raw);
                    match gcid {
                        0x0303_F005 => {
                            let uncomp = r.u32().unwrap();
                            let comp = r.u32().unwrap() as usize;
                            let z = r.take(comp).unwrap();
                            let mut data = Vec::new();
                            flate2::read::ZlibDecoder::new(z).read_to_end(&mut data).unwrap();
                            let mut sr = Reader::new(&data);
                            let sc = sr.u32().unwrap();
                            let s1 = sr.u32().unwrap();
                            let s2 = sr.u32().unwrap();
                            let per = sr.u32().unwrap();
                            let sv = sr.u32().unwrap();
                            let slen = sr.u32().unwrap() as usize;
                            sr.take(slen).unwrap();
                            let tcnt = sr.u32().unwrap();
                            let tfirst = if slen > 0 { sr.u32().unwrap() } else { 0 };
                            let ssize = if slen > 0 { sr.u32().unwrap() } else { 0 };
                            println!("      {gcid_raw:#010x} samples: uncomp={uncomp} comp={comp} zlib_hdr={:02x}{:02x} | cls={sc:#010x} f1={s1} enc={s2} per={per} sv={sv} slen={slen} cnt={tcnt} first={tfirst} sz={ssize} tail_rem={}", z[0], z[1], sr.remaining());
                        }
                        0x0309_2005 | 0x0309_2008 | 0x0309_200A | 0x0309_2014 => {
                            let tag = r.u32().unwrap();
                            let n = r.u32().unwrap() as usize;
                            let p = r.take(n).unwrap();
                            let val = if n == 4 { u32::from_le_bytes(p.try_into().unwrap()) } else { 0 };
                            println!("      {gcid_raw:#010x} SKIP({tag:#x}) len={n}: {val} ({val:#x}) [{}]", hex(p));
                        }
                        0x0309_2009 | 0x0309_2013 => {
                            let tag = r.u32().unwrap();
                            let n = r.u32().unwrap() as usize;
                            let p = r.take(n).unwrap();
                            println!("      {gcid_raw:#010x} SKIP({tag:#x}) len={n}: [{}]", hex(p));
                        }
                        0x0309_200B => {
                            let tag = r.u32().unwrap();
                            let n = r.u32().unwrap() as usize;
                            let p = r.take(n).unwrap();
                            let mut cr = Reader::new(p);
                            let cn = cr.u32().unwrap();
                            let mut cps = Vec::new();
                            for _ in 0..cn {
                                cps.push((cr.u32().unwrap(), cr.u32().unwrap()));
                            }
                            println!("      {gcid_raw:#010x} SKIP({tag:#x}) cps({cn})={cps:?}");
                        }
                        0x0309_200C => {
                            let v = r.u32().unwrap();
                            println!("      {gcid_raw:#010x} u32={v} ({v:#x})");
                        }
                        0x0309_200E | 0x0309_2010 | 0x0309_2015 => {
                            let lb = dump_lookback(&mut r, &mut st, &mut names);
                            println!("      {gcid_raw:#010x} {lb}");
                        }
                        0x0309_200F => {
                            let s = r.string().unwrap();
                            println!("      {gcid_raw:#010x} str={s:?}");
                        }
                        0x0309_2012 => {
                            let p = r.take(20).unwrap();
                            println!("      {gcid_raw:#010x} sig=[{}]", hex(p));
                        }
                        0x0309_2017 => {
                            let tag = r.u32().unwrap();
                            let n = r.u32().unwrap() as usize;
                            let p = r.take(n).unwrap();
                            let mut sr = Reader::new(p);
                            let rn = sr.u32().unwrap();
                            let mut refs = Vec::new();
                            for _ in 0..rn {
                                let fv = sr.u8().unwrap();
                                let path = sr.string().unwrap();
                                let url = if !path.is_empty() && fv >= 1 { sr.string().unwrap() } else { String::new() };
                                refs.push((fv, path, url));
                            }
                            let nick = sr.string().unwrap();
                            let av = sr.string().unwrap();
                            println!("      {gcid_raw:#010x} SKIP({tag:#x}) refs={refs:?} nick={nick:?} (bytes={}) av={av:?} rem={}", hex(nick.as_bytes()), sr.remaining());
                        }
                        0x0309_2018 => {
                            let a = dump_lookback(&mut r, &mut st, &mut names);
                            let b = dump_lookback(&mut r, &mut st, &mut names);
                            let d = dump_lookback(&mut r, &mut st, &mut names);
                            println!("      {gcid_raw:#010x} vehicle=({a}, {b}, {d})");
                        }
                        0x0309_2019 | 0x0309_2011 => {
                            let dur = r.u32().unwrap();
                            if dur == 0 {
                                println!("      {gcid_raw:#010x} inputs dur=0");
                            } else {
                                let iv = r.u32().unwrap();
                                let an = r.u32().unwrap();
                                let mut acts = Vec::new();
                                for _ in 0..an {
                                    acts.push(dump_lookback(&mut r, &mut st, &mut names));
                                }
                                let ec = r.u32().unwrap();
                                let cap = r.u32().unwrap();
                                r.take(ec as usize * 9).unwrap();
                                let ta = r.string().unwrap();
                                let tb = r.take(12).unwrap();
                                let tc = r.string().unwrap();
                                let seed = if gcid == 0x0309_2019 { r.u32().unwrap() } else { 0 };
                                println!("      {gcid_raw:#010x} inputs dur={dur} v={iv} acts={acts:?} events={ec} cap={cap} ta={ta:?} tb=[{}] tc={tc:?} seed={seed:#x}", hex(tb));
                            }
                        }
                        _ => {
                            if r.peek_u32().unwrap() == SKIP {
                                r.u32().unwrap();
                                let n = r.u32().unwrap() as usize;
                                let p = r.take(n).unwrap();
                                println!("      {gcid_raw:#010x} SKIP len={n} [{}]", hex(&p[..p.len().min(32)]));
                            } else {
                                println!("      {gcid_raw:#010x} UNKNOWN STOP");
                                break;
                            }
                        }
                    }
                }
            }
            break;
        } else if r.peek_u32().unwrap() == SKIP {
            r.u32().unwrap();
            let n = r.u32().unwrap() as usize;
            let p = r.take(n).unwrap();
            println!("  body chunk {raw_id:#010x} SKIP len={n} [{}]", hex(p));
        } else if matches!(id, 0x0309_300B | 0x0309_300C | 0x0309_300E | 0x0309_3010) {
            let v = r.u32().unwrap();
            println!("  body chunk {raw_id:#010x} noderef={v:#x}");
        } else if id == 0x0309_3011 {
            println!("  body chunk {raw_id:#010x} empty");
        } else {
            println!("  body chunk {raw_id:#010x} UNKNOWN");
            break;
        }
    }
    let tail = r.rest();
    println!("  body_tail len={}: [{}]", tail.len(), hex(tail));
}

fn main() {
    for arg in std::env::args().skip(1) {
        dump_file(&arg);
    }
}
