//! Counter-based random numbers: number `channel` of particle `n` of an
//! emitter is a hash of (key, n, channel), with no state between them
//! (Salmon et al., SC'11). The hash is SplitMix64's finalizer, whose
//! output passes the usual statistical tests; it is integer maths only, so
//! every machine gets the same bits.

/// SplitMix64's finalizer: every input bit changes about half the output bits.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// An emitter's key from its object's name and its seed (FNV-1a of the name, then mixed).
pub fn key(name: &str, seed: u32) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    mix(h ^ mix(seed as u64 ^ 0x9e37_79b9_7f4a_7c15))
}

/// Particle `n`'s number `channel`, from 0 up to but not including 1 (24 bits).
pub fn unit(key: u64, n: u64, channel: u32) -> f32 {
    let h = mix(key ^ mix(n.wrapping_mul(64).wrapping_add(channel as u64)));
    (h >> 40) as f32 * (1.0 / 16_777_216.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_inputs_give_the_same_numbers_and_spread_evenly() {
        let k = key("smoke", 0);
        assert_eq!(unit(k, 7, 3), unit(k, 7, 3));
        assert_ne!(key("smoke", 0), key("smoke #2", 0), "copies of a template differ");
        assert_ne!(key("smoke", 0), key("smoke", 1), "the seed changes them");
        // 10,000 draws: every tenth of 0..1 gets close to its share, and none reaches 1.
        let mut bins = [0u32; 10];
        for n in 0..10_000 {
            let u = unit(k, n, 0);
            assert!((0.0..1.0).contains(&u), "{u}");
            bins[(u * 10.0) as usize] += 1;
        }
        assert!(bins.iter().all(|&b| (900..1100).contains(&b)), "{bins:?}");
        // Channels of one particle are not the same number.
        assert_ne!(unit(k, 5, 0), unit(k, 5, 1));
    }
}
