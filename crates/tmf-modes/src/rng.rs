/// Two words to one well mixed word (SplitMix64 finaliser). Stateless on purpose: a draw depends on what it is for, not on
/// how many draws came before it, so the order in which players are looked at does not matter.
pub fn mix(a: u64, b: u64) -> u64 {
    let mut z = a.wrapping_add(b.wrapping_mul(0x9E37_79B9_7F4A_7C15)).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Index into `weights`, each with its share of the sum; `None` when all are 0.
pub fn choose(random: u64, weights: &[u32]) -> Option<usize> {
    let sum: u64 = weights.iter().map(|w| u64::from(*w)).sum();
    let mut at = random.checked_rem(sum)?;
    weights.iter().position(|w| match at.checked_sub(u64::from(*w)) {
        Some(rest) => {
            at = rest;
            false
        }
        None => true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choose_follows_the_weights() {
        let mut n = [0u32; 3];
        for i in 0..6000 {
            n[choose(mix(7, i), &[1, 0, 2]).unwrap()] += 1;
        }
        assert_eq!(n[1], 0);
        assert!((1800..2200).contains(&n[0]), "{n:?}");
        assert_eq!(choose(5, &[0, 0]), None);
        assert_eq!(choose(5, &[]), None);
    }
}
