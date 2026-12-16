//! Replay/challenge parsing returns errors on corrupt input (synthetic bytes only).

use tmf_replay::ReplayFile;

#[test]
fn garbage_replays_do_not_panic() {
    let mut x = 0x1234_5678_9abc_def1u64;
    let mut r = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for _ in 0..600 {
        for class in [0x0309_3000u32, 0x2403_F000, 0x0304_3000, 0x2400_3000] {
            let mut b = b"GBX\x06\x00BUCR".to_vec();
            b.extend_from_slice(&class.to_le_bytes());
            let n = (r() % 500) as usize;
            b.extend((0..n).map(|_| r() as u8));
            let _ = ReplayFile::parse(&b);
            let _ = tmf_replay::file::challenge_bytes(&b);
            let _ = tmf_replay::MapInfo::from_challenge(&b);
            let _ = tmf_replay::file::MedalTimes::from_challenge(&b);
        }
    }
}
