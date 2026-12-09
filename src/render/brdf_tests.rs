use super::*;

fn close(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

#[test]
fn the_terms_match_hand_worked_values() {
    // α = 0.5 head-on: π D = 1 / α² = 4 (D = 1 / (π α²)).
    assert!(close(d_ggx_pi(1.0f32, 0.0, 0.5), 4.0, 1e-6));
    // α = 0.5, n·h = 0.8 (|n × h|² = 0.36): k = 0.5 / (0.36 + 0.16) = 0.961538, k² = 0.924556.
    assert!(close(d_ggx_pi(0.8f32, 0.36, 0.5), 0.924_556, 1e-5));
    // n·v = n·l = 1: V = 0.5 / (1 + 1) whatever α.
    assert!(close(v_smith(1.0f32, 1.0, 0.25), 0.25, 1e-7));
    // n·v = 0.5, n·l = 0.8, α² = 0.0625:
    // gv = 0.8 sqrt(0.25 * 0.9375 + 0.0625) = 0.8 * 0.544862 = 0.435890
    // gl = 0.5 sqrt(0.64 * 0.9375 + 0.0625) = 0.5 * 0.813941 = 0.406971; V = 0.5 / 0.842861.
    assert!(close(v_smith(0.5f32, 0.8, 0.0625), 0.593_217, 1e-5));
    // (1 - 0.5)⁵ = 1/32: 4% head-on gives 0.04 + 0.96 / 32 = 0.07.
    let w = schlick_weight(0.5f32);
    assert_eq!(w, 0.031_25);
    assert!(close(0.04 + 0.96 * w, 0.07, 1e-7));
    assert_eq!(schlick_weight(1.0f32), 0.0, "head-on: f0 itself");
    assert_eq!(schlick_weight(0.0f32), 1.0, "grazing: all of it");
    // Reflectance 0.5 is 4%, 1 is 16%; a metal reflects its color.
    assert!(close(f0(0.9f32, 0.0, 0.5), 0.04, 1e-7));
    assert!(close(f0(0.9f32, 0.0, 1.0), 0.16, 1e-7));
    assert_eq!(f0(0.9f32, 1.0, 0.5), 0.9);
    assert_eq!((clamp_roughness(0.0f32), clamp_roughness(2.0f32)), (MIN_ROUGHNESS, 1.0));
}

#[test]
fn four_lanes_give_the_bits_of_one() {
    let values = [0.0, 1e-5, 0.3, 0.999, 1.0];
    for &a in &values {
        for &b in &values {
            for &c in &[MIN_ROUGHNESS * MIN_ROUGHNESS, 0.1, 0.7, 1.0] {
                let four = |f: &dyn Fn(F4, F4, F4) -> F4| f(F4::splat(a), F4::splat(b), F4::splat(c)).to_array()[2];
                assert_eq!(four(&|x, y, z| d_ggx_pi(x, y, z)).to_bits(), d_ggx_pi(a, b, c).to_bits());
                assert_eq!(four(&|x, y, z| v_smith(x, y, z)).to_bits(), v_smith(a, b, c).to_bits());
                assert_eq!(four(&|x, _, _| schlick_weight(x)).to_bits(), schlick_weight(a).to_bits());
            }
        }
    }
}

#[test]
fn the_table_is_the_same_every_time_and_plausible() {
    let (one, two) = (Dfg::build(), Dfg::build());
    assert!(one
        .cells
        .iter()
        .zip(&two.cells)
        .all(|(a, b)| a[0].to_bits() == b[0].to_bits() && a[1].to_bits() == b[1].to_bits()));
    assert_eq!(one.cells.len(), DFG_SIZE * DFG_SIZE);
    let t = dfg();
    // A smooth surface seen head-on reflects all of f0 and nothing more: A = 1, B = 0.
    let (a, b) = t.lookup(1.0, 0.0);
    assert!(close(a, 1.0, 1e-3) && b < 1e-3, "{a} {b}");
    // Every cell keeps within the light it gets, and rough surfaces lose some.
    assert!(t.cells.iter().all(|c| c[0] >= 0.0 && c[1] >= 0.0 && c[0] + c[1] <= 1.0001));
    let (ra, rb) = t.lookup(0.5, 1.0);
    assert!(ra + rb < 0.8 && ra + rb > 0.3, "roughness 1 loses light: {}", ra + rb);
    // Bilinear: halfway between two cells is their average.
    let (h, _) = t.lookup(0.5 / 31.0, 1.0);
    let (left, right) = (t.at(0, 31)[0], t.at(1, 31)[0]);
    assert!(close(h, (left + right) / 2.0, 1e-6));
    let (fa, fb) = t.lookup4(F4::new([0.1, 0.5, 0.9, 1.0]), F4::new([0.045, 0.3, 0.6, 1.0]));
    for (k, (nov, r)) in [(0.1, 0.045), (0.5, 0.3), (0.9, 0.6), (1.0, 1.0)].into_iter().enumerate() {
        let (a, b) = t.lookup(nov, r);
        assert_eq!((fa.to_array()[k].to_bits(), fb.to_array()[k].to_bits()), (a.to_bits(), b.to_bits()));
    }
}

/// The furnace test: a white metal (f0 = 1) lit from every direction by
/// light 1 must send back 1. The specular part of the shading model with
/// energy compensation, summed over the hemisphere of light directions
/// (a fine grid, light `1/π` per steradian so a white matte surface gives 1).
fn furnace(nov: f32, roughness: f32, compensate: bool) -> f32 {
    let r = clamp_roughness(roughness);
    let a = r * r;
    let a2 = a * a;
    let v = [(1.0 - nov * nov).sqrt(), 0.0, nov];
    let (rings, segments) = (400, 800);
    let mut sum = 0.0f64;
    for i in 0..rings {
        let theta = (i as f64 + 0.5) / rings as f64 * std::f64::consts::FRAC_PI_2;
        let solid =
            theta.sin() * (std::f64::consts::FRAC_PI_2 / rings as f64) * (std::f64::consts::TAU / segments as f64);
        for j in 0..segments {
            let phi = (j as f64 + 0.5) / segments as f64 * std::f64::consts::TAU;
            let l = [(theta.sin() * phi.cos()) as f32, (theta.sin() * phi.sin()) as f32, theta.cos() as f32];
            let h = [v[0] + l[0], v[1] + l[1], v[2] + l[2]];
            let len = (h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt();
            let h = h.map(|c| c / len);
            let noh = h[2];
            let nxh2 = h[0] * h[0] + h[1] * h[1];
            let nol = l[2];
            // f0 = 1: Fresnel is 1 at every angle.
            let spec = d_ggx_pi(noh, nxh2, a) * v_smith(nov, nol, a2);
            sum += (spec * nol) as f64 * solid / std::f64::consts::PI;
        }
    }
    let k = if compensate { energy_compensation(1.0, dfg().lookup(nov, r)) } else { 1.0 };
    sum as f32 * k
}

#[test]
fn a_white_metal_keeps_its_energy_at_any_roughness() {
    for nov in [0.2, 0.5, 0.9] {
        for roughness in [0.2, 0.6, 1.0] {
            let kept = furnace(nov, roughness, true);
            // Measured: within 1.5%; the table's 32 cells and the grid account for it.
            assert!((kept - 1.0).abs() < 0.02, "n·v {nov} roughness {roughness}: {kept}");
        }
    }
    let lost = furnace(0.5, 1.0, false);
    assert!(lost < 0.75, "without compensation roughness 1 loses light: {lost}");
}
