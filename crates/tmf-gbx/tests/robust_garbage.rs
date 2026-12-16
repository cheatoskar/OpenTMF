//! Parsers must return errors, never panic or loop, on corrupt input (synthetic bytes only).

fn xorshift(mut x: u64) -> impl FnMut() -> u64 {
    move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    }
}

fn run_all(b: &[u8]) {
    let _ = tmf_gbx::Gbx::parse(b);
    let _ = tmf_gbx::challenge_parameters(b);
    let _ = tmf_gbx::custom_music(b);
    let _ = tmf_gbx::media_inventory(b);
    let _ = tmf_gbx::media_clips(b);
}

#[test]
fn garbage_after_valid_magic_does_not_panic() {
    for seed in 1..400u64 {
        let mut r = xorshift(seed * 7919);
        for &class in &[0x0304_3000u32, 0x2400_3000, 0x0307_9000, 0x0308_0000] {
            let n = (r() % 600) as usize;
            for fmt in [&b"BUCR"[..], b"BUUR", b"BUCE"] {
                let mut b = b"GBX\x06\x00".to_vec();
                b.extend_from_slice(fmt);
                b.extend_from_slice(&class.to_le_bytes());
                // header size, then random user data and node counts
                b.extend((0..n).map(|_| r() as u8));
                run_all(&b);
                for cut in [0usize, 3, 5, 9, 13, 17, 25] {
                    run_all(&b[..cut.min(b.len())]);
                }
            }
        }
    }
}

#[test]
fn huge_length_fields_do_not_allocate_or_hang() {
    let mut b = b"GBX\x06\x00BUCR".to_vec();
    b.extend_from_slice(&0x0304_3000u32.to_le_bytes());
    b.extend_from_slice(&u32::MAX.to_le_bytes());
    b.extend_from_slice(&[0xFF; 64]);
    run_all(&b);
}
