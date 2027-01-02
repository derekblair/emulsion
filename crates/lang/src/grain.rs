//! How fine things have to be. A film is made for a lens that may come close and for light that shows every edge. A picture of
//! shapes is looked at once, from one place, and what is smaller than its points takes time and shows nothing. So every
//! statement of a film, and of the place around it, is made as coarse as it is seen.

use crate::group::Group;
use em_base::{hash, Aabb, Xf, V3};
use std::collections::HashMap;

/// Before anybody knows from where a thing is seen its surface may be this far from where it should be, cm: that tells how large
/// it is, what stands on it, and where the camera goes.
const ROUGH: f32 = 0.2;
/// Coarser initial leeway for a quick sketch so out-of-frame scenery stays light while
/// everything inside the frame refines to sub-pixel accuracy on the second pass.
const ROUGH_SKETCH: f32 = 1.0;

/// How far from its place the surface of what is made may be. A film has no such leeway.
#[derive(Clone, Default)]
pub struct Grain {
    /// For what is made just now, in its own centimetres; 0 where everything is as fine as in a film.
    pub leeway: f32,
    /// Something was made coarser for that.
    pub coarse: bool,
    /// The angle below which nothing is wanted of land and water: there is no such angle in a film.
    pub point: f32,
    /// For every statement by itself, and for those of which nothing is known.
    own: HashMap<u64, f32>,
    usual: f32,
    lots: Vec<Lot>,
    /// Nobody has looked yet, and whether something waits for that.
    first: bool,
    waits: bool,
}

/// Boxes around what a statement has made, at most.
const BOXES: usize = 64;

/// What has become of a statement that could be finer.
#[derive(Clone)]
struct Lot {
    id: u64,
    leeway: f32,
    /// Where all of it is, and how much larger it stands there than it was made.
    pieces: Vec<(Aabb, f32)>,
}

impl Grain {
    /// For a first look at what there is.
    pub fn rough() -> Grain {
        Grain { usual: ROUGH, first: true, ..Grain::default() }
    }

    /// For a quick sketch's first pass before the camera view refines what is in frame.
    pub fn rough_for_sketch() -> Grain {
        Grain { usual: ROUGH_SKETCH, first: true, ..Grain::default() }
    }

    /// Whether surfaces may be made coarser than a film asks for.
    pub(crate) fn is_active(&self) -> bool {
        self.usual > 0.0
    }

    /// Whether this is the rough initial pass before the camera view is known.
    pub(crate) fn is_first(&self) -> bool {
        self.first
    }

    /// Whether something can wait until it is known what there is: what grows for the lens of a shot takes long and tells nothing
    /// about how near everything else is.
    pub fn waits(&mut self) -> bool {
        self.waits |= self.first;
        self.first
    }

    /// What is made from here on belongs to the statement `id`.
    pub fn begin(&mut self, id: u64) {
        self.leeway = if self.usual > 0.0 { *self.own.get(&id).unwrap_or(&self.usual) } else { 0.0 };
        self.coarse = false;
    }

    /// The statement `id` has made `all`.
    pub fn done(&mut self, id: u64, all: &Group) {
        if self.first && self.coarse {
            // What falls comes to lie below where it was let go.
            let falls = !all.sims.is_empty();
            let mut pieces: Vec<(Aabb, f32)> = all.solids().map(|(p, xf)| (p.shape.bounds().transformed(&xf), xf.mean_scale())).collect();
            pieces.iter_mut().filter(|_| falls).for_each(|(b, _)| b.grow(V3 { y: b.lo.y.min(0.0), ..b.lo }));
            let both = |a: (Aabb, f32), b: &(Aabb, f32)| (a.0.union(&b.0), a.1.max(b.1));
            let pieces = pieces.chunks(pieces.len() / BOXES + 1).map(|some| some.iter().fold((Aabb::EMPTY, 1e-3), both)).collect();
            self.lots.push(Lot { id, leeway: self.leeway, pieces });
        }
        self.begin(0);
    }

    /// The number of statements finished so far, and moving those that came after.
    pub fn lots(&self) -> usize {
        self.lots.len()
    }

    pub fn moved(&mut self, from: usize, m: &Xf) {
        let size = m.mean_scale();
        self.lots[from..].iter_mut().flat_map(|l| &mut l.pieces).for_each(|p| *p = (p.0.transformed(m), p.1 * size));
    }

    /// Whatever `sees` tells of a box in which something is, namely how far from its place its surface could be before anybody
    /// saw it, everything is made like that from now on. Returns whether anything has to be made again for it, or has waited.
    pub fn suit(&mut self, sees: impl Fn(&Aabb) -> f32) -> bool {
        let lots = std::mem::take(&mut self.lots);
        self.first = false;
        self.own = lots.iter().map(|l| (l.id, l.leeway)).collect();
        for l in &lots {
            // In steps, so that things of a kind that are about as far away are made only once.
            let least = l.pieces.iter().map(|(b, size)| sees(b) / size).fold(f32::INFINITY, f32::min);
            let own = self.own.get_mut(&l.id).expect("it is there");
            // Who sees everything has it as a film does.
            *own = if least > 0.0 { own.min((0.5 * (2.0 * least.log2()).floor()).exp2()) } else { 0.0 };
        }
        std::mem::take(&mut self.waits) || lots.iter().any(|l| self.own[&l.id] < l.leeway)
    }

    /// What was made with this leeway is kept apart from the same thing as fine as in a film.
    pub fn key(&self, key: u64) -> u64 {
        if self.leeway > 0.0 { hash::combine64(key, self.leeway.to_bits() as u64) } else { key }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::v3;

    /// What two statements have come to, each with a box around it.
    fn seen(near: f32, far: f32) -> (bool, Grain) {
        let mut g = Grain::rough();
        for (id, x) in [(1, 0.0), (2, 50.0)] {
            g.begin(id);
            assert_eq!(g.leeway, ROUGH);
            g.coarse = true;
            let of = |y: f32| (Aabb::new(v3(x, y, 0.0), v3(x + 1.0, y + 1.0, 1.0)), 1.0);
            g.lots.push(Lot { id, leeway: g.leeway, pieces: vec![of(0.0), of(7.0)] });
        }
        let again = g.suit(|b| if b.lo.x < 10.0 && b.lo.y < 5.0 { near } else { far });
        (again, g)
    }

    #[test]
    fn everything_is_made_as_fine_as_it_is_seen_and_no_finer() {
        let (again, mut g) = seen(0.03, 9.0);
        let mut of = |id: u64| {
            g.begin(id);
            g.leeway
        };
        // What is far away is good enough as it is, and what nobody has heard of is as coarse as at first.
        assert!(again && of(1) <= 0.03 && of(1) > 0.02 && of(2) == ROUGH && of(3) == ROUGH);
        assert!(!seen(f32::INFINITY, 0.3).0);
        // Nearly the same is the same, so that it is made only once.
        let key = |near: f32| {
            let (_, mut g) = seen(near, 9.0);
            g.begin(1);
            g.key(7)
        };
        assert!(key(0.030) == key(0.031) && key(0.030) != key(0.05));
        // What waits for the first look is there at the second.
        let mut g = Grain::rough();
        assert!(g.waits() && g.suit(|_| 9.0) && !g.waits() && !g.suit(|_| 9.0));
        // A film knows nothing of all this.
        let mut film = Grain::default();
        film.begin(1);
        assert!(film.leeway == 0.0 && film.key(7) == 7 && !film.waits() && !film.suit(|_| 0.001));
        // Nor does who wants to see every triangle.
        let (again, mut g) = seen(0.0, 9.0);
        g.begin(1);
        assert!(again && g.leeway == 0.0);
    }

    #[test]
    fn what_a_place_is_made_of_goes_with_it() {
        let (_, mut g) = seen(9.0, 9.0);
        for id in [1, 2] {
            g.lots.push(Lot { id, leeway: 0.1, pieces: vec![(Aabb::new(V3::ZERO, V3::splat(1.0)), 1.0)] });
        }
        g.moved(1, &(Xf::translate(v3(0.0, 0.0, 8.0)) * Xf::scale(V3::splat(2.0))));
        let (still, moved) = (&g.lots[0].pieces[0], &g.lots[1].pieces[0]);
        assert!(still.0.lo.z == 0.0 && still.1 == 1.0);
        assert!((moved.0.hi - v3(2.0, 2.0, 10.0)).len() < 1e-4 && (moved.1 - 2.0).abs() < 1e-4);
    }
}
