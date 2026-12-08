//! Mutated models: thousands of copies of a valid .glb and .gltf with bytes
//! flipped, cut, repeated or swapped for tricky numbers, from a fixed seed so
//! a failure repeats. Each must load or fail with an error, never panic, and
//! the whole run must stay fast (no wild allocation or endless loop).

use super::tests::textured_cube;
use super::writer::Writer;

/// xorshift64*: the same numbers on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Text that breaks parsers and range checks when put in place of a number.
const TRICKY: [&str; 12] =
    ["-1", "0", "4294967295", "4294967296", "1e300", "2147483647", "-0", "65535", "1.5", "null", "[]", "{}"];

fn mutate(rng: &mut Rng, original: &[u8]) -> Vec<u8> {
    let mut bytes = original.to_vec();
    for _ in 0..1 + rng.below(4) {
        let at = rng.below(bytes.len());
        match rng.below(6) {
            0 => bytes[at] ^= 1 << rng.below(8),
            1 => bytes[at] = rng.next() as u8,
            2 => bytes.truncate(at),
            3 => {
                let len = rng.below(64).min(bytes.len() - at);
                let piece = bytes[at..at + len].to_vec();
                bytes.splice(at..at, piece);
            }
            4 => {
                // Swap a run of digits for a tricky value.
                let start = (at..bytes.len()).find(|&i| bytes[i].is_ascii_digit());
                if let Some(s) = start {
                    let end = (s..bytes.len()).find(|&i| !bytes[i].is_ascii_digit()).unwrap_or(bytes.len());
                    bytes.splice(s..end, TRICKY[rng.below(TRICKY.len())].bytes());
                }
            }
            _ => {
                // A little-endian word of the binary part set to something huge or zero.
                let word = [u32::MAX, 0, 0x8000_0000, 7][rng.below(4)].to_le_bytes();
                let (at, n) = (at.min(bytes.len().saturating_sub(4)), 4.min(bytes.len()));
                bytes[at..at + n].copy_from_slice(&word[..n]);
            }
        }
        if bytes.is_empty() {
            break;
        }
    }
    bytes
}

fn sample_models() -> Vec<Vec<u8>> {
    let cube = textured_cube();
    let mut sparse = Writer::default();
    let pos = sparse.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], "VEC3");
    let mesh = sparse.mesh(&[format!(r#"{{"attributes":{{"POSITION":{pos}}},"mode":5}}"#)]);
    let child = sparse.node(&format!(r#""mesh":{mesh},"rotation":[0,0.6,0,0.8]"#));
    sparse.roots = vec![sparse.node(&format!(r#""children":[{child}],"scale":[1,-2,1]"#))];
    // The figure: a skin, inverse binds and clips (LINEAR and CUBICSPLINE).
    vec![cube.glb(), cube.gltf_embedded(), sparse.glb(), super::figure::figure()]
}

#[test]
fn mutated_models_load_or_fail_but_never_panic() {
    let mut rng = Rng(0x5EED_1234_ABCD_0042);
    let started = std::time::Instant::now();
    let (mut loaded, mut failed) = (0, 0);
    for original in sample_models() {
        assert!(super::read(&original, None).is_ok(), "the unmutated model loads");
        for _ in 0..1500 {
            let bytes = mutate(&mut rng, &original);
            match std::panic::catch_unwind(|| super::read(&bytes, None)) {
                Ok(Ok(_)) => loaded += 1,
                Ok(Err(_)) => failed += 1,
                Err(_) => panic!("a mutated model panicked: {}", String::from_utf8_lossy(&bytes)),
            }
        }
    }
    assert!(failed > 1000 && loaded > 100, "the mutations reach both outcomes: {loaded} loaded, {failed} failed");
    assert!(started.elapsed().as_secs_f32() < 20.0, "took {:?}", started.elapsed());
}
