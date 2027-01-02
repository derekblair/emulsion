//! Indexed triangle meshes.

use crate::weld::firsts;
use crate::Spring;
use em_base::hash;
use em_base::{Aabb, Xf, V3};
use std::array::from_fn;
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub p: Vec<V3>,
    /// Shading normals, one per vertex.
    pub n: Vec<V3>,
    /// Surface coordinates in centimetres where the generator can manage it.
    pub uv: Vec<[f32; 2]>,
    pub tri: Vec<[u32; 3]>,
    /// Material slot per triangle; empty means slot 0 everywhere.
    pub slot: Vec<u8>,
    /// How far each vertex travels while the shutter is open, starting from
    /// `p`: one entry per vertex, or empty for a mesh that keeps its shape.
    pub motion: Vec<V3>,
    /// Change in each vertex shading normal while the shutter is open, starting
    /// from `n`: empty unless shading normals deform within a frame.
    pub normal_motion: Vec<V3>,
    /// What in it gives way to the wind. Lost when it is cut or refined.
    pub springs: Arc<Vec<Spring>>,
}

const NONE: u32 = u32::MAX;

/// What is in the very same place.
pub(crate) fn exactly(p: V3) -> [u32; 3] {
    [p.x, p.y, p.z].map(|c| (c + 0.0).to_bits())
}

/// What is in the same place but for rounding.
pub(crate) fn nearly(p: V3) -> [u32; 3] {
    exactly(p.map(|c| (c * 1e4).round()))
}

impl Mesh {
    /// The most triangles that one shape has: what grows piece by piece ends
    /// there.
    pub const MOST: usize = 4_000_000;

    pub fn is_full(&self) -> bool {
        self.tri.len() >= Mesh::MOST
    }

    /// For every vertex the number of the first one in the same place.
    pub(crate) fn welded(&self, place: impl Fn(V3) -> [u32; 3]) -> Vec<u32> {
        firsts(&self.p, place)
    }

    /// Stands for one that would come to more than that.
    pub fn full() -> Mesh {
        Mesh { tri: vec![[0; 3]; Mesh::MOST], ..Mesh::default() }
    }

    /// Extent over the whole shutter interval.
    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        self.p.iter().for_each(|&p| b.grow(p));
        self.p.iter().zip(&self.motion).for_each(|(&p, &m)| b.grow(p + m));
        b
    }

    /// An empty one with room for so many vertices and triangles.
    pub fn with_room(vertices: usize, triangles: usize) -> Mesh {
        Mesh { p: Vec::with_capacity(vertices), n: Vec::with_capacity(vertices), uv: Vec::with_capacity(vertices), tri: Vec::with_capacity(triangles), ..Mesh::default() }
    }

    pub fn push(&mut self, p: V3, n: V3, uv: [f32; 2]) -> u32 {
        self.p.push(p);
        self.n.push(n);
        self.uv.push(uv);
        self.p.len() as u32 - 1
    }

    pub fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.tri.push([a, b, c]);
        self.tri.push([a, c, d]);
    }

    /// The same corners joined in the same way as in `o`, wherever they are?
    pub fn is_built_like(&self, o: &Mesh) -> bool {
        self.p.len() == o.p.len() && self.tri == o.tri
    }

    /// A number for all there is to it: for one that differs anywhere it is
    /// another number.
    pub fn key(&self) -> u64 {
        let all = [&self.p, &self.n, &self.motion].into_iter().flatten().flat_map(|v| [v.x, v.y, v.z]);
        let all = all.chain(self.uv.iter().flatten().copied()).chain(self.springs.iter().flat_map(Spring::numbers)).map(f32::to_bits);
        let all = all.chain(self.tri.iter().flatten().copied()).chain(self.slot.iter().map(|s| *s as u32));
        all.fold(self.p.len() as u64, |key, n| hash::combine64(key, n as u64))
    }

    pub fn slot_of(&self, t: usize) -> u8 {
        self.slot.get(t).copied().unwrap_or(0)
    }

    pub fn transform(&mut self, m: &Xf) {
        let inv = m.inverse();
        self.p.iter_mut().for_each(|p| *p = m.point(*p));
        self.motion.iter_mut().for_each(|v| *v = m.vector(*v));
        self.n.iter_mut().for_each(|n| *n = inv.normal_by_inverse(*n).norm());
        if !self.springs.is_empty() {
            self.springs = Arc::new(self.springs.iter().map(|s| s.transformed(m)).collect());
        }
        if m.det() < 0.0 {
            self.tri.iter_mut().for_each(|t| t.swap(1, 2));
        }
    }

    pub fn append(&mut self, o: &Mesh) {
        if !(self.slot.is_empty() && o.slot.is_empty()) {
            self.slot.resize(self.tri.len(), 0);
            self.slot.extend((0..o.tri.len()).map(|t| o.slot_of(t)));
        }
        let base = self.p.len() as u32;
        if !(self.motion.is_empty() && o.motion.is_empty()) {
            self.motion.resize(self.p.len(), V3::ZERO);
            self.motion.extend_from_slice(&o.motion);
            self.motion.resize(self.p.len() + o.p.len(), V3::ZERO);
        }
        if !o.springs.is_empty() {
            let before = self.springs.len() as u32;
            Arc::make_mut(&mut self.springs).extend(o.springs.iter().map(|s| s.after(base, before)));
        }
        self.p.extend_from_slice(&o.p);
        self.n.extend_from_slice(&o.n);
        self.uv.extend_from_slice(&o.uv);
        self.tri.extend(o.tri.iter().map(|t| t.map(|i| i + base)));
    }

    /// The triangles that `keep` picks by their numbers, and their corners.
    pub fn part(&self, keep: impl Fn(usize) -> bool) -> Mesh {
        let mut to = vec![NONE; self.p.len()];
        let mut out = Mesh::default();
        for t in (0..self.tri.len()).filter(|&t| keep(t)) {
            let tri = self.tri[t].map(|i| {
                let k = i as usize;
                if to[k] == NONE {
                    to[k] = out.push(self.p[k], self.n[k], self.uv[k]);
                    out.motion.extend(self.motion.get(k));
                }
                to[k]
            });
            out.tri.push(tri);
            out.slot.extend(self.slot.get(t));
        }
        out
    }

    /// Corners of triangle `t` at shutter time `s` in [0, 1].
    #[inline(always)]
    pub fn corners(&self, t: usize, s: f32) -> [V3; 3] {
        self.tri[t].map(|i| match self.motion.get(i as usize) {
            Some(&m) => self.p[i as usize] + m * s,
            None => self.p[i as usize],
        })
    }

    /// Normal of triangle `t` at shutter time `s`, as long as twice its area.
    pub fn face_normal(&self, t: usize, s: f32) -> V3 {
        let [a, b, c] = self.corners(t, s);
        (b - a).cross(c - a)
    }

    /// Volume it encloses, if it is closed, and surface, as large as `m`
    /// makes it.
    pub fn measure(&self, m: &Xf) -> (f32, f32) {
        let (mut volume, mut area) = (0.0f64, 0.0f64);
        for t in 0..self.tri.len() {
            let [a, b, c] = self.corners(t, 0.0).map(|p| m.vector(p));
            volume += (a.dot(b.cross(c)) / 6.0) as f64;
            area += (0.5 * (b - a).cross(c - a).len()) as f64;
        }
        (volume.abs() as f32, area as f32)
    }

    /// Angles at the corners of a triangle: what it has to say in the normal at each.
    pub(crate) fn angles(&self, t: usize) -> [f32; 3] {
        let [a, b, c] = self.tri[t].map(|i| self.p[i as usize]);
        let (ab, bc, ca) = ((b - a).norm(), (c - b).norm(), (a - c).norm());
        [(ab, ca), (bc, ab), (ca, bc)].map(|(goes, comes)| (-goes.dot(comes)).clamp(-1.0, 1.0).acos())
    }

    /// Recompute vertex normals, splitting vertices where neighbouring faces
    /// meet at more than `crease` radians. Coincident vertices are treated as
    /// one, so generators need not weld.
    pub fn smooth(&mut self, crease: f32) {
        let count = self.tri.len() * 3;
        // The corners of all triangles, `3t + k`, sorted by where they stand. `ends` tells where those of every place begin, and where they
        // end once all are sorted in.
        let place = self.welded(nearly);
        let of = |tri: &[[u32; 3]], c: usize| place[tri[c / 3][c % 3] as usize] as usize;
        let mut ends = vec![0u32; self.p.len() + 1];
        (0..count).for_each(|c| ends[of(&self.tri, c) + 1] += 1);
        (1..ends.len()).for_each(|i| ends[i] += ends[i - 1]);
        let mut sorted = vec![0u32; count];
        for c in 0..count {
            let e = &mut ends[of(&self.tri, c)];
            sorted[*e as usize] = c as u32;
            *e += 1;
        }

        let face: Vec<V3> = (0..self.tri.len()).map(|t| self.face_normal(t, 0.0).norm()).collect();
        let angles: Vec<[f32; 3]> = (0..self.tri.len()).map(|t| self.angles(t)).collect();
        let cos = crease.cos();
        // Every normal there is, place by place, and the number of that of each corner.
        let mut own = vec![0u32; count];
        let mut normals: Vec<V3> = Vec::with_capacity(self.p.len());
        // The faces around a place, and what each has to say there.
        let mut say: Vec<(V3, V3)> = vec![];
        let (mut places, mut begin) = (0, 0);
        for end in ends {
            let g = &sorted[std::mem::replace(&mut begin, end as usize)..end as usize];
            if g.is_empty() {
                continue;
            }
            say.clear();
            say.extend(g.iter().map(|&c| (c as usize / 3, c as usize % 3)).map(|(t, k)| (face[t], face[t] * angles[t][k])));
            let about = |f: V3| say.iter().filter(|o| f.dot(o.0) >= cos).fold(V3::ZERO, |n, o| n + o.1);
            // Mostly all of them go on into one another, and one normal does for all.
            let one = say.iter().enumerate().all(|(i, a)| say[i..].iter().all(|b| a.0.dot(b.0) >= cos)) && about(say[0].0).len2() > 1e-20;
            let first = normals.len();
            for (k, &c) in g.iter().enumerate() {
                let mut at = first;
                if k == 0 || !one {
                    let n = about(say[k].0);
                    let n = if n.len2() > 1e-20 { n.norm() } else { say[k].0 };
                    at += normals[first..].iter().position(|o| *o == n).unwrap_or(normals.len() - first);
                    if at == normals.len() {
                        normals.push(n);
                    }
                }
                own[c as usize] = at as u32;
            }
            places += 1;
        }

        // Re-index: one vertex per distinct (old vertex, normal). Each knows
        // the one that was made of the same old vertex before it.
        let steps = |n: u32| {
            let V3 { x, y, z } = normals[n as usize];
            [x, y, z].map(|c| (c * 1024.0).round() as i32)
        };
        let room = self.p.len() + normals.len() - places;
        let mut out = Mesh { slot: std::mem::take(&mut self.slot), ..Mesh::with_room(room, self.tri.len()) };
        let mut last = vec![NONE; self.p.len()];
        let mut made: Vec<[u32; 2]> = Vec::with_capacity(room);
        for (tri, own) in self.tri.iter().zip(own.as_chunks::<3>().0) {
            let new = from_fn(|k| {
                let (v, n) = (tri[k] as usize, own[k]);
                let mut at = last[v];
                while at != NONE && made[at as usize][0] != n && steps(made[at as usize][0]) != steps(n) {
                    at = made[at as usize][1];
                }
                if at == NONE {
                    at = out.push(self.p[v], normals[n as usize], self.uv[v]);
                    out.motion.extend(self.motion.get(v));
                    made.push([n, std::mem::replace(&mut last[v], at)]);
                }
                at
            });
            out.tri.push(new);
        }
        *self = out;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::shapes;
    use em_base::v3;
    use std::collections::HashMap;

    /// Every corner gets the normal of the faces around it that it goes on into, however
    /// many vertices there are in its place, and corners share a vertex where they share that.
    #[test]
    fn normals_are_those_of_all_faces_that_go_on_into_each_other() {
        const CREASE: f32 = 0.6;
        let mut m = shapes::lathe(&[(0.0, 0.0), (1.0, 0.0), (1.2, 2.0), (1.0, 2.6), (0.0, 2.7)], 14);
        m.append(&shapes::rounded_box(v3(2.0, 1.0, 1.5), 0.2, 2));
        m.motion = m.p.iter().map(|p| v3(p.y, 0.0, 1.0)).collect();
        m.slot = (0..m.tri.len()).map(|t| (t % 5) as u8).collect();
        let old = m.clone();
        m.smooth(CREASE);
        assert_eq!((m.tri.len(), &m.slot, m.motion.len()), (old.tri.len(), &old.slot, m.p.len()));
        let corners = || (0..old.tri.len()).flat_map(|t| (0..3).map(move |k| (t, k)));
        let face = |t: usize| old.face_normal(t, 0.0).norm();
        let mut made = std::collections::BTreeSet::new();
        for (t, k) in corners() {
            let (v, was) = (m.tri[t][k] as usize, old.tri[t][k] as usize);
            assert_eq!((m.p[v], m.uv[v], m.motion[v]), (old.p[was], old.uv[was], old.motion[was]));
            let mut n = V3::ZERO;
            for (t2, k2) in corners().filter(|&(t2, k2)| (old.p[old.tri[t2][k2] as usize] - old.p[was]).len() < 1e-5) {
                if face(t).dot(face(t2)) >= CREASE.cos() {
                    n += face(t2) * old.angles(t2)[k2];
                }
            }
            assert!((m.n[v] - n.norm()).len() < 2e-3, "corner {k} of {t}");
            made.insert((was, exactly(m.n[v].map(|c| (c * 1024.0).round()))));
        }
        assert_eq!(made.len(), m.p.len(), "one vertex for each place and normal");
    }

    /// Volume by the divergence theorem, positive where faces point outwards.
    pub(crate) fn volume(m: &Mesh) -> f32 {
        let one = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| m.p[i as usize]);
            a.dot(b.cross(c)) as f64 / 6.0
        };
        m.tri.iter().map(one).sum::<f64>() as f32
    }

    /// Whether every edge, matched by where it lies, is used as often one way as
    /// the other.
    pub(crate) fn closed(m: &Mesh) -> bool {
        let key = |p: V3| [p.x, p.y, p.z].map(|c| (c * 1e3).round() as i32);
        let mut edges: HashMap<([i32; 3], [i32; 3]), i32> = HashMap::new();
        for t in &m.tri {
            for k in 0..3 {
                let (a, b) = (key(m.p[t[k] as usize]), key(m.p[t[(k + 1) % 3] as usize]));
                if a != b {
                    *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
                }
            }
        }
        edges.values().all(|&c| c == 0)
    }

    #[test]
    fn a_mesh_is_known_by_all_there_is_to_it() {
        let mut m = shapes::sphere(1.0, 8);
        m.slot = vec![0; m.tri.len()];
        assert_eq!(m.clone().key(), m.key());
        let changes: [fn(&mut Mesh); 7] = [
            |m| m.p[3].x += 0.1,
            |m| m.n[3].y += 0.1,
            |m| m.uv[3][0] += 0.1,
            |m| m.tri[3].swap(1, 2),
            |m| m.slot[3] = 1,
            |m| m.motion = vec![V3::Y; m.p.len()],
            |m| m.springs = Arc::new(vec![Spring { on: None, at: V3::ZERO, dir: V3::Y, len: 1.0, soft: 1.0, flutter: 0.0, corners: 0..9 }]),
        ];
        for (i, change) in changes.iter().enumerate() {
            let mut other = m.clone();
            change(&mut other);
            assert_ne!(other.key(), m.key(), "{i}");
        }
    }

    /// Editing a deforming mesh gives the same triangles, at the end of the
    /// shutter interval as at its start, as editing the two poses by hand.
    #[test]
    fn motion_follows_its_vertices() {
        let bend = |p: V3| v3(p.y * 0.3, -0.1 * p.x, p.x * p.z);
        let mut m = shapes::rounded_box(v3(2.0, 1.0, 1.5), 0.2, 2);
        m.motion = m.p.iter().map(|&p| bend(p)).collect();
        let mut end = m.clone();
        end.p = m.p.iter().map(|&p| p + bend(p)).collect();
        end.motion.clear();
        let still = shapes::sphere(0.5, 8);
        let turn = Xf::translate(v3(1.0, 2.0, 3.0)) * Xf::rotate(V3::Y, 0.7) * Xf::scale(v3(1.0, 2.0, 0.5));
        for x in [&mut m, &mut end] {
            x.append(&still);
            x.transform(&turn);
        }
        assert_eq!(m.motion.len(), m.p.len());
        let same = |a: &Mesh, b: &Mesh| {
            assert_eq!(a.tri.len(), b.tri.len());
            for t in 0..a.tri.len() {
                let (p, q) = (a.corners(t, 1.0), b.corners(t, 0.0));
                (0..3).for_each(|k| assert!((p[k] - q[k]).len() < 1e-4, "triangle {t}"));
            }
        };
        same(&m, &end);
        assert!((m.bounds().union(&end.bounds()).size() - m.bounds().size()).len() < 1e-4);
        // Splitting vertices at creases keeps the order of triangles.
        m.smooth(0.7);
        same(&m, &end);
        // Edge midpoints move like the edges they split.
        let coarse = end.p.len();
        m.displace(0.0, |s| vec![0.0; s.p.len()]);
        assert!(m.tri.len() > coarse && m.motion.len() == m.p.len());
        let area = |m: &Mesh, s: f32| (0..m.tri.len()).map(|t| m.face_normal(t, s).len()).sum::<f32>();
        assert!((area(&m, 1.0) / area(&end, 0.0) - 1.0).abs() < 1e-3);
    }
}
