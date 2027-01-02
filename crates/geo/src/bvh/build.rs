//! Building an 8-wide BVH from primitive boxes or an indexed generator.

use super::bin::{centroid_bounds, children, hang, is_valid_box, split, Box8, Inner, Part, Prim, LOST};
use super::{Bvh8, Node, LEAF, WIDE};
use em_base::{par, v3, Aabb};

impl Node {
    /// Without children: their boxes are turned inside out.
    pub(super) const EMPTY: Node = {
        let (inf, ninf) = ([f32::INFINITY; WIDE], [f32::NEG_INFINITY; WIDE]);
        Node { b: [inf, ninf, inf, ninf, inf, ninf], child: [LEAF; WIDE] }
    };

    /// Turned inside out where there is no child.
    pub(super) fn child_box(&self, i: usize) -> Aabb {
        let at = |side: usize| self.b[side][i];
        Aabb::new(v3(at(0), at(2), at(4)), v3(at(1), at(3), at(5)))
    }

    pub(super) fn set(&mut self, i: usize, b: &Aabb) {
        for axis in 0..3 {
            self.b[axis * 2][i] = b.lo[axis];
            self.b[axis * 2 + 1][i] = b.hi[axis];
        }
    }
}

impl Bvh8 {
    /// Build over `boxes`. `leaf_max` is how many primitives one leaf test
    /// handles; `pack` turns a leaf's primitive ids into its payload (31 bits).
    pub fn build(boxes: &[Aabb], leaf_max: usize, mut pack: impl FnMut(&[u32]) -> u32) -> Bvh8 {
        let mut prims: Vec<Prim> = Vec::with_capacity(boxes.len());
        let mut cb = Box8::empty();
        for (i, &b) in boxes.iter().enumerate() {
            if is_valid_box(&b) {
                cb = cb.grow_point(b.lo + b.hi);
                prims.push(Prim::new(&b, i as u32));
            }
        }
        Bvh8::build_prims(prims, cb, leaf_max, &mut pack)
    }

    /// Build directly from an indexed box generator without a temporary slice
    /// of boxes, populating primitives and centroid bounds in parallel.
    pub(crate) fn build_from(n: usize, box_of: impl Fn(usize) -> Aabb + Sync, leaf_max: usize, mut pack: impl FnMut(&[u32]) -> u32) -> Bvh8 {
        if n == 0 {
            return Bvh8::default();
        }
        const BATCH: usize = 4096;
        let mut prims = vec![Prim::ZERO; n];
        let summary = std::sync::Mutex::new((Box8::empty(), false));
        par::chunks_mut(&mut prims, BATCH, |chunk, slice| {
            let base = chunk * BATCH;
            let mut cb = Box8::empty();
            let mut any_empty = false;
            for (k, dst) in slice.iter_mut().enumerate() {
                let i = base + k;
                let b = box_of(i);
                if is_valid_box(&b) {
                    cb = cb.grow_point(b.lo + b.hi);
                } else {
                    any_empty = true;
                }
                *dst = Prim::new(&b, i as u32);
            }
            let mut g = summary.lock().unwrap();
            g.0 = g.0.union(cb);
            g.1 |= any_empty;
        });
        let (mut cb, any_empty) = summary.into_inner().unwrap();
        if any_empty {
            prims.retain(|p| p.is_valid());
            cb = centroid_bounds(&prims);
        }
        Bvh8::build_prims(prims, cb, leaf_max, &mut pack)
    }

    fn build_prims(mut prims: Vec<Prim>, cb: Box8, leaf_max: usize, pack: &mut dyn FnMut(&[u32]) -> u32) -> Bvh8 {
        if prims.is_empty() {
            return Bvh8::default();
        }
        // Stopping binary splits at `leaf_max` keeps wide leaves full instead of
        // splitting them into half-empty packets, skipping most inner nodes.
        let stop = leaf_max.max(1);
        let cap = if prims.len() <= stop {
            0
        } else if stop <= 1 {
            prims.len() - 1
        } else {
            prims.len() / (stop / 2).max(1) + 16
        };
        let mut arena = Vec::with_capacity(cap);
        let (bounds, _) = split(&mut prims, cb, 0, leaf_max, stop, 0, &mut arena);
        let root = if arena.is_empty() { Part::Leaf(0, prims.len() as u32) } else { Part::Inner(arena.len() as u32 - 1) };
        let mut out = Bvh8 { nodes: Vec::with_capacity(prims.len() / (stop * 3) + 8), bounds: bounds.to_aabb() };
        out.widen(&arena, &prims, root, stop as u32, pack);
        out
    }

    /// The same tree around primitives that have moved: `leaf` tells the box
    /// of a payload. It stays a good tree while neighbours stay neighbours.
    pub fn refit(&self, leaf: impl Fn(u32) -> Aabb) -> Bvh8 {
        let mut out = self.clone();
        out.refit_in_place(leaf);
        out
    }

    /// Update all node boxes in place around primitives that have moved.
    pub fn refit_in_place(&mut self, leaf: impl Fn(u32) -> Aabb) {
        self.refit_in_place_dyn(&leaf);
    }

    #[inline(never)]
    fn refit_in_place_dyn(&mut self, leaf: &dyn Fn(u32) -> Aabb) {
        let mut around = vec![Aabb::EMPTY; self.nodes.len()];
        // Nodes come before what hangs below them.
        for (k, node) in self.nodes.iter_mut().enumerate().rev() {
            for i in 0..WIDE {
                // Places left empty have a box turned inside out.
                if node.b[0][i] > node.b[1][i] {
                    continue;
                }
                let c = node.child[i];
                let b = if c & LEAF != 0 { leaf(c & !LEAF) } else { around[c as usize] };
                node.set(i, &b);
                around[k] = around[k].union(&b);
            }
        }
        self.bounds = around.first().copied().unwrap_or(Aabb::EMPTY);
    }

    /// How many boxes a ray meets on average that meets the whole.
    pub fn cost(&self) -> f32 {
        let all: f32 = self.nodes.iter().map(|n| (0..WIDE).map(|i| n.child_box(i).half_area()).sum::<f32>()).sum();
        all / self.bounds.half_area().max(f32::MIN_POSITIVE)
    }

    /// Whether a tree over boxes one by one surely has them all right under its root, if half
    /// the area of each is at least and at most what it says here.
    ///
    /// Up to eight fit under one node. Another node in between costs extra, at least as much as
    /// the second smallest of them is large, so there is none. Only next to something very much
    /// larger that is lost in the rounding, and then there may be one.
    pub fn is_flat(sizes: impl Iterator<Item = [f32; 2]>) -> bool {
        let (mut least, mut all) = (vec![], 0.0);
        // One too many tells enough.
        for [at_least, at_most] in sizes.take(WIDE + 1) {
            least.push(at_least);
            all += at_most;
        }
        least.sort_by(f32::total_cmp);
        least.len() < 2 || least.len() <= WIDE && least[1] > all * LOST
    }

    /// Add the wide node that stands for `part`, and all below it.
    fn widen(&mut self, arena: &[Inner], prims: &[Prim], part: Part, stop: u32, pack: &mut dyn FnMut(&[u32]) -> u32) -> u32 {
        let mut kids = [Part::Leaf(0, 0); WIDE];
        let mut count = 0;
        match part {
            Part::Inner(idx) if !arena[idx as usize].is_leaf() => {
                let node = &arena[idx as usize];
                let k = node.first[0] as usize;
                let (l, r) = children(idx, node, stop);
                hang(arena, l, k - 1, stop, &mut kids, &mut count);
                hang(arena, r, WIDE - 1 - k, stop, &mut kids, &mut count);
            }
            _ => {
                kids[0] = part;
                count = 1;
            }
        }
        let at = self.nodes.len();
        self.nodes.push(Node::EMPTY);
        for i in 0..count {
            let t = kids[i];
            let (c, b) = if t.is_leaf(arena) {
                let (start, len, known) = match t {
                    Part::Leaf(s, n) => (s as usize, n as usize, None),
                    Part::Inner(idx) => {
                        let node = &arena[idx as usize];
                        (node.start as usize, node.count() as usize, Some(node.b))
                    }
                };
                let slice = &prims[start..start + len];
                let b = known.unwrap_or_else(|| {
                    let mut acc = slice[0].box8();
                    for p in &slice[1..] {
                        acc = acc.union(p.box8());
                    }
                    acc.to_aabb()
                });
                let payload = LEAF | if slice.len() <= WIDE {
                    let mut buf = [0u32; WIDE];
                    for (dst, p) in buf.iter_mut().zip(slice) {
                        *dst = p.id();
                    }
                    pack(&buf[..slice.len()])
                } else {
                    let buf: Vec<u32> = slice.iter().map(|p| p.id()).collect();
                    pack(&buf)
                };
                (payload, b)
            } else {
                let Part::Inner(idx) = t else { unreachable!() };
                (self.widen(arena, prims, t, stop, pack), arena[idx as usize].b)
            };
            self.nodes[at].set(i, &b);
            self.nodes[at].child[i] = c;
        }
        at as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::{hash::Rng, V3};

    #[test]
    fn few_boxes_hang_side_by_side_unless_one_is_very_much_larger() {
        let mut rng = Rng::new(5);
        let (mut flat, mut deep) = ([0; 2], 0);
        for k in 0..20_000 {
            // From crumbs of a hundredth to a sea of a million.
            let any = |rng: &mut Rng, by: f32| v3(rng.range(-by, by), rng.range(-by, by), rng.range(-by, by));
            let boxes: Vec<Aabb> = (0..2 + k % 7)
                .map(|_| {
                    let (at, size) = (any(&mut rng, 50.0), V3::splat(10f32.powf(rng.range(-2.0, if k % 2 == 0 { 6.0 } else { 1.0 }))));
                    Aabb::new(at, at + (size * any(&mut rng, 1.0)).map(f32::abs))
                })
                .collect();
            let nodes = Bvh8::build(&boxes, 1, |b| b[0]).nodes.len();
            if Bvh8::is_flat(boxes.iter().map(|b| [b.half_area(); 2])) {
                assert_eq!(nodes, 1, "{boxes:?}");
                flat[k % 2] += 1;
            } else {
                deep += (nodes > 1) as u32;
            }
        }
        assert!(flat[0] > 1000 && flat[1] > 5000 && deep > 20, "{flat:?} {deep}");
        let mut seen = 0;
        assert!(!Bvh8::is_flat((0..100).map(|_| [1.0; 2]).inspect(|_| seen += 1)));
        assert_eq!(seen, WIDE + 1, "it looks at no more of them than it has to");
    }

    #[test]
    fn arena_handles_edge_counts_and_coincident_boxes() {
        let mut rng = Rng::new(19);
        for n in [0, 1, 2, 3, 7, 8, 9, 17, 257] {
            let boxes: Vec<Aabb> = (0..n)
                .map(|_| {
                    let c = v3(rng.range(-10.0, 10.0), rng.range(-10.0, 10.0), rng.range(-10.0, 10.0));
                    Aabb::new(c - v3(0.2, 0.2, 0.2), c + v3(0.2, 0.2, 0.2))
                })
                .collect();
            for leaf_max in [1, 8, 12] {
                let mut seen = vec![false; n];
                let mut leaves = 0u32;
                let bvh = Bvh8::build(&boxes, leaf_max, |ids| {
                    assert!(!ids.is_empty() && ids.len() <= leaf_max);
                    for &id in ids {
                        assert!(!seen[id as usize]);
                        seen[id as usize] = true;
                    }
                    leaves += 1;
                    leaves - 1
                });
                assert!(seen.iter().all(|&s| s));
                if n > 0 {
                    assert!(bvh.cost().is_finite());
                }
            }
        }
        // Coincident centroids must still split cleanly.
        let same = vec![Aabb::new(v3(-1.0, -1.0, -1.0), v3(1.0, 1.0, 1.0)); 64];
        let mut count = 0usize;
        let _ = Bvh8::build(&same, 8, |ids| {
            count += ids.len();
            0
        });
        assert_eq!(count, 64);

        // `build_from` matches `build` cost and skips empty boxes.
        let mut mixed: Vec<Aabb> = (0..120)
            .map(|i| {
                if i % 11 == 0 {
                    Aabb::EMPTY
                } else {
                    let c = v3(rng.range(-5.0, 5.0), rng.range(-5.0, 5.0), rng.range(-5.0, 5.0));
                    Aabb::new(c - v3(0.3, 0.3, 0.3), c + v3(0.3, 0.3, 0.3))
                }
            })
            .collect();
        mixed.push(Aabb::EMPTY);
        let mut leaves_a = 0u32;
        let a = Bvh8::build(&mixed, 8, |_| {
            leaves_a += 1;
            leaves_a - 1
        });
        let mut leaves_b = 0u32;
        let b = Bvh8::build_from(mixed.len(), |i| mixed[i], 8, |_| {
            leaves_b += 1;
            leaves_b - 1
        });
        assert_eq!(leaves_a, leaves_b);
        assert!((a.cost() - b.cost()).abs() < 1e-5, "{} vs {}", a.cost(), b.cost());
    }
}
