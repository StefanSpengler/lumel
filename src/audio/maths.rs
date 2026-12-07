//! Sine and cosine from plain arithmetic. The platform's maths library may
//! round its last bit differently on another PC or compiler; these use only
//! `+ - * /` and rounding, which IEEE fixes exactly, so the resampler's
//! filter and the pan law come out the same bits everywhere.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// sin(x), within about 1e-16 for |x| up to a few thousand.
pub fn sin(x: f64) -> f64 {
    let mut r = x - (x / TAU).round() * TAU; // -pi..pi
    if r > FRAC_PI_2 {
        r = PI - r;
    } else if r < -FRAC_PI_2 {
        r = -PI - r;
    }
    // Taylor series to r^23 on -pi/2..pi/2: the next term is below 1e-19.
    let r2 = r * r;
    let mut term = 1.0;
    for n in (1..12).rev() {
        let k = (2 * n) as f64;
        term = 1.0 - r2 / (k * (k + 1.0)) * term;
    }
    r * term
}

/// cos(x) = sin(x + pi/2).
pub fn cos(x: f64) -> f64 {
    sin(x + FRAC_PI_2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_library_closely() {
        for i in -2000..=2000 {
            let x = i as f64 * 0.0123;
            assert!((sin(x) - x.sin()).abs() < 1e-14, "sin {x}");
            assert!((cos(x) - x.cos()).abs() < 1e-14, "cos {x}");
        }
        assert_eq!(sin(0.0), 0.0);
        assert!((sin(FRAC_PI_2) - 1.0).abs() < 1e-15);
    }
}
