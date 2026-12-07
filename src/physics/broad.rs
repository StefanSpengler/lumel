//! Which bodies might touch: sort and sweep. The boxes are sorted along the
//! axis their centres spread most on (ties by index), then swept; each box
//! is tested against the boxes still open along that axis. A pair counts if
//! the boxes meet and at least one body is awake (two sleeping bodies stay
//! as they were). Pairs come out as (lower index, higher), sorted.

use crate::collision::boxes_meet;
use crate::math::Aabb;

/// The pairs among `boxes` (each a body's box and whether it is awake).
/// `order` and `open` are scratch lists kept between steps.
pub fn pairs(boxes: &[(Aabb, bool)], order: &mut Vec<u32>, open: &mut Vec<u32>, out: &mut Vec<(u32, u32)>) {
    out.clear();
    if boxes.len() < 2 {
        return;
    }
    let axis = widest_axis(boxes);
    let low = |i: u32| {
        let b = &boxes[i as usize].0;
        [b.min.x, b.min.y, b.min.z][axis]
    };
    let high = |i: u32| {
        let b = &boxes[i as usize].0;
        [b.max.x, b.max.y, b.max.z][axis]
    };
    order.clear();
    order.extend(0..boxes.len() as u32);
    order.sort_unstable_by(|&a, &b| low(a).total_cmp(&low(b)).then(a.cmp(&b)));
    open.clear();
    for &i in order.iter() {
        let start = low(i);
        open.retain(|&j| high(j) >= start);
        let (bi, awake_i) = &boxes[i as usize];
        for &j in open.iter() {
            let (bj, awake_j) = &boxes[j as usize];
            if (*awake_i || *awake_j) && boxes_meet(bi, bj) {
                out.push((i.min(j), i.max(j)));
            }
        }
        open.push(i);
    }
    out.sort_unstable();
}

/// The axis (0 x, 1 y, 2 z) along which the boxes' centres spread most.
fn widest_axis(boxes: &[(Aabb, bool)]) -> usize {
    let (mut lo, mut hi) = (boxes[0].0.center(), boxes[0].0.center());
    for (b, _) in boxes {
        let c = b.center();
        (lo, hi) = (lo.min(c), hi.max(c));
    }
    let s = hi - lo;
    if s.x >= s.y && s.x >= s.z {
        0
    } else if s.z >= s.y {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;

    #[test]
    fn finds_exactly_the_meeting_pairs_with_one_awake() {
        // A row of unit boxes 0.9 apart (each meets its neighbours), every third asleep.
        let boxes: Vec<(Aabb, bool)> = (0..30)
            .map(|i| {
                let c = Vec3::new(i as f32 * 0.9, (i % 4) as f32 * 0.1, 0.0);
                (Aabb::new(c - Vec3::splat(0.5), c + Vec3::splat(0.5)), i % 3 != 0)
            })
            .collect();
        let mut want = Vec::new();
        for i in 0..30u32 {
            for j in i + 1..30 {
                let (a, b) = (&boxes[i as usize], &boxes[j as usize]);
                if (a.1 || b.1) && boxes_meet(&a.0, &b.0) {
                    want.push((i, j));
                }
            }
        }
        let mut got = Vec::new();
        pairs(&boxes, &mut Vec::new(), &mut Vec::new(), &mut got);
        assert_eq!(got, want);
        assert!(!want.is_empty());
    }
}
