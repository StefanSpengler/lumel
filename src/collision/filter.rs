//! Which pairs collide: one rule every system that collides reads (the
//! walking body, walkers, physics bodies). Each side has the layers it is in
//! and the layers it collides with; two collide only if each one's layers
//! meet the other's mask. Two bitwise ANDs, no table, and symmetric by
//! construction: A hits B exactly when B hits A, so a pair can never push
//! one way and pass through the other (the trap of one-sided masks).
//!
//! Questions (rays, overlaps, nearest) are not objects: they have only a
//! mask, checked against each object's layers (`game::queries`).

use crate::scene::{Layers, ALL_LAYERS, DEFAULT_LAYER};

/// One side of a pair: the layers it is in and the layers it collides with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filter {
    pub layers: Layers,
    pub mask: Layers,
}

impl Filter {
    /// In the default layer, colliding with every layer: every object and
    /// the walking player until their lines say otherwise.
    pub const DEFAULT: Filter = Filter { layers: DEFAULT_LAYER, mask: ALL_LAYERS };

    /// Whether `self` and `other` collide (the same answer either way round).
    #[inline]
    pub fn meets(self, other: Filter) -> bool {
        self.layers & other.mask != 0 && other.layers & self.mask != 0
    }
}

impl Default for Filter {
    fn default() -> Self {
        Filter::DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pair_collides_only_when_each_side_wants_the_other() {
        let (walls, crates) = (1 << 0, 1 << 1);
        let wall = Filter { layers: walls, mask: ALL_LAYERS };
        let ghost = Filter { layers: crates, mask: walls };
        let other_crate = Filter { layers: crates, mask: ALL_LAYERS };
        assert!(ghost.meets(wall) && wall.meets(ghost));
        assert!(!ghost.meets(other_crate) && !other_crate.meets(ghost), "one side refusing is enough, both ways");
        assert!(Filter::DEFAULT.meets(Filter::DEFAULT));
        assert!(!Filter { layers: 0, mask: ALL_LAYERS }.meets(Filter::DEFAULT), "in no layer: collides with nothing");
        assert!(!Filter { layers: DEFAULT_LAYER, mask: 0 }.meets(Filter::DEFAULT), "a mask of none: nothing");
    }
}
