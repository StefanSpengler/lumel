//! A tree of boxes for tracing rays (bounce light's probes): built over
//! anything with a box (one mesh's triangles, or the placed objects
//! above them), split where the surface area heuristic over 12 bins says
//! a ray pays least (Wald 2007), the leaves holding a few items each. The
//! build sorts with fixed tie rules, so the same input always gives the
//! same tree, and with it the same hits.

use crate::math::Vec3;

/// Most items in a leaf.
const LEAF: usize = 4;
/// Bins the heuristic tries splits between.
const BINS: usize = 12;

/// A leaf (`count > 0`) holds `order[first..first + count]`; an inner
/// node's children are `first` and `first + 1` in `nodes`.
#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub min: Vec3,
    pub max: Vec3,
    pub first: u32,
    pub count: u32,
}

pub struct Tree {
    pub nodes: Vec<Node>,
    /// Item indices, each leaf's together.
    pub order: Vec<u32>,
}

/// The box around boxes `items` (by index into `boxes`).
fn around(boxes: &[(Vec3, Vec3)], items: &[u32]) -> (Vec3, Vec3) {
    let mut b = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for &i in items {
        let (lo, hi) = boxes[i as usize];
        b = (b.0.min(lo), b.1.max(hi));
    }
    b
}

fn area((lo, hi): (Vec3, Vec3)) -> f32 {
    let d = (hi - lo).max(Vec3::ZERO);
    d.x * d.y + d.y * d.z + d.z * d.x
}

fn axis(v: Vec3, a: usize) -> f32 {
    [v.x, v.y, v.z][a]
}

impl Tree {
    /// A tree over `boxes` (each item's min and max corner).
    pub fn new(boxes: &[(Vec3, Vec3)]) -> Tree {
        let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
        let mut nodes = Vec::with_capacity(boxes.len() / 2 + 1);
        if boxes.is_empty() {
            return Tree { nodes, order };
        }
        let center = |i: u32| {
            let (lo, hi) = boxes[i as usize];
            (lo + hi) * 0.5
        };
        let (lo, hi) = around(boxes, &order);
        nodes.push(Node { min: lo, max: hi, first: 0, count: 0 });
        // (node, start, end) still to split.
        let mut work = vec![(0usize, 0usize, boxes.len())];
        while let Some((node, start, end)) = work.pop() {
            let items = &mut order[start..end];
            let count = items.len();
            let leaf = |nodes: &mut Vec<Node>| {
                nodes[node].first = start as u32;
                nodes[node].count = count as u32;
            };
            if count <= LEAF {
                leaf(&mut nodes);
                continue;
            }
            // The centers' box picks the axis and the bins.
            let mut c = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
            for &i in items.iter() {
                c = (c.0.min(center(i)), c.1.max(center(i)));
            }
            let size = c.1 - c.0;
            let a = if size.x >= size.y && size.x >= size.z {
                0
            } else if size.y >= size.z {
                1
            } else {
                2
            };
            let (from, span) = (axis(c.0, a), axis(size, a));
            let mid = if span > 0.0 {
                let bin = |i: u32| (((axis(center(i), a) - from) / span * BINS as f32) as usize).min(BINS - 1);
                let mut bins = [(0usize, (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY))); BINS];
                for &i in items.iter() {
                    let b = &mut bins[bin(i)];
                    let (lo, hi) = boxes[i as usize];
                    b.0 += 1;
                    b.1 = (b.1 .0.min(lo), b.1 .1.max(hi));
                }
                // The cost of each split between bins k-1 and k: area times count on both sides.
                let mut best = (f32::INFINITY, 0);
                for k in 1..BINS {
                    let side = |r: &[(usize, (Vec3, Vec3))]| {
                        r.iter().fold((0, (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY))), |s, b| {
                            (s.0 + b.0, (s.1 .0.min(b.1 .0), s.1 .1.max(b.1 .1)))
                        })
                    };
                    let (l, r) = (side(&bins[..k]), side(&bins[k..]));
                    if l.0 == 0 || r.0 == 0 {
                        continue;
                    }
                    let cost = area(l.1) * l.0 as f32 + area(r.1) * r.0 as f32;
                    if cost < best.0 {
                        best = (cost, k);
                    }
                }
                if best.1 == 0 {
                    count / 2
                } else {
                    // Stable: the left side keeps its items' order, and so does the right.
                    let (mut left, mut right): (Vec<u32>, Vec<u32>) = items.iter().partition(|&&i| bin(i) < best.1);
                    let mid = left.len();
                    left.append(&mut right);
                    items.copy_from_slice(&left);
                    mid
                }
            } else {
                count / 2
            };
            let mid = if mid == 0 || mid == count {
                // All centers in one place: halves by position in the input.
                items.sort_unstable();
                count / 2
            } else {
                mid
            };
            let first = nodes.len();
            for (s, e) in [(start, start + mid), (start + mid, end)] {
                let (lo, hi) = around(boxes, &order[s..e]);
                nodes.push(Node { min: lo, max: hi, first: 0, count: 0 });
                work.push((nodes.len() - 1, s, e));
            }
            nodes[node].first = first as u32;
        }
        Tree { nodes, order }
    }
}

/// A ray ready for box tests: origin, direction and 1 / direction.
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub o: Vec3,
    pub d: Vec3,
    pub inv: Vec3,
}

impl Ray {
    pub fn new(o: Vec3, d: Vec3) -> Ray {
        let inv = |x: f32| if x.abs() > 1e-20 { 1.0 / x } else { 1e20_f32.copysign(x) };
        Ray { o, d, inv: Vec3::new(inv(d.x), inv(d.y), inv(d.z)) }
    }

    /// Where the ray enters `n`'s box, if it does before `reach`.
    #[inline(always)]
    pub fn enters(&self, n: &Node, reach: f32) -> Option<f32> {
        let t1 = (n.min - self.o) * self.inv;
        let t2 = (n.max - self.o) * self.inv;
        let near = t1.min(t2);
        let far = t1.max(t2);
        let near = near.x.max(near.y).max(near.z).max(0.0);
        let far = far.x.min(far.y).min(far.z).min(reach);
        (near <= far).then_some(near)
    }
}

impl Tree {
    /// Calls `leaf` with each item of every leaf the ray reaches, nearer
    /// boxes first; `leaf` returns the reach left (a hit shortens it) or
    /// `None` to stop at once.
    #[inline]
    pub fn walk(&self, ray: &Ray, mut reach: f32, mut leaf: impl FnMut(u32, f32) -> Option<f32>) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = [0u32; 64];
        let mut top = 0;
        let mut at = 0u32;
        loop {
            let n = &self.nodes[at as usize];
            if n.count > 0 {
                for &i in &self.order[n.first as usize..(n.first + n.count) as usize] {
                    match leaf(i, reach) {
                        Some(r) => reach = r,
                        None => return,
                    }
                }
            } else {
                let (a, b) = (n.first, n.first + 1);
                let ta = self.ray_enters(ray, a, reach);
                let tb = self.ray_enters(ray, b, reach);
                match (ta, tb) {
                    (Some(x), Some(y)) => {
                        let (near, far) = if x <= y { (a, b) } else { (b, a) };
                        if top < stack.len() {
                            stack[top] = far;
                            top += 1;
                        }
                        at = near;
                        continue;
                    }
                    (Some(_), None) => {
                        at = a;
                        continue;
                    }
                    (None, Some(_)) => {
                        at = b;
                        continue;
                    }
                    (None, None) => {}
                }
            }
            // Next from the stack, skipping boxes a hit since then put out of reach.
            loop {
                if top == 0 {
                    return;
                }
                top -= 1;
                at = stack[top];
                if self.ray_enters(ray, at, reach).is_some() {
                    break;
                }
            }
        }
    }

    #[inline(always)]
    fn ray_enters(&self, ray: &Ray, node: u32, reach: f32) -> Option<f32> {
        ray.enters(&self.nodes[node as usize], reach)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_sits_in_exactly_one_leaf_inside_its_nodes_box() {
        let boxes: Vec<(Vec3, Vec3)> = (0..200)
            .map(|i| {
                let p = Vec3::new((i * 37 % 101) as f32, (i * 13 % 7) as f32, (i % 11) as f32);
                (p, p + Vec3::splat(0.5))
            })
            .collect();
        let tree = Tree::new(&boxes);
        let mut seen = vec![0; boxes.len()];
        for n in tree.nodes.iter().filter(|n| n.count > 0) {
            assert!(n.count as usize <= LEAF);
            for &i in &tree.order[n.first as usize..(n.first + n.count) as usize] {
                seen[i as usize] += 1;
                let (lo, hi) = boxes[i as usize];
                assert!(lo.x >= n.min.x && hi.x <= n.max.x && lo.y >= n.min.y && hi.z <= n.max.z);
            }
        }
        assert!(seen.iter().all(|&s| s == 1));
        // The same input, the same tree.
        let again = Tree::new(&boxes);
        assert_eq!(tree.order, again.order);
    }

    #[test]
    fn a_walk_visits_the_boxes_a_ray_crosses_and_skips_the_rest() {
        let boxes: Vec<(Vec3, Vec3)> = (0..64)
            .map(|i| {
                let p = Vec3::new(i as f32 * 2.0, 0.0, 0.0);
                (p, p + Vec3::ONE)
            })
            .collect();
        let tree = Tree::new(&boxes);
        let mut met = Vec::new();
        let ray = Ray::new(Vec3::new(-1.0, 0.5, 0.5), Vec3::new(1.0, 0.0, 0.0));
        tree.walk(&ray, 10.0, |i, r| {
            met.push(i);
            Some(r)
        });
        met.sort();
        // Boxes starting at x 0, 2, 4, 6 and 8 are within 10 of x -1; the rest of their leaves come along.
        assert!(met.starts_with(&[0, 1, 2, 3, 4]), "{met:?}");
        assert!(met.iter().all(|&i| i < 4 + LEAF as u32), "leaves out of reach are skipped: {met:?}");
        let mut none = 0;
        tree.walk(&Ray::new(Vec3::new(0.0, 5.0, 0.0), Vec3::UP), 100.0, |_, r| {
            none += 1;
            Some(r)
        });
        assert_eq!(none, 0);
    }
}
