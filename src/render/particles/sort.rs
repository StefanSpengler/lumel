//! Far-to-near order of a swarm's sprites: farthest first, ties in the
//! order they were made (the order `f32::total_cmp` gives distances, with
//! -0 as 0). Each sprite gets one `u64` key, the distance's bits turned so
//! that bigger keys are nearer, above its index; sorting the keys sorts the
//! sprites. Small swarms use the standard sort; from [`RADIX_FROM`] sprites
//! on, a radix sort (four passes of 8 bits over the distance half, each
//! stable, the keys already in index order), linear in the count.

use super::Sprite;

/// Sprites from which the radix sort is quicker than comparing.
pub const RADIX_FROM: usize = 2048;

/// The distance as 32 bits that sort like `total_cmp`, turned so farther is smaller.
fn far_key(distance: f32) -> u32 {
    let bits = (distance + 0.0).to_bits();
    let ordered = if bits & 0x8000_0000 != 0 { !bits } else { bits | 0x8000_0000 };
    !ordered
}

/// Fills `keys` with `sprites`' keys in far-to-near order; each key's low 32 bits are the
/// sprite's index. `spare` is scratch space (both kept by the caller between frames).
pub fn far_first(sprites: &[Sprite], keys: &mut Vec<u64>, spare: &mut Vec<u64>) {
    keys.clear();
    keys.extend(sprites.iter().enumerate().map(|(i, s)| (far_key(s.distance) as u64) << 32 | i as u64));
    if sprites.len() < RADIX_FROM {
        keys.sort_unstable();
        return;
    }
    spare.clear();
    spare.resize(keys.len(), 0);
    for pass in 0..4 {
        let shift = 32 + pass * 8;
        let mut counts = [0usize; 256];
        for &k in keys.iter() {
            counts[(k >> shift) as usize & 0xff] += 1;
        }
        if counts.iter().any(|&c| c == keys.len()) {
            continue; // every key has the same byte here: nothing moves
        }
        let mut at = 0;
        for c in &mut counts {
            (*c, at) = (at, at + *c);
        }
        for &k in keys.iter() {
            let slot = &mut counts[(k >> shift) as usize & 0xff];
            spare[*slot] = k;
            *slot += 1;
        }
        std::mem::swap(keys, spare);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_radix_sort_gives_the_order_of_the_compare_sort() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for count in [0, 1, 5, RADIX_FROM - 1, RADIX_FROM, 30_000] {
            // Distances with many ties, both zeros, negatives, tiny and huge values.
            let pool = [0.0, -0.0, 1.0, 1.0, 2.5, -3.0, 1e-30, 1e30, f32::INFINITY, 7.25];
            let sprites: Vec<Sprite> = (0..count)
                .map(|_| {
                    let r = next();
                    let distance =
                        if r % 3 == 0 { pool[(r >> 8) as usize % pool.len()] } else { (r >> 40) as f32 / 97.0 };
                    Sprite { distance, ..Sprite::default() }
                })
                .collect();
            let mut want: Vec<(f32, u32)> =
                sprites.iter().enumerate().map(|(i, s)| (s.distance + 0.0, i as u32)).collect();
            want.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            let (mut keys, mut spare) = (Vec::new(), Vec::new());
            far_first(&sprites, &mut keys, &mut spare);
            let got: Vec<u32> = keys.iter().map(|&k| k as u32).collect();
            assert_eq!(got, want.iter().map(|w| w.1).collect::<Vec<_>>(), "{count}");
        }
    }
}
