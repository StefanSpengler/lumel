//! Maths that gives the same bits on every machine: sin, cos, tan, atan2,
//! exp, log and pow written here from +, -, *, / and exact rounding (the
//! standard library's versions call the platform's maths library, which
//! may differ by a bit). The polynomials and constants are fdlibm's
//! (Sun's freely distributable maths library), accurate to about an ulp.
//! `sqrt` is exact in IEEE arithmetic, so the standard one is used. The
//! random numbers are splitmix64 from the host's seed.

// The constants are written as fdlibm publishes them; the compiler rounds
// each to the nearest f64, which is the value fdlibm means.
#![allow(clippy::excessive_precision)]

const PIO2_1: f64 = 1.570_796_326_734_125_614_17e+00;
const PIO2_2: f64 = 6.077_100_506_303_965_976_60e-11;
const PIO2_3: f64 = 2.022_266_248_795_950_631_54e-21;
const TWO_OVER_PI: f64 = std::f64::consts::FRAC_2_PI;

/// sin on [-pi/4, pi/4].
fn kernel_sin(x: f64) -> f64 {
    const S: [f64; 6] = [
        -1.666_666_666_666_663_243_48e-01,
        8.333_333_333_322_489_461_24e-03,
        -1.984_126_982_985_794_931_34e-04,
        2.755_731_370_707_006_767_89e-06,
        -2.505_076_025_340_686_341_95e-08,
        1.589_690_995_211_550_102_21e-10,
    ];
    let z = x * x;
    let r = S[1] + z * (S[2] + z * (S[3] + z * (S[4] + z * S[5])));
    x + x * z * (S[0] + z * r)
}

/// cos on [-pi/4, pi/4].
fn kernel_cos(x: f64) -> f64 {
    const C: [f64; 6] = [
        4.166_666_666_666_660_190_37e-02,
        -1.388_888_888_887_410_957_49e-03,
        2.480_158_728_947_672_941_78e-05,
        -2.755_731_435_139_066_330_35e-07,
        2.087_572_321_298_174_827_90e-09,
        -1.135_964_755_778_819_482_65e-11,
    ];
    let z = x * x;
    let r = z * (C[0] + z * (C[1] + z * (C[2] + z * (C[3] + z * (C[4] + z * C[5])))));
    let hz = 0.5 * z;
    let w = 1.0 - hz;
    w + (((1.0 - w) - hz) + z * r)
}

/// x = n * pi/2 + r with |r| <= pi/4: (n mod 4, r).
fn reduce(x: f64) -> (i64, f64) {
    let n = (x * TWO_OVER_PI).round();
    let r = ((x - n * PIO2_1) - n * PIO2_2) - n * PIO2_3;
    ((n as i64).rem_euclid(4), r)
}

pub fn sin(x: f64) -> f64 {
    let (n, r) = reduce(x);
    match n {
        0 => kernel_sin(r),
        1 => kernel_cos(r),
        2 => -kernel_sin(r),
        _ => -kernel_cos(r),
    }
}

pub fn cos(x: f64) -> f64 {
    let (n, r) = reduce(x);
    match n {
        0 => kernel_cos(r),
        1 => -kernel_sin(r),
        2 => -kernel_cos(r),
        _ => kernel_sin(r),
    }
}

pub fn tan(x: f64) -> f64 {
    let (n, r) = reduce(x);
    let (s, c) = (kernel_sin(r), kernel_cos(r));
    if n % 2 == 0 {
        s / c
    } else {
        -c / s
    }
}

pub fn atan(x: f64) -> f64 {
    const HI: [f64; 4] = [
        4.636_476_090_008_060_935_15e-01,
        std::f64::consts::FRAC_PI_4,
        9.827_937_232_473_290_540_82e-01,
        std::f64::consts::FRAC_PI_2,
    ];
    const LO: [f64; 4] = [
        2.269_877_745_296_168_709_24e-17,
        3.061_616_997_868_383_017_93e-17,
        1.390_331_103_123_099_845_16e-17,
        6.123_233_995_736_766_035_87e-17,
    ];
    const AT: [f64; 11] = [
        3.333_333_333_333_293_180_27e-01,
        -1.999_999_999_987_648_324_76e-01,
        1.428_571_427_250_346_637_11e-01,
        -1.111_111_040_546_235_578_80e-01,
        9.090_887_133_436_506_561_96e-02,
        -7.691_876_205_044_829_994_95e-02,
        6.661_073_137_387_531_206_69e-02,
        -5.833_570_133_790_573_486_45e-02,
        4.976_877_994_615_932_360_17e-02,
        -3.653_157_274_421_691_552_70e-02,
        1.628_582_011_536_578_236_23e-02,
    ];
    if x.is_nan() {
        return x;
    }
    let negative = x < 0.0;
    let mut a = x.abs();
    if a >= 7.378_697_629_483_820_6e19 {
        return if negative { -HI[3] - LO[3] } else { HI[3] + LO[3] };
    }
    let id: i32 = if a < 0.4375 {
        -1
    } else if a < 0.6875 {
        a = (2.0 * a - 1.0) / (2.0 + a);
        0
    } else if a < 1.1875 {
        a = (a - 1.0) / (a + 1.0);
        1
    } else if a < 2.4375 {
        a = (a - 1.5) / (1.0 + 1.5 * a);
        2
    } else {
        a = -1.0 / a;
        3
    };
    let z = a * a;
    let w = z * z;
    let s1 = z * (AT[0] + w * (AT[2] + w * (AT[4] + w * (AT[6] + w * (AT[8] + w * AT[10])))));
    let s2 = w * (AT[1] + w * (AT[3] + w * (AT[5] + w * (AT[7] + w * AT[9]))));
    let r = if id < 0 {
        a - a * (s1 + s2)
    } else {
        let i = id as usize;
        HI[i] - ((a * (s1 + s2) - LO[i]) - a)
    };
    if negative {
        -r
    } else {
        r
    }
}

pub fn atan2(y: f64, x: f64) -> f64 {
    const PI: f64 = std::f64::consts::PI;
    if x == 0.0 {
        return if y > 0.0 {
            PI / 2.0
        } else if y < 0.0 {
            -PI / 2.0
        } else {
            0.0
        };
    }
    let a = atan(y / x);
    if x > 0.0 {
        a
    } else if y >= 0.0 {
        a + PI
    } else {
        a - PI
    }
}

const LN2_HI: f64 = 6.931_471_803_691_238_164_90e-01;
const LN2_LO: f64 = 1.908_214_929_270_587_700_02e-10;

/// 2^k as a number (k within the normal range).
fn two_to(k: i64) -> f64 {
    f64::from_bits(((k + 1023) as u64) << 52)
}

pub fn exp(x: f64) -> f64 {
    const P: [f64; 5] = [
        1.666_666_666_666_660_190_37e-01,
        -2.777_777_777_701_559_338_42e-03,
        6.613_756_321_437_934_361_17e-05,
        -1.653_390_220_546_525_153_90e-06,
        4.138_136_797_057_238_460_39e-08,
    ];
    if x.is_nan() {
        return x;
    }
    if x > 709.782_712_893_384 {
        return f64::INFINITY;
    }
    if x < -745.133_219_101_941_1 {
        return 0.0;
    }
    let k = (x * std::f64::consts::LOG2_E).round();
    let hi = x - k * LN2_HI;
    let lo = k * LN2_LO;
    let r = hi - lo;
    let t = r * r;
    let c = r - t * (P[0] + t * (P[1] + t * (P[2] + t * (P[3] + t * P[4]))));
    let y = 1.0 - ((lo - (r * c) / (2.0 - c)) - hi);
    let k = k as i64;
    if k < -1021 {
        y * two_to(k + 1000) * two_to(-1000)
    } else if k > 1023 {
        y * two_to(k - 1) * 2.0
    } else {
        y * two_to(k)
    }
}

/// The natural log; NaN below 0, -infinity at 0.
pub fn log(x: f64) -> f64 {
    const LG: [f64; 7] = [
        6.666_666_666_666_735_130e-01,
        3.999_999_999_940_941_908e-01,
        2.857_142_874_366_239_149e-01,
        2.222_219_843_214_978_396e-01,
        1.818_357_216_161_805_012e-01,
        1.531_383_769_920_937_332e-01,
        1.479_819_860_511_658_591e-01,
    ];
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x.is_infinite() {
        return x;
    }
    let (mut x, mut k) = (x, 0i64);
    if x < f64::MIN_POSITIVE {
        x *= 18_014_398_509_481_984.0; // 2^54: subnormals become normal
        k -= 54;
    }
    let bits = x.to_bits();
    k += ((bits >> 52) & 0x7ff) as i64 - 1023;
    let mut m = f64::from_bits((bits & 0x000f_ffff_ffff_ffff) | 0x3ff0_0000_0000_0000);
    if m > std::f64::consts::SQRT_2 {
        m *= 0.5;
        k += 1;
    }
    let f = m - 1.0;
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let t1 = w * (LG[1] + w * (LG[3] + w * LG[5]));
    let t2 = z * (LG[0] + w * (LG[2] + w * (LG[4] + w * LG[6])));
    let r = t2 + t1;
    let hfsq = 0.5 * f * f;
    let k = k as f64;
    k * LN2_HI - ((hfsq - (s * (hfsq + r) + k * LN2_LO)) - f)
}

/// a to the power b: exact repeated squaring for whole b, else exp(b log a).
pub fn pow(a: f64, b: f64) -> f64 {
    if b == b.trunc() && b.abs() <= 1024.0 {
        let (mut base, mut n, mut out) = (a, b.abs() as u32, 1.0);
        while n > 0 {
            if n & 1 == 1 {
                out *= base;
            }
            base *= base;
            n >>= 1;
        }
        return if b < 0.0 { 1.0 / out } else { out };
    }
    exp(b * log(a))
}

/// The next splitmix64 number.
pub fn next_random(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A number in [0, 1) with 53 random bits.
pub fn random_fraction(state: &mut u64) -> f64 {
    (next_random(state) >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 4e-16 * b.abs().max(1.0)
    }

    #[test]
    fn matches_the_standard_library_within_an_ulp_or_two() {
        let mut state = 7u64;
        for i in 0..20_000 {
            let x = (random_fraction(&mut state) - 0.5) * if i % 2 == 0 { 20.0 } else { 2000.0 };
            assert!(close(sin(x), x.sin()), "sin({x}) = {} not {}", sin(x), x.sin());
            assert!(close(cos(x), x.cos()), "cos({x})");
            if x.cos().abs() > 1e-3 {
                assert!((tan(x) - x.tan()).abs() <= 1e-15 * x.tan().abs().max(1.0), "tan({x})");
            }
            assert!(close(atan(x), x.atan()), "atan({x})");
            let y = random_fraction(&mut state) - 0.5;
            assert!(close(atan2(y, x), y.atan2(x)), "atan2({y}, {x})");
            let e = x / 3.0;
            assert!(close(exp(e), e.exp()), "exp({e}) = {} not {}", exp(e), e.exp());
            let l = x.abs() + 1e-300;
            assert!(close(log(l), l.ln()), "log({l})");
        }
        assert_eq!(log(1.0), 0.0);
        assert_eq!(exp(0.0), 1.0);
        assert_eq!(sin(0.0), 0.0);
        assert!(close(log(5e-320), (5e-320f64).ln()));
        assert_eq!(pow(2.0, 10.0), 1024.0);
        assert_eq!(pow(2.0, -2.0), 0.25);
        assert!(close(pow(2.0, 0.5), std::f64::consts::SQRT_2));
        assert!(log(-1.0).is_nan() && exp(1000.0).is_infinite());
    }

    #[test]
    fn random_numbers_follow_the_seed() {
        let (mut a, mut b) = (42u64, 42u64);
        let xs: Vec<f64> = (0..5).map(|_| random_fraction(&mut a)).collect();
        assert_eq!(xs, (0..5).map(|_| random_fraction(&mut b)).collect::<Vec<_>>());
        assert!(xs.iter().all(|x| (0.0..1.0).contains(x)));
        assert_eq!(next_random(&mut 0), 0xe220_a839_7b1d_cdaf, "splitmix64's first number from 0");
    }
}
