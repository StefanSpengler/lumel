//! A 3x5 pixel font for labels: digits and a few signs, enough for object
//! numbers and frame counters. Unknown characters draw as blanks.

pub const WIDTH: usize = 3;
pub const HEIGHT: usize = 5;

/// The rows of `c`, top first; bit 2 is the left column, bit 0 the right.
pub fn glyph(c: char) -> [u8; HEIGHT] {
    match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b001, 0b001],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        _ => [0; HEIGHT],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_digit_has_its_own_shape() {
        let shapes: Vec<_> = ('0'..='9').map(glyph).collect();
        for (i, a) in shapes.iter().enumerate() {
            assert!(a.iter().any(|&row| row != 0), "{i} is blank");
            assert!(shapes[i + 1..].iter().all(|b| a != b), "{i} looks like a later digit");
        }
        assert_eq!(glyph('?'), [0; HEIGHT]);
    }
}
