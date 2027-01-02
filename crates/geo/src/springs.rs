//! Parts of a mesh that give way, as the branches of a tree do to the wind.
//!
//! Each is held at one end by another, or by what never moves, and bends from
//! there like a rod: not at all where it is held, most at its other end. All
//! that it carries goes along: a twig moves with its limb and swings on it by
//! itself.

use crate::Mesh;
use em_base::{Xf, V3};
use std::ops::Range;

#[derive(Clone, Debug)]
pub struct Spring {
    /// The one that holds it, which comes before it; none if it stands by
    /// itself.
    pub on: Option<u32>,
    /// Where it is held, which way it points from there, and how long it is.
    pub at: V3,
    pub dir: V3,
    pub len: f32,
    /// How much it gives way, relative to living wood in leaf.
    pub soft: f32,
    /// How freely it flutters on its stalk: 0 for wood, 1 for an ordinary
    /// leaf, more for a petioled one such as birch or aspen.
    pub flutter: f32,
    /// Corners of the mesh that it consists of.
    pub corners: Range<u32>,
}

impl Spring {
    /// Everything that sets it apart from others.
    pub(crate) fn numbers(&self) -> [f32; 12] {
        let Range { start, end } = self.corners;
        let on = self.on.map_or(-1.0, |i| i as f32);
        [on, self.at.x, self.at.y, self.at.z, self.dir.x, self.dir.y, self.dir.z, self.len, self.soft, self.flutter, start as f32, end as f32]
    }

    /// The same after `corners` and `springs` others have been put before it.
    pub(crate) fn after(&self, corners: u32, springs: u32) -> Spring {
        let Range { start, end } = self.corners;
        Spring { on: self.on.map(|i| i + springs), corners: start + corners..end + corners, ..*self }
    }

    pub(crate) fn transformed(&self, m: &Xf) -> Spring {
        Spring { at: m.point(self.at), dir: m.vector(self.dir).norm(), len: self.len * m.mean_scale(), corners: self.corners.clone(), ..*self }
    }

    /// How much of its turn has come about where it passes `p`, and the way
    /// that takes `p` if its end turns by `turn`.
    fn bend(&self, p: V3, turn: V3) -> (f32, V3) {
        let from = p - self.at;
        let part = (from.dot(self.dir) / self.len.max(1e-6)).clamp(0.0, 1.0);
        (part, turn.cross(from) * (0.5 * part))
    }
}

/// Where a bent spring has gone as a whole, before it bends itself.
#[derive(Copy, Clone)]
struct Way {
    /// How far it has turned with what holds it, and where that takes its
    /// corners.
    before: V3,
    all: Xf,
    /// How far its own end turns.
    turn: V3,
}

impl Way {
    fn new(s: &Spring, held: Option<(&Spring, &Way)>, turn: V3) -> Way {
        let (before, at) = held.map_or((V3::ZERO, s.at), |(by, w)| {
            let (part, way) = by.bend(s.at, w.turn);
            (w.before + w.turn * part, w.all.point(s.at + way))
        });
        let angle = before.len();
        let all = Xf::translate(at) * Xf::rotate(before / angle.max(1e-12), angle) * Xf::translate(-s.at);
        Way { before, all, turn }
    }
}

impl Mesh {
    /// The mesh with every spring bent, on its way from one state to another
    /// while the shutter is open. `turn` tells for both how far the end of a
    /// spring turns, as a vector about whose direction it does so by its
    /// length in radians. It is called in order: what holds a spring comes
    /// before it.
    pub fn bent(&self, mut turn: impl FnMut(usize, &Spring) -> [V3; 2]) -> Mesh {
        let mut out = Mesh { springs: Default::default(), ..self.clone() };
        // It may be growing at the same time.
        out.motion.resize(self.p.len(), V3::ZERO);
        let mut ways: Vec<[Way; 2]> = Vec::with_capacity(self.springs.len());
        for (k, s) in self.springs.iter().enumerate() {
            let turns = turn(k, s);
            let way = [0, 1].map(|end| {
                let held = s.on.map(|i| (&self.springs[i as usize], &ways[i as usize][end]));
                Way::new(s, held, turns[end])
            });
            for i in s.corners.clone().map(|i| i as usize) {
                let (p, n) = (self.p[i], self.n[i]);
                let [(part, open), (_, close)] = way.map(|w| {
                    let (part, bend) = s.bend(p, w.turn);
                    (part, w.all.point(p + bend))
                });
                out.p[i] = open;
                out.n[i] = way[0].all.vector(n + way[0].turn.cross(n) * part).norm();
                out.motion[i] += close - open;
            }
            ways.push(way);
        }
        out
    }

    /// Stems that lean do not tip over like poles: they stand upright at the
    /// foot and lean the more the higher up. `lean` tells for the beginning and
    /// the end of the exposure how far each cm of height is off to the side;
    /// the top is where that puts it, all below it stays behind, like a rod
    /// that is pushed at its end.
    pub fn curve(&mut self, lean: [V3; 2]) {
        let top = self.p.iter().fold(1e-3f32, |h, p| h.max(p.y));
        self.motion.resize(self.p.len(), V3::ZERO);
        for (p, m) in self.p.iter_mut().zip(&mut self.motion) {
            let s = (p.y / top).max(0.0);
            let behind = -p.y.max(0.0) * (1.0 - s * (3.0 - s) * 0.5);
            *p += lean[0] * behind;
            *m += (lean[1] - lean[0]) * behind;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::v3;

    /// Two rods, the second one standing on the end of the first.
    fn rods() -> Mesh {
        let mut m = Mesh::default();
        for (k, (from, to)) in [(V3::ZERO, v3(0.0, 10.0, 0.0)), (v3(0.0, 10.0, 0.0), v3(5.0, 10.0, 0.0))].into_iter().enumerate() {
            let first = m.p.len() as u32;
            for p in [from, (from + to) * 0.5, to] {
                m.push(p, V3::Z, [0.0; 2]);
            }
            let way = to - from;
            std::sync::Arc::make_mut(&mut m.springs).push(Spring {
                on: (k > 0).then_some(0),
                at: from,
                dir: way.norm(),
                len: way.len(),
                soft: 1.0,
                flutter: 0.0,
                corners: first..first + 3,
            });
        }
        m
    }

    #[test]
    fn what_is_carried_goes_along() {
        let a = 0.2f32;
        let bent = rods().bent(|k, _| if k == 0 { [V3::Z * a, V3::ZERO] } else { [V3::ZERO; 2] });
        let near = |p: V3, q: V3| assert!((p - q).len() < 1e-4, "{p:?} {q:?}");
        // As the shutter closes all of it is straight again.
        rods().p.iter().zip(bent.p.iter().zip(&bent.motion)).for_each(|(p, (q, m))| near(*p, *q + *m));
        // A rod bends the more the farther it is from where it is held.
        near(bent.p[0], V3::ZERO);
        near(bent.p[1], v3(-5.0 * a * 0.25, 5.0, 0.0));
        near(bent.p[2], v3(-10.0 * a * 0.5, 10.0, 0.0));
        // What stands on its end turns as far as the end does.
        near(bent.p[3], bent.p[2]);
        near(bent.p[5], bent.p[2] + v3(a.cos(), a.sin(), 0.0) * 5.0);
    }

    #[test]
    fn stems_lean_the_more_the_higher_up() {
        let mut m = Mesh::default();
        for y in [-1.0, 0.0, 10.0, 25.0, 50.0] {
            m.push(v3(0.0, y, 0.0), V3::Z, [0.0; 2]);
        }
        m.curve([V3::X * 0.2, V3::ZERO]);
        // Added to a lean of .2 it leaves foot and top where they are.
        let x: Vec<f32> = m.p.iter().map(|p| p.x + 0.2 * p.y.max(0.0)).collect();
        assert!(x[0] == 0.0 && x[1] == 0.0 && (x[4] - 10.0).abs() < 1e-4, "{x:?}");
        assert!(x[2] < 0.08 * 10.0 && (x[3] - 10.0 * 0.3125).abs() < 1e-4, "{x:?}");
        // As the shutter closes it stands straight.
        assert!(m.p.iter().zip(&m.motion).all(|(p, m)| (*p + *m).x.abs() < 1e-5));
    }

    #[test]
    fn springs_stay_with_their_mesh() {
        let turn = Xf::translate(v3(3.0, 1.0, -2.0)) * Xf::rotate(V3::Y, 1.1) * Xf::scale(V3::splat(2.0));
        let mut wood = Mesh::default();
        for x in [0.0, 1.0, 2.0] {
            wood.push(v3(x, 0.0, 0.0), V3::Y, [0.0; 2]);
        }
        wood.append(&rods());
        wood.append(&rods());
        wood.transform(&turn);
        let still = wood.bent(|_, _| [V3::ZERO; 2]);
        assert!(still.p.iter().zip(&wood.p).all(|(a, b)| (*a - *b).len() < 1e-4));
        // Only the outer rod of the second pair.
        let bent = wood.bent(|k, s| [if k == 3 { s.dir.cross(V3::Y) } else { V3::ZERO }; 2]);
        let moved: Vec<usize> = (0..wood.p.len()).filter(|&i| (bent.p[i] - wood.p[i]).len() > 1e-3).collect();
        assert_eq!(moved, [13, 14]);
        let s = &wood.springs[3];
        assert!((s.len - 10.0).abs() < 1e-3 && (wood.p[14] - s.at - s.dir * s.len).len() < 1e-3, "{s:?}");
    }
}
