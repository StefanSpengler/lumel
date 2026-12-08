//! One of the two broadphases: a tree of boxes over solid objects that
//! never move, built once per scene. Each node's box holds two smaller
//! nodes, split at the middle object along the node's longest side; the
//! leaves hold a few objects each. A query walks down only the nodes whose
//! box meets it. The build sorts with a fixed tie rule (by position in the
//! input), so the same objects always give the same tree.

use super::{boxes_meet, Broadphase};
use crate::math::Aabb;

/// Most objects in a leaf.
const LEAF: usize = 4;

pub struct Bvh {
    /// Every box, reordered so each leaf's boxes sit together.
    boxes: Vec<(u32, Aabb)>,
    nodes: Vec<Node>,
}

/// A leaf (`count > 0`) holds `boxes[first..first + count]`; an inner node's
/// children are `first` and `first + 1` in `nodes`.
struct Node {
    bounds: Aabb,
    first: u32,
    count: u32,
}

impl Bvh {
    /// A tree over `boxes`: each an object's index and its box. Indices should be unique.
    pub fn new(mut boxes: Vec<(u32, Aabb)>) -> Bvh {
        let mut nodes = Vec::new();
        if !boxes.is_empty() {
            nodes.push(Node { bounds: around(&boxes), first: 0, count: 0 });
            split(&mut boxes, &mut nodes, 0, 0);
        }
        Bvh { boxes, nodes }
    }

    /// Walks only into nodes whose box `reaches` accepts (a ray's slab test,
    /// say) and gives `visit` each accepted box's index, in tree order. The
    /// two may share state, so a ray can stop looking past its nearest hit.
    pub fn visit(&self, reaches: &dyn Fn(&Aabb) -> bool, visit: &mut dyn FnMut(u32)) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let node = &self.nodes[stack[top] as usize];
            if !reaches(&node.bounds) {
                continue;
            }
            if node.count > 0 {
                let (first, count) = (node.first as usize, node.count as usize);
                for (id, b) in &self.boxes[first..first + count] {
                    if reaches(b) {
                        visit(*id);
                    }
                }
            } else {
                stack[top] = node.first;
                stack[top + 1] = node.first + 1;
                top += 2;
            }
        }
    }
}

/// The box around all of `boxes`.
fn around(boxes: &[(u32, Aabb)]) -> Aabb {
    let mut b = boxes[0].1;
    for (_, other) in &boxes[1..] {
        b = Aabb::new(b.min.min(other.min), b.max.max(other.max));
    }
    b
}

/// Fills in node `at`, which covers `boxes` (they start at `from` in the whole list).
fn split(boxes: &mut [(u32, Aabb)], nodes: &mut Vec<Node>, at: usize, from: usize) {
    let len = boxes.len();
    if len <= LEAF {
        nodes[at].first = from as u32;
        nodes[at].count = len as u32;
        return;
    }
    let size = nodes[at].bounds.size();
    let axis = if size.x >= size.y && size.x >= size.z {
        0
    } else if size.y >= size.z {
        1
    } else {
        2
    };
    let mid = |b: &Aabb| {
        let c = b.center();
        [c.x, c.y, c.z][axis]
    };
    // Ties by object index, so the order never depends on the sort.
    boxes.sort_unstable_by(|p, q| mid(&p.1).total_cmp(&mid(&q.1)).then(p.0.cmp(&q.0)));
    let (low, high) = boxes.split_at_mut(len / 2);
    let child = nodes.len();
    nodes[at].first = child as u32;
    nodes.push(Node { bounds: around(low), first: 0, count: 0 });
    nodes.push(Node { bounds: around(high), first: 0, count: 0 });
    split(low, nodes, child, from);
    split(high, nodes, child + 1, from + len / 2);
}

impl Broadphase for Bvh {
    fn build(boxes: Vec<(u32, Aabb)>) -> Bvh {
        Bvh::new(boxes)
    }

    fn query(&self, area: &Aabb, out: &mut Vec<u32>) {
        out.clear();
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let node = &self.nodes[stack[top] as usize];
            if !boxes_meet(&node.bounds, area) {
                continue;
            }
            if node.count > 0 {
                let (first, count) = (node.first as usize, node.count as usize);
                for (id, b) in &self.boxes[first..first + count] {
                    if boxes_meet(b, area) {
                        out.push(*id);
                    }
                }
            } else {
                stack[top] = node.first;
                stack[top + 1] = node.first + 1;
                top += 2;
            }
        }
        out.sort_unstable();
    }
}
