//! Shapes, their placement, and scene-level ray queries.

mod pairs;

use crate::bvh::{Bvh8, Lines, Moving, Ray, Rays, Slabs};
use crate::contact::Vertex;
use crate::few::Runs;
use crate::mesh::Mesh;
use crate::plain::Plain;
use crate::strands::{StrandIndex, Strands};
use crate::Spring;
use em_base::simd::fetch;
use em_base::{par, v3, Aabb, Fx8, Mx8, Xf, Xf8, LANES, V3, V3x8};
use std::sync::{Arc, Mutex, OnceLock};

mod fan;

pub use fan::{Met, Near};

/// Eight triangles tested together. Unused lanes are degenerate and belong to
/// triangle `VACANT`.
#[derive(Clone)]
#[repr(C, align(64))]
struct Tri8 {
    v0: V3x8,
    e1: V3x8,
    e2: V3x8,
    id: [u32; 8],
}

impl Tri8 {
    fn of([v0, e1, e2]: [V3x8; 3], id: [u32; 8]) -> Tri8 {
        Tri8 { v0, e1, e2, id }
    }
}

const VACANT: u32 = u32::MAX;

/// How much longer rays may take through a shape that has moved before it is
/// better built anew.
const PARTED: f32 = 2.0;

/// Change of `v0`, `e1` and `e2` of eight triangles over the shutter interval.
type Tri8Motion = [V3x8; 3];

/// An immutable mesh (or hair strand coat) with its ray-tracing index. Built
/// once, shared by every instance and every frame that uses it.
pub struct Shape {
    pub mesh: Mesh,
    /// Optional hair/fur strand geometry traced directly as tapered capsules.
    pub strands: Option<Arc<Strands>>,
    bounds: Aabb,
    /// What it was made from, or `Mesh::key` once somebody has asked for it.
    key: OnceLock<u64>,
    /// Takes longer to make than many a mesh, so it waits for the first world
    /// that the shape is part of. Much of what is laid out is never traced.
    index: OnceLock<Arc<Index>>,
    before: Before,
    /// What does for a few rays.
    plain: OnceLock<Plain>,
    /// Whether it is made for a single look and not for light, and what serves
    /// the few rays that ask how such a thing stands.
    rough: bool,
    runs: OnceLock<Runs>,
    /// How large the bodies are that it encloses, once somebody wants to know.
    volumes: OnceLock<Option<[f32; 2]>>,
}

/// What a shape was before its corners moved. That one's index serves for this one as well,
/// and once it has done so it is of no more use.
#[derive(Default)]
struct Before(Mutex<Option<Arc<Shape>>>);

impl Before {
    fn take(&self) -> Option<Arc<Shape>> {
        self.0.lock().expect("nobody fails while he holds it").take()
    }
}

/// What rays need to find their way through a mesh or strand coat.
#[derive(Clone)]
pub(crate) struct Index {
    pub(crate) vertices: Vec<Vertex>,
    tris: Vec<Tri8>,
    /// Parallel to `tris` when the mesh deforms, otherwise empty.
    moves: Vec<Tri8Motion>,
    bvh: Bvh8,
    parts: Parts,
    /// Present for hair/fur coats; `None` for every ordinary triangle mesh.
    pub(crate) strands: Option<Box<StrandIndex>>,
}

/// Boxes around the parts of a shape, by centre and half size, eight side by
/// side. When it is turned, these fit into a much smaller box than the one
/// around all of it does.
#[derive(Clone)]
pub(crate) struct Parts(Vec<[V3x8; 2]>);

impl Parts {
    pub fn new(bvh: &Bvh8) -> Parts {
        // Grown by a hair, for the rounding that is to come.
        let half = |b: &Aabb| b.size() * 0.5 + (b.lo.map(f32::abs) + b.hi.map(f32::abs)) * 1e-6;
        let eight = |b: &[Aabb]| {
            let at = |l: usize| &b[l.min(b.len() - 1)];
            [V3x8::from_lanes(|l| at(l).center()), V3x8::from_lanes(|l| half(at(l)))]
        };
        Parts(bvh.parts().chunks(LANES).map(eight).collect())
    }

    /// The box around them where `xf` puts them.
    pub fn around(&self, xf: &Xf) -> Aabb {
        if self.0.is_empty() {
            return Aabb::EMPTY;
        }
        let axes = [xf.x, xf.y, xf.z];
        let (to, size) = (axes.map(V3x8::splat), axes.map(|v| V3x8::splat(v.map(f32::abs))));
        let sum = |by: &V3x8, axes: &[V3x8; 3]| axes[0] * by.x + axes[1] * by.y + axes[2] * by.z;
        let o = V3x8::splat(xf.o);
        let (mut lo, mut hi) = (V3x8::splat(V3::splat(f32::INFINITY)), V3x8::splat(V3::splat(f32::NEG_INFINITY)));
        for [c, half] in &self.0 {
            let (c, half) = (sum(c, &to) + o, sum(half, &size));
            lo = lo.min(c - half);
            hi = hi.max(c + half);
        }
        Aabb::new(V3::new(lo.x.least(), lo.y.least(), lo.z.least()), V3::new(hi.x.most(), hi.y.most(), hi.z.most()))
    }
}

/// `f` of every number below `n`, many at a time on each thread. All of it is
/// written where it stays: memory that nobody has used yet takes longer to
/// come by than most of what is written there takes to work out.
fn batched<T: Send + Clone>(n: usize, blank: T, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    const BATCH: usize = 4096;
    let mut all = vec![blank; n];
    par::chunks_mut(&mut all, BATCH, |k, part| part.iter_mut().zip(k * BATCH..).for_each(|(to, i)| *to = f(i)));
    all
}

/// Bounds of a static triangle without NaN-preserving branches.
#[inline(always)]
fn around_static(mesh: &Mesh, t: usize) -> Aabb {
    let [i0, i1, i2] = mesh.tri[t];
    let (a, b, c) = (mesh.p[i0 as usize], mesh.p[i1 as usize], mesh.p[i2 as usize]);
    let lo = |x: f32, y: f32| if x < y { x } else { y };
    let hi = |x: f32, y: f32| if x > y { x } else { y };
    Aabb {
        lo: v3(lo(lo(a.x, b.x), c.x), lo(lo(a.y, b.y), c.y), lo(lo(a.z, b.z), c.z)),
        hi: v3(hi(hi(a.x, b.x), c.x), hi(hi(a.y, b.y), c.y), hi(hi(a.z, b.z), c.z)),
    }
}

/// Bounds of a deforming triangle over the shutter interval.
#[inline(always)]
fn around_moving(mesh: &Mesh, t: usize) -> Aabb {
    let [i0, i1, i2] = mesh.tri[t].map(|i| i as usize);
    let (a, b, c) = (mesh.p[i0], mesh.p[i1], mesh.p[i2]);
    let pts = [b, c, a + mesh.motion[i0], b + mesh.motion[i1], c + mesh.motion[i2]];
    let (mut lo, mut hi) = (a, a);
    for p in pts {
        lo = v3(if p.x < lo.x { p.x } else { lo.x }, if p.y < lo.y { p.y } else { lo.y }, if p.z < lo.z { p.z } else { lo.z });
        hi = v3(if p.x > hi.x { p.x } else { hi.x }, if p.y > hi.y { p.y } else { hi.y }, if p.z > hi.z { p.z } else { hi.z });
    }
    Aabb { lo, hi }
}

/// All of a triangle while the shutter is open.
fn around(mesh: &Mesh, t: usize) -> Aabb {
    if mesh.motion.is_empty() { around_static(mesh, t) } else { around_moving(mesh, t) }
}

/// Triangles `id` of a mesh side by side at shutter time 0: the first corner
/// and both edges of each.
#[inline(always)]
fn packet0(mesh: &Mesh, id: &[u32; 8]) -> [V3x8; 3] {
    let q = id.map(|t| {
        if t == VACANT {
            [V3::ZERO; 3]
        } else {
            let [i0, i1, i2] = mesh.tri[t as usize];
            let (a, b, c) = (mesh.p[i0 as usize], mesh.p[i1 as usize], mesh.p[i2 as usize]);
            [a, b - a, c - a]
        }
    });
    [0, 1, 2].map(|k| V3x8::from_lanes(|i| q[i][k]))
}

/// Motion deltas `(dv0, de1, de2)` of triangles `id` directly from `mesh.motion`.
#[inline(always)]
fn packet_motion(mesh: &Mesh, id: &[u32; 8]) -> [V3x8; 3] {
    let q = id.map(|t| {
        if t == VACANT {
            [V3::ZERO; 3]
        } else {
            let [i0, i1, i2] = mesh.tri[t as usize];
            let (ma, mb, mc) = (mesh.motion[i0 as usize], mesh.motion[i1 as usize], mesh.motion[i2 as usize]);
            [ma, mb - ma, mc - ma]
        }
    });
    [0, 1, 2].map(|k| V3x8::from_lanes(|i| q[i][k]))
}

fn leaf_boxes(mesh: &Mesh, n: usize, id: impl Fn(usize) -> [u32; 8] + Sync) -> Vec<Aabb> {
    leaf_boxes_dyn(mesh, n, &id)
}

#[inline(never)]
fn leaf_boxes_dyn(mesh: &Mesh, n: usize, id: &(dyn Fn(usize) -> [u32; 8] + Sync)) -> Vec<Aabb> {
    batched(n, Aabb::EMPTY, |k| {
        id(k).iter().filter(|&&t| t != VACANT).fold(Aabb::EMPTY, |b, &t| b.union(&around(mesh, t as usize)))
    })
}

impl Index {
    #[inline(never)]
    fn build_topology(mesh: &Mesh) -> (Vec<[u32; 8]>, Bvh8) {
        let (boxes, inside, leaf) = pairs::sorted(mesh);
        let mut ids = Vec::with_capacity(boxes.len() * 2 / leaf + 1);
        let bvh = Bvh8::build(&boxes, leaf, |some| {
            let mut all = some.iter().flat_map(|&k| inside[k as usize]).filter(|&t| t != VACANT);
            ids.push(std::array::from_fn(|_| all.next().unwrap_or(VACANT)));
            ids.len() as u32 - 1
        });
        (ids, bvh)
    }

    #[inline(never)]
    fn new(mesh: &Mesh) -> Index {
        let (ids, bvh) = Index::build_topology(mesh);
        Index::filled(mesh, ids, bvh)
    }

    #[inline(never)]
    fn from_topology(ids: Vec<[u32; 8]>, mut bvh: Bvh8, mesh: &Mesh, base_cost: &mut f32) -> Index {
        let rest_cost = bvh.cost();
        let boxes = leaf_boxes(mesh, ids.len(), |k| ids[k]);
        bvh.refit_in_place(|k| boxes[k as usize]);
        drop(boxes);
        if bvh.cost() <= rest_cost * PARTED {
            *base_cost = rest_cost;
            Index::filled(mesh, ids, bvh)
        } else {
            let idx = Index::new(mesh);
            *base_cost = idx.bvh.cost();
            idx
        }
    }

    /// That of `mesh`, which has the triangles this one was made for, moved.
    /// None if neighbours have parted so far that it takes a new one.
    fn refit(&self, mesh: &Mesh) -> Option<Index> {
        let ids: Vec<[u32; 8]> = self.tris.iter().map(|t| t.id).collect();
        let boxes = leaf_boxes(mesh, ids.len(), |k| ids[k]);
        let bvh = self.bvh.refit(|k| boxes[k as usize]);
        (bvh.cost() <= self.bvh.cost() * PARTED).then(|| Index::filled(mesh, ids, bvh))
    }

    /// Update this index in place for a mesh with the same connectivity whose
    /// corners have moved. Returns false if neighbours parted and a rebuild is needed.
    fn refit_in_place(&mut self, mesh: &Mesh, base_cost: f32) -> bool {
        let boxes = leaf_boxes(mesh, self.tris.len(), |k| self.tris[k].id);
        self.bvh.refit_in_place(|k| boxes[k as usize]);
        drop(boxes);
        if self.bvh.cost() > base_cost * PARTED {
            return false;
        }
        self.update_buffers(mesh, None);
        self.parts = Parts::new(&self.bvh);
        true
    }

    #[inline(never)]
    fn update_buffers(&mut self, mesh: &Mesh, ids: Option<&[[u32; 8]]>) {
        const BATCH: usize = 4096;
        par::chunks_mut(&mut self.tris, BATCH, |k, part| {
            let base = k * BATCH;
            for (i, t) in part.iter_mut().enumerate() {
                if let Some(ids) = ids {
                    t.id = ids[base + i];
                }
                let [v0, e1, e2] = packet0(mesh, &t.id);
                (t.v0, t.e1, t.e2) = (v0, e1, e2);
            }
        });
        if mesh.motion.is_empty() {
            self.moves.clear();
        } else {
            self.moves.resize(self.tris.len(), [V3x8::zero(); 3]);
            let tris = &self.tris;
            par::chunks_mut(&mut self.moves, BATCH, |k, part| {
                for (m, t) in part.iter_mut().zip(&tris[k * BATCH..]) {
                    *m = packet_motion(mesh, &t.id);
                }
            });
        }
        let nv = mesh.p.len().min(mesh.n.len()).min(mesh.uv.len());
        self.vertices.resize(nv, [0.0; 8]);
        par::chunks_mut(&mut self.vertices, BATCH, |k, part| {
            let base = k * BATCH;
            for (i, v) in part.iter_mut().enumerate() {
                let j = base + i;
                let (p, n, uv) = (mesh.p[j], mesh.n[j], mesh.uv[j]);
                *v = [p.x, p.y, p.z, uv[0], n.x, n.y, n.z, uv[1]];
            }
        });
    }

    fn filled(mesh: &Mesh, ids: Vec<[u32; 8]>, bvh: Bvh8) -> Index {
        let nowhere = [V3x8::zero(); 3];
        // Zeroed placeholder avoids dirtying pages before the parallel fill.
        let tris = vec![Tri8::of(nowhere, [0; 8]); ids.len()];
        let mut idx = Index { vertices: vec![], tris, moves: vec![], parts: Parts::new(&bvh), bvh, strands: None };
        idx.update_buffers(mesh, Some(&ids));
        idx
    }

    fn from_strands(strands: &Strands) -> Index {
        let (si, bvh) = StrandIndex::new(strands);
        Index { vertices: vec![], tris: vec![], moves: vec![], parts: Parts::new(&bvh), bvh, strands: Some(Box::new(si)) }
    }

    /// The first corner and both edges of the triangles in packet `k` at shutter
    /// time `s`.
    #[inline(always)]
    fn corners(&self, k: u32, s: f32) -> [V3x8; 3] {
        let Tri8 { v0, e1, e2, .. } = self.tris[k as usize];
        match self.moves.get(k as usize) {
            Some(m) => {
                let s = Fx8::splat(s);
                [v0.madd(m[0], s), e1.madd(m[1], s), e2.madd(m[2], s)]
            }
            None => [v0, e1, e2],
        }
    }

    /// Packet `k` of a still mesh against a ray: `(hit, t, u, v)`.
    #[inline(always)]
    fn test_still(&self, k: u32, r: &Ray) -> (Mx8, Fx8, Fx8, Fx8) {
        test_tri8_ref(&self.tris[k as usize], r)
    }

    /// Packet `k` of a deforming mesh against a ray at shutter time `s`.
    #[inline(always)]
    fn test_deforming(&self, k: u32, r: &Ray, s: Fx8) -> (Mx8, Fx8, Fx8, Fx8) {
        let Tri8 { v0, e1, e2, .. } = self.tris[k as usize];
        let m = &self.moves[k as usize];
        meet([v0.madd(m[0], s), e1.madd(m[1], s), e2.madd(m[2], s)], r)
    }

    /// Packet `k` against a ray at shutter time `s`: `(hit, t, u, v)`.
    #[inline(always)]
    fn test(&self, k: u32, r: &Ray, s: f32) -> (Mx8, Fx8, Fx8, Fx8) {
        meet(self.corners(k, s), r)
    }

    /// Closest hit in object space at shutter time `s`: `(u, v, triangle)`,
    /// with the distance left in `ray.tmax`; and how many steps it took.
    #[inline]
    fn hit(&self, ray: &mut Ray, s: f32) -> (Option<(f32, f32, u32)>, u32) {
        if let Some(si) = &self.strands {
            return si.hit(&self.bvh, ray, s);
        }
        if !self.moves.is_empty() {
            return self.hit_deforming(ray, s);
        }
        let mut best = None;
        let steps = self.bvh.walk(ray, |k| fetch(&self.tris[k as usize]), |k, r| {
            let (m, t, u, v) = self.test_still(k, r);
            let mut bits = m.bits();
            if bits != 0 {
                let t = t.to_array();
                while bits != 0 {
                    let i = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    if t[i] < r.tmax {
                        r.tmax = t[i];
                        best = Some((u.lane(i), v.lane(i), self.tris[k as usize].id[i]));
                    }
                }
            }
        });
        (best, steps)
    }

    #[cold]
    #[inline(never)]
    fn hit_deforming(&self, ray: &mut Ray, s: f32) -> (Option<(f32, f32, u32)>, u32) {
        let mut best = None;
        let s = Fx8::splat(s);
        let steps = self.bvh.walk(ray, |k| fetch(&self.tris[k as usize]), |k, r| {
            let (m, t, u, v) = self.test_deforming(k, r, s);
            let mut bits = m.bits();
            if bits != 0 {
                let t = t.to_array();
                while bits != 0 {
                    let i = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    if t[i] < r.tmax {
                        r.tmax = t[i];
                        best = Some((u.lane(i), v.lane(i), self.tris[k as usize].id[i]));
                    }
                }
            }
        });
        (best, steps)
    }

    /// The same for a bundle: `found(lane, u, v, triangle)` for every hit that
    /// is nearer than all before it. Returns `(steps, hit_any)`.
    #[inline(never)]
    fn hit_together(&self, rays: &mut Rays, waist: f32, s: &[f32; LANES], mut found: impl FnMut(usize, f32, f32, u32)) -> (u32, bool) {
        if let Some(si) = &self.strands {
            return si.hit_together(&self.bvh, rays, waist, s, found);
        }
        let mut each = rays.each();
        let still = self.moves.is_empty();
        let mut any_hit = false;
        let mut one = |l: usize, k: u32, r: &mut Ray| -> bool {
            let (m, t, u, v) = if still { self.test_still(k, r) } else { self.test_deforming(k, r, Fx8::splat(s[l])) };
            let mut bits = m.bits();
            if bits == 0 {
                return false;
            }
            let t = t.to_array();
            let mut shorter = false;
            while bits != 0 {
                let i = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let at = t[i];
                if at < r.tmax {
                    r.tmax = at;
                    found(l, u.lane(i), v.lane(i), self.tris[k as usize].id[i]);
                    shorter = true;
                }
            }
            shorter
        };
        let together = self.bvh.walk_bundle(rays, waist, |k| fetch(&self.tris[k as usize]), |k, lanes, rays| {
            let mut shorter = false;
            for l in lanes.each() {
                shorter |= one(l, k, &mut each[l]);
            }
            if shorter {
                any_hit = true;
                rays.tmax = Fx8::from_array([
                    each[0].tmax,
                    each[1].tmax,
                    each[2].tmax,
                    each[3].tmax,
                    each[4].tmax,
                    each[5].tmax,
                    each[6].tmax,
                    each[7].tmax,
                ]);
            }
            shorter
        });
        let steps = together.map(|(s, _)| s).unwrap_or_else(|| {
            let mut steps = 0;
            let mut shorter = false;
            for l in rays.lanes().each() {
                steps += self.bvh.walk(&mut each[l], |k| fetch(&self.tris[k as usize]), |k, r| {
                    shorter |= one(l, k, r);
                });
            }
            if shorter {
                any_hit = true;
                rays.tmax = Fx8::from_array([
                    each[0].tmax,
                    each[1].tmax,
                    each[2].tmax,
                    each[3].tmax,
                    each[4].tmax,
                    each[5].tmax,
                    each[6].tmax,
                    each[7].tmax,
                ]);
            }
            steps
        });
        (steps, any_hit)
    }

    #[inline]
    fn blocked(&self, ray: &Ray, s: f32) -> bool {
        if let Some(si) = &self.strands {
            return si.blocked(&self.bvh, ray, s);
        }
        if !self.moves.is_empty() {
            return self.blocked_deforming(ray, s);
        }
        self.bvh.any(ray, |k| fetch(&self.tris[k as usize]), |k| self.test_still(k, ray).0.any())
    }

    #[cold]
    #[inline(never)]
    fn blocked_deforming(&self, ray: &Ray, s: f32) -> bool {
        let s = Fx8::splat(s);
        self.bvh.any(ray, |k| fetch(&self.tris[k as usize]), |k| self.test_deforming(k, ray, s).0.any())
    }
}

#[inline(always)]
fn test_tri8_ref(tri: &Tri8, r: &Ray) -> (Mx8, Fx8, Fx8, Fx8) {
    let d = V3x8::splat(r.d);
    let p = d.cross(tri.e2);
    let det = tri.e1.dot(p);
    let inv = det.recip();
    let s = V3x8::splat(r.o) - tri.v0;
    let u = s.dot(p) * inv;
    let q = s.cross(tri.e1);
    let v = d.dot(q) * inv;
    let t = tri.e2.dot(q) * inv;
    // A hair of tolerance keeps shared edges closed.
    let lo = Fx8::splat(-1e-6);
    let m = lo.le(u) & lo.le(v) & (u + v).le(Fx8::splat(1.000_001))
        & Fx8::splat(r.tmin).lt(t)
        & t.lt(Fx8::splat(r.tmax))
        & Fx8::zero().lt(det.abs());
    (m, t, u, v)
}

/// Eight triangles, each by its first corner and both edges from there, against
/// a ray: `(hit, t, u, v)`.
#[inline(always)]
pub(crate) fn meet([v0, e1, e2]: [V3x8; 3], r: &Ray) -> (Mx8, Fx8, Fx8, Fx8) {
    let (o, d) = (V3x8::splat(r.o), V3x8::splat(r.d));
    let p = d.cross(e2);
    let det = e1.dot(p);
    let inv = det.recip();
    let s = o - v0;
    let u = s.dot(p) * inv;
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    let t = e2.dot(q) * inv;
    // A hair of tolerance keeps shared edges closed.
    let lo = Fx8::splat(-1e-6);
    let m = lo.le(u) & lo.le(v) & (u + v).le(Fx8::splat(1.000_001))
        & Fx8::splat(r.tmin).lt(t)
        & t.lt(Fx8::splat(r.tmax))
        & Fx8::zero().lt(det.abs());
    (m, t, u, v)
}

impl Shape {
    pub fn new(mesh: Mesh) -> Shape {
        assert!(mesh.motion.is_empty() || mesh.motion.len() == mesh.p.len(), "one motion vector per vertex");
        Shape { bounds: mesh.bounds(), mesh, strands: None, key: OnceLock::new(), index: OnceLock::new(), before: Before::default(), plain: OnceLock::new(), rough: false, runs: OnceLock::new(), volumes: OnceLock::new() }
    }

    /// A shape whose surface is a coat of curved strands rather than triangles.
    pub fn from_strands(strands: Strands) -> Shape {
        assert!(strands.motion.is_empty() || strands.motion.len() == strands.p.len(), "one motion vector per strand vertex");
        let bounds = strands.bounds();
        Shape { bounds, mesh: Mesh::default(), strands: Some(Arc::new(strands)), key: OnceLock::new(), index: OnceLock::new(), before: Before::default(), plain: OnceLock::new(), rough: false, runs: OnceLock::new(), volumes: OnceLock::new() }
    }

    pub fn has_surface(&self) -> bool {
        !self.mesh.tri.is_empty() || self.strands.as_ref().is_some_and(|s| !s.is_empty())
    }

    pub fn has_motion(&self) -> bool {
        !self.mesh.motion.is_empty() || self.strands.as_ref().is_some_and(|s| !s.motion.is_empty())
    }

    /// By this one knows it again. Where it lies in memory tells nothing about it:
    /// another shape can lie there once it is let go.
    pub fn key(&self) -> u64 {
        *self.key.get_or_init(|| match &self.strands {
            Some(s) => s.key(),
            None => self.mesh.key(),
        })
    }

    /// The same with a `key` that no other shape has. It saves looking at all of
    /// the mesh.
    pub fn known_by(self, key: u64) -> Shape {
        Shape { key: key.into(), ..self }
    }

    /// The same for a single look, if `so`: nobody follows light to it, and its
    /// surface may be a little off its place.
    pub fn roughly(self, so: bool) -> Shape {
        Shape { rough: so, ..self }
    }

    pub fn is_rough(&self) -> bool {
        self.rough
    }

    #[cfg(test)]
    pub(crate) fn has_tree(&self) -> bool {
        self.plain.get().is_some()
    }

    #[inline(always)]
    fn index_arc(&self) -> &Arc<Index> {
        self.index.get_or_init(|| self.build_index())
    }

    #[inline(never)]
    fn build_index(&self) -> Arc<Index> {
        if let Some(s) = &self.strands {
            return Arc::new(Index::from_strands(s));
        }
        let moved = self.before.take().and_then(|b| match b.index.get() {
            Some(idx) => idx.refit(&self.mesh),
            None if Arc::strong_count(&b) == 1 => {
                let (ids, bvh) = Index::build_topology(&b.mesh);
                let mut cost = 0.0;
                Some(Index::from_topology(ids, bvh, &self.mesh, &mut cost))
            }
            None => b.index().refit(&self.mesh),
        });
        Arc::new(moved.unwrap_or_else(|| Index::new(&self.mesh)))
    }

    #[inline(always)]
    fn index(&self) -> &Index {
        self.index_arc()
    }

    /// Whether its index is still to be made from that of another.
    fn has_moved(&self) -> bool {
        self.index.get().is_none() && self.before.0.lock().expect("nobody fails while he holds it").is_some()
    }

    pub(crate) fn plain(&self) -> &Plain {
        self.plain.get_or_init(|| Plain::new(&self.mesh))
    }

    /// The same triangles after their corners have moved: `mesh` may differ
    /// from this shape's in places, normals, motion and springs, not in what
    /// joins what. Its index is several times quicker to come by than that of a
    /// new shape, unless neighbours have parted and it takes a new one.
    pub fn moved(self: &Arc<Shape>, mesh: Mesh) -> Shape {
        assert!(mesh.is_built_like(&self.mesh), "a shape moves, but stays the same shape");
        Shape { before: Before(Mutex::new(Some(self.clone()))), ..Shape::new(mesh).roughly(self.rough) }
    }

    /// Build a shape whose BVH topology is laid out on `rest` (e.g. a flat sea
    /// net), then immediately deformed by `edit` and refitted in place without
    /// ever allocating packet buffers for `rest`.
    #[inline(never)]
    pub fn from_rest(mut rest: Mesh, base_cost: &mut f32, edit: &mut dyn FnMut(&mut Mesh)) -> Shape {
        let (ids, bvh) = Index::build_topology(&rest);
        edit(&mut rest);
        let index = Index::from_topology(ids, bvh, &rest, base_cost);
        let shape = Shape::new(rest);
        let _ = shape.index.set(Arc::new(index));
        shape
    }

    /// Edit this shape's vertices/normals/motion in place (keeping connectivity)
    /// and refit its existing BVH index in place without allocating a second copy.
    #[inline(never)]
    pub fn update_in_place(&mut self, base_cost: &mut f32, edit: &mut dyn FnMut(&mut Mesh)) {
        edit(&mut self.mesh);
        self.bounds = self.mesh.bounds();
        self.key.take();
        self.plain.take();
        self.runs.take();
        self.volumes.take();
        self.before.take();
        let rebuild = match self.index.get_mut().and_then(Arc::get_mut) {
            Some(idx) => {
                if *base_cost <= 0.0 {
                    *base_cost = idx.bvh.cost();
                }
                if !idx.refit_in_place(&self.mesh, *base_cost) {
                    *idx = Index::new(&self.mesh);
                    *base_cost = idx.bvh.cost();
                }
                false
            }
            None => true,
        };
        if rebuild {
            self.index.take();
        }
    }

    /// The same shape on its way to `end`, where it is when the shutter
    /// closes. `None` if it stays, or if `end` is another shape.
    pub fn towards(self: &Arc<Shape>, end: &Mesh) -> Option<Shape> {
        let m = &self.mesh;
        if !m.motion.is_empty() || !m.is_built_like(end) || m.p == end.p {
            return None;
        }
        let motion = m.p.iter().zip(&end.p).map(|(a, b)| *b - *a).collect();
        let before = self
            .index
            .get()
            .is_none()
            .then(|| self.before.0.lock().expect("nobody fails while he holds it").clone())
            .flatten();
        Some(before.as_ref().unwrap_or(self).moved(Mesh { motion, ..m.clone() }))
    }

    /// Shutter-interval interpolation towards `end`, supporting both meshes
    /// and deforming hair/fur strand coats.
    pub fn towards_shape(self: &Arc<Shape>, end: &Shape) -> Option<Shape> {
        if let (Some(a), Some(b)) = (&self.strands, &end.strands) {
            return a.towards(b).map(Shape::from_strands);
        }
        self.towards(&end.mesh)
    }

    /// The same, but whatever gives way in it does so `k` times as much.
    pub fn softer(self: &Arc<Shape>, k: f32) -> Shape {
        let springs = self.mesh.springs.iter().map(|s| Spring { soft: s.soft * k, ..s.clone() }).collect();
        self.moved(Mesh { springs: Arc::new(springs), ..self.mesh.clone() })
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    /// Whether it encloses a body, or several, and faces out of each of them all around: then nobody who is outside sees its inner side.
    pub fn is_whole(&self) -> bool {
        self.volumes().is_some_and(|[least, all]| least >= 0.0 && all > 0.0)
    }

    /// Whether it ends nowhere. Around a hollow in a body, or if one lies inside out, it may face inwards all the same.
    pub fn is_closed(&self) -> bool {
        self.volumes().is_some()
    }

    fn volumes(&self) -> Option<[f32; 2]> {
        *self.volumes.get_or_init(|| self.mesh.volumes())
    }

    /// How far along a ray, in object space, the first surface is when the
    /// shutter opens, but for the last digit. If only a few ask that takes no
    /// tree.
    pub(crate) fn first(&self, mut ray: Ray) -> Option<f32> {
        let far = ray.tmax;
        let runs = self.runs.get_or_init(|| Runs::new(&self.mesh));
        if runs.is_enough(self.mesh.tri.len()) {
            let mut near = far;
            self.plain().meet(&self.mesh, &mut ray, |t, _, _, _| {
                near = near.min(t);
                near
            });
        } else {
            runs.first(&self.mesh, &mut ray);
        }
        (ray.tmax < far).then_some(ray.tmax)
    }

    /// Closest hit in object space at shutter time `s`: `(u, v, triangle)`,
    /// with the distance left in `ray.tmax`; and how many steps it took.
    #[inline]
    pub fn hit(&self, ray: &mut Ray, s: f32) -> (Option<(f32, f32, u32)>, u32) {
        self.index().hit(ray, s)
    }

    #[inline]
    pub fn blocked(&self, ray: &Ray, s: f32) -> bool {
        self.index().blocked(ray, s)
    }
}

/// How a thing moves while the shutter is open.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Motion {
    Still,
    /// It hardly turns, like a leaf in the wind: the way back from the world
    /// is blended instead of the way there. That is as good, and what rays ask
    /// for all the time.
    Sways,
    Turns,
}

/// A shape placed in the world, possibly moving during the shutter interval.
#[derive(Clone)]
pub struct Placed {
    pub shape: Arc<Shape>,
    /// Object-to-world at shutter open and close, and world-to-object.
    pub(crate) xf: [Xf; 2],
    inv: [Xf; 2],
    motion: Motion,
    /// Typical length of an object unit in the world.
    pub scale: f32,
    /// Shadow rays ignore this object.
    pub no_shadow: bool,
    /// All rays do, but for those that ask for it alone (`World::hit_item`).
    pub apart: bool,
}

#[inline(always)]
pub(crate) fn splat_xf(m: &Xf) -> Xf8 {
    Xf8 { x: V3x8::splat(m.x), y: V3x8::splat(m.y), z: V3x8::splat(m.z), o: V3x8::splat(m.o) }
}

/// Largest change of a unit vector, in the space of the thing, that is no turn.
const SWAY: f32 = 0.03;

impl Placed {
    pub fn new(shape: Arc<Shape>, open: Xf, close: Xf) -> Placed {
        let xf = [open, close];
        let inv = xf.map(|x| x.inverse());
        let motion = if open == close { Motion::Still } else if turn(&inv[0], &close) < SWAY { Motion::Sways } else { Motion::Turns };
        Placed { shape, xf, inv, motion, scale: open.mean_scale().max(1e-9), no_shadow: false, apart: false }
    }

    /// The same, throwing no shadow if `so`.
    pub fn shadowless(self, so: bool) -> Placed {
        Placed { no_shadow: so, ..self }
    }

    /// The same, out of the way of all rays if `so`.
    pub fn aside(self, so: bool) -> Placed {
        Placed { apart: so, ..self }
    }

    pub fn moves(&self) -> bool {
        self.motion != Motion::Still
    }

    /// Object-to-world at shutter time `s` in [0, 1].
    #[inline(always)]
    pub fn at(&self, s: f32) -> Xf {
        match self.motion {
            Motion::Still => self.xf[0],
            Motion::Sways => self.inv_at(s).inverse(),
            Motion::Turns => self.xf[0].lerp(&self.xf[1], s),
        }
    }
    #[inline(always)]
    pub fn inv_at(&self, s: f32) -> Xf {
        match self.motion {
            Motion::Still => self.inv[0],
            Motion::Sways => self.inv[0].lerp(&self.inv[1], s),
            Motion::Turns => self.at(s).inverse(),
        }
    }
    /// Lines of the world in its own space, for as long as the shutter is open.
    /// Nobody knows them if it turns.
    fn own(&self, all: &Lines) -> Option<Lines> {
        match self.motion {
            Motion::Still => Some(all.through(&self.inv[..1])),
            Motion::Sways => Some(all.through(&self.inv)),
            Motion::Turns => None,
        }
    }
    pub fn bounds(&self) -> Aabb {
        let [open, close] = self.way();
        open.union(&close)
    }
    /// The boxes around it when the shutter opens and when it closes. In
    /// between it is in the box between them.
    fn way(&self) -> [Aabb; 2] {
        let open = self.shape.index().parts.around(&self.xf[0]);
        if self.motion == Motion::Still {
            return [open; 2];
        }
        let ends = [open, self.shape.index().parts.around(&self.xf[1])];
        if self.motion == Motion::Turns {
            return ends;
        }
        // Blended back, it strays from the straight line by the square of its
        // turn at most.
        let stray = turn(&self.inv[0], &self.xf[1]).powi(2) * ends[0].union(&ends[1]).size().len();
        ends.map(|b| Aabb::new(b.lo - V3::splat(stray), b.hi + V3::splat(stray)))
    }
}

/// How far a thing turns or stretches from its place with the inverse `inv` to
/// `to`: the largest change of a coordinate of a unit vector.
fn turn(inv: &Xf, to: &Xf) -> f32 {
    let [x, y, z] = [(to.x, V3::X), (to.y, V3::Y), (to.z, V3::Z)].map(|(v, own)| (inv.vector(v) - own).map(f32::abs).max_comp());
    x.max(y).max(z)
}

#[derive(Copy, Clone, Debug)]
pub struct Hit {
    pub t: f32,
    pub u: f32,
    pub v: f32,
    pub tri: u32,
    /// Index into `World::items`, or `Hit::NONE`.
    pub item: u32,
    /// How many nodes and leaves of trees the ray came by: how much work it
    /// was.
    pub steps: f32,
}

impl Hit {
    pub const NONE: u32 = u32::MAX;
    pub const MISS: Hit = Hit { t: f32::INFINITY, u: 0.0, v: 0.0, tri: 0, item: Hit::NONE, steps: 0.0 };
}

/// Per-item ray-tracing fields packed into a single 64-byte cache line so
/// still scenes achieve twice the cache density. Shutter-close inverses for
/// swaying items are packed densely into `World::sway_inv` and indexed by
/// `sway`.
#[derive(Clone)]
#[repr(C, align(64))]
pub(crate) struct HotItem {
    /// World-to-object at shutter open (bytes 0..48).
    inv0: Xf,
    /// Built ray-tracing index, or `None` if the mesh has no triangles (48..56).
    pub(crate) index: Option<Arc<Index>>,
    pub(crate) motion: Motion,
    no_shadow: bool,
    _pad: [u8; 2],
    /// Dense index into `World::sway_inv` when `motion == Motion::Sways`.
    sway: u32,
}

const _: () = assert!(std::mem::size_of::<HotItem>() == 64);

/// All placed shapes of one frame plus the trees over them.
#[derive(Clone, Default)]
pub struct World {
    pub items: Vec<Placed>,
    /// Compact per-item trace data, parallel to `items`.
    pub(crate) hot: Vec<HotItem>,
    /// Dense shutter-close inverses for swaying items only (`Motion::Sways`),
    /// indexed by `HotItem::sway`.
    sway_inv: Vec<Xf>,
    /// Over what stays about where it is while the shutter is open,
    still: Bvh8,
    /// Over shadow-casting still items only, when any still item throws no shadow.
    shadow_still: Option<Bvh8>,
    /// and over what goes away.
    moving: Moving,
    /// True only when at least one placed shape carries hair/fur strands.
    pub(crate) has_strands: bool,
}

/// Eight triangles of an item that lie side by side.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Packet {
    item: u32,
    number: u32,
}

/// Times its own size that the box around all of the way of a thing may have
/// if that counts as staying.
const STAYS: f32 = 1.5;

/// Does what goes between these boxes leave its place?
fn leaves([open, close]: &[Aabb; 2]) -> bool {
    open.union(close).half_area() > STAYS * open.half_area().max(close.half_area())
}

#[inline(always)]
pub(crate) fn to_local(r: &Ray, inv: &Xf) -> Ray {
    // The direction is not renormalised, so `t` means the same in both spaces.
    Ray { o: inv.point(r.o), d: inv.vector(r.d), ..*r }
}

impl World {
    pub fn new(items: Vec<Placed>) -> World {
        // What has no surface is nowhere, and has no bounds to sort it by.
        let there = |i: &Placed| !i.apart && i.shape.has_surface();
        let there: Vec<u32> = (0..items.len() as u32).filter(|&i| there(&items[i as usize])).collect();
        // Build unique unindexed shapes side by side so `way()` and `hot`
        // never contend on `OnceLock`; static shapes go before moved ones.
        let mut unindexed: Vec<&Shape> = items
            .iter()
            .filter(|i| i.shape.has_surface())
            .map(|i| &*i.shape)
            .filter(|s| s.index.get().is_none())
            .collect();
        unindexed.sort_unstable_by_key(|s| *s as *const Shape);
        unindexed.dedup_by(|a, b| std::ptr::eq(*a, *b));
        let (moved, fresh): (Vec<&Shape>, Vec<&Shape>) = unindexed.into_iter().partition(|s| s.has_moved());
        // Heavy meshes already parallelise inside Index::new/refit; building them on
        // the caller thread keeps large index allocations out of transient worker arenas.
        let build_all = |shapes: Vec<&Shape>| {
            let mut light = Vec::new();
            for s in shapes {
                if s.mesh.tri.len() >= 8_192 { s.index(); } else { light.push(s); }
            }
            par::for_each(light.len(), |k| {
                light[k].index();
            });
        };
        build_all(fresh);
        build_all(moved);
        let ways = batched(there.len(), (0, [Aabb::EMPTY; 2]), |k| (there[k], items[there[k] as usize].way()));
        let (moving, still): (Vec<_>, Vec<_>) = ways.into_iter().partition(|(_, way)| leaves(way));
        let has_no_shadow = still.iter().any(|&(i, _)| items[i as usize].no_shadow);
        // Build a tightened, largest-occluder-first shadow tree when shadowless
        // items need filtering or the top-level tree is small enough to fit in
        // L1/L2 without hurting large foliage worlds.
        let shadow_still = if has_no_shadow {
            let casters: Vec<(u32, Aabb)> = still
                .iter()
                .filter(|&&(i, _)| !items[i as usize].no_shadow)
                .map(|&(i, [open, close])| (i, open.union(&close)))
                .collect();
            if casters.len() <= 2048 {
                let sboxes: Vec<Aabb> = casters.iter().map(|&(_, b)| b).collect();
                Some(Bvh8::build_shadow(&sboxes, 1, |k| casters[k[0] as usize].0))
            } else {
                Some(Bvh8::build_from(casters.len(), |i| casters[i].1, 1, |k| casters[k[0] as usize].0))
            }
        } else if (32..=2048).contains(&still.len()) {
            let boxes: Vec<Aabb> = still.iter().map(|(_, [open, close])| open.union(close)).collect();
            Some(Bvh8::build_shadow(&boxes, 1, |k| still[k[0] as usize].0))
        } else {
            None
        };
        let mut hot = Vec::with_capacity(items.len());
        let mut sway_inv = Vec::new();
        for it in &items {
            let index = if !it.shape.has_surface() { None } else { Some(Arc::clone(it.shape.index_arc())) };
            let sway = if it.motion == Motion::Sways {
                let idx = sway_inv.len() as u32;
                sway_inv.push(it.inv[1]);
                idx
            } else {
                0
            };
            hot.push(HotItem { inv0: it.inv[0], index, motion: it.motion, no_shadow: it.no_shadow, _pad: [0; 2], sway });
        }
        let has_strands = items.iter().any(|i| i.shape.strands.is_some());
        World {
            still: Bvh8::build_from(still.len(), |i| still[i].1[0].union(&still[i].1[1]), 1, |k| still[k[0] as usize].0),
            shadow_still,
            moving: Moving::new(&moving),
            items,
            hot,
            sway_inv,
            has_strands,
        }
    }

    pub fn bounds(&self) -> Aabb {
        self.still.bounds.union(&self.moving.bounds)
    }

    /// Does item `i` throw no shadow? Read from the compact hot table so
    /// shadow tests never pull the full `Placed` into cache.
    #[inline(always)]
    pub fn no_shadow(&self, i: u32) -> bool {
        self.hot[i as usize].no_shadow
    }

    #[inline(always)]
    fn soon(&self) -> impl Fn(u32) + '_ {
        |i| fetch(&self.hot[i as usize])
    }

    #[inline(always)]
    fn to_local_at(&self, i: u32, hot: &HotItem, r: &Ray, s: f32) -> Ray {
        // Transform directly from `&hot.inv0` on still items to avoid copying
        // the 48-byte `Xf` onto the stack before reading its columns back.
        match hot.motion {
            Motion::Still => to_local(r, &hot.inv0),
            Motion::Sways => {
                let inv = hot.inv0.lerp(&self.sway_inv[hot.sway as usize], s);
                to_local(r, &inv)
            }
            Motion::Turns => {
                let inv = self.inv_turns(i, s);
                to_local(r, &inv)
            }
        }
    }

    #[cfg(test)]
    #[inline(always)]
    fn inv_at(&self, i: u32, hot: &HotItem, s: f32) -> Xf {
        match hot.motion {
            Motion::Still => hot.inv0,
            Motion::Sways => hot.inv0.lerp(&self.sway_inv[hot.sway as usize], s),
            Motion::Turns => self.inv_turns(i, s),
        }
    }

    #[inline(never)]
    fn inv_turns(&self, i: u32, s: f32) -> Xf {
        self.items[i as usize].inv_at(s)
    }

    #[inline(always)]
    fn inv_together(&self, i: u32, hot: &HotItem, s: Fx8, times: &[f32; LANES]) -> Xf8 {
        match hot.motion {
            Motion::Still => splat_xf(&hot.inv0),
            Motion::Sways => Xf8::mix(&splat_xf(&hot.inv0), &splat_xf(&self.sway_inv[hot.sway as usize]), s),
            Motion::Turns => self.inv_turns_together(i, times),
        }
    }

    #[inline(never)]
    fn inv_turns_together(&self, i: u32, times: &[f32; LANES]) -> Xf8 {
        let it = &self.items[i as usize];
        let at = [
            it.inv_at(times[0]),
            it.inv_at(times[1]),
            it.inv_at(times[2]),
            it.inv_at(times[3]),
            it.inv_at(times[4]),
            it.inv_at(times[5]),
            it.inv_at(times[6]),
            it.inv_at(times[7]),
        ];
        Xf8::load([&at[0], &at[1], &at[2], &at[3], &at[4], &at[5], &at[6], &at[7]])
    }

    /// Closest hit at shutter time `s`.
    #[inline]
    pub fn hit(&self, ray: Ray, s: f32) -> Hit {
        let mut best = Hit::MISS;
        let mut ray = ray;
        let steps = if self.moving.is_empty() {
            self.still.walk(&mut ray, self.soon(), |i, r| self.test(i, r, s, &mut best))
        } else {
            self.hit_with_moving(&mut ray, s, &mut best)
        };
        Hit { steps: best.steps + steps as f32, ..best }
    }

    #[inline(never)]
    fn hit_with_moving(&self, ray: &mut Ray, s: f32, best: &mut Hit) -> u32 {
        let slabs = Slabs::new(ray);
        self.still.walk_slabs(&slabs, ray, self.soon(), |i, r| self.test(i, r, s, best))
            + self.moving.walk_slabs(&slabs, ray, s, self.soon(), |i, r| self.test(i, r, s, best))
    }

    /// Item `i` against a ray: what is nearer than `best` takes its place.
    #[inline(always)]
    fn test(&self, i: u32, r: &mut Ray, s: f32, best: &mut Hit) {
        let hot = &self.hot[i as usize];
        let Some(index) = &hot.index else { return };
        let mut local = self.to_local_at(i, hot, r, s);
        let (hit, steps) = index.hit(&mut local, s);
        best.steps += steps as f32;
        if let Some((u, v, tri)) = hit {
            r.tmax = local.tmax;
            *best = Hit { t: local.tmax, u, v, tri, item: i, ..*best };
        }
    }

    /// Closest hits of rays that run side by side, at their shutter times `s`.
    pub fn hit_together(&self, mut rays: Rays, s: Fx8) -> [Hit; LANES] {
        let mut best = [Hit::MISS; LANES];
        let times = s.to_array();
        let lanes = rays.lanes();
        let mut inner = 0;
        // Distances are the same in the space of a shape.
        let waist = rays.waist();
        let together = self.still.walk_bundle(&mut rays, waist, self.soon(), |i, lanes, rays| {
            let hot = &self.hot[i as usize];
            let Some(index) = &hot.index else { return false };
            let inv = self.inv_together(i, hot, s, &times);
            let mut local = Rays { o: inv.point(rays.o), d: inv.vector(rays.d), ..rays.only(lanes) };
            let (steps, hit) = index.hit_together(&mut local, waist, &times, |l, u, v, tri| best[l] = Hit { u, v, tri, item: i, ..best[l] });
            inner += steps;
            if hit {
                rays.tmax = lanes.select(local.tmax, rays.tmax);
            }
            hit
        });
        let Some((steps, each)) = together else {
            return self.hit_together_each(rays, lanes, &times);
        };
        let steps = (steps + inner) as f32 / lanes.each().count().max(1) as f32;
        for (h, t) in best.iter_mut().zip(rays.tmax.to_array()) {
            *h = Hit { t: if h.item == Hit::NONE { h.t } else { t }, steps, ..*h };
        }
        // Each ray has its own time, and at that things are elsewhere.
        if !self.moving.is_empty() {
            let hit_moving = rays.meet_inv(&self.moving.bounds, &each);
            if hit_moving.any() {
                self.hit_together_moving(rays, hit_moving, &times, &mut best);
            }
        }
        best
    }

    #[cold]
    #[inline(never)]
    fn hit_together_each(&self, rays: Rays, lanes: Mx8, times: &[f32; LANES]) -> [Hit; LANES] {
        let all = rays.each();
        let mut best = [Hit::MISS; LANES];
        for l in lanes.each() {
            best[l] = self.hit(all[l], times[l]);
        }
        best
    }

    #[inline(never)]
    fn hit_together_moving(&self, rays: Rays, hit_moving: Mx8, times: &[f32; LANES], best: &mut [Hit; LANES]) {
        let all = rays.each();
        for l in hit_moving.each() {
            let (mut ray, h) = (Ray { tmax: rays.tmax.lane(l), ..all[l] }, &mut best[l]);
            h.steps += self.moving.walk(&mut ray, times[l], self.soon(), |i, r| self.test(i, r, times[l], h)) as f32;
        }
    }

    /// Closest hit against one item only: inside closed media, and on things
    /// that stand apart.
    #[inline]
    pub fn hit_item(&self, ray: Ray, s: f32, item: u32) -> Hit {
        let hot = &self.hot[item as usize];
        let Some(index) = &hot.index else { return Hit::MISS };
        let mut local = self.to_local_at(item, hot, &ray, s);
        let (hit, steps) = index.hit(&mut local, s);
        let hit = hit.map_or(Hit::MISS, |(u, v, tri)| Hit { t: local.tmax, u, v, tri, item, ..Hit::MISS });
        Hit { steps: steps as f32, ..hit }
    }

    /// Is anything that casts shadows between `tmin` and `tmax`?
    #[inline]
    pub fn blocked(&self, ray: Ray, s: f32) -> bool {
        self.meets_shadow(ray, s, true, |i| !self.hot[i as usize].no_shadow)
    }

    /// Is any of the items that count there?
    #[inline]
    pub fn meets(&self, ray: Ray, s: f32, counts: impl Fn(u32) -> bool) -> bool {
        self.meets_shadow(ray, s, false, counts)
    }

    /// As `meets`, walking the shadow-caster tree when `skip_no_shadow` is true
    /// so shadowless items are never visited.
    #[inline]
    pub fn meets_shadow(&self, ray: Ray, s: f32, skip_no_shadow: bool, counts: impl Fn(u32) -> bool) -> bool {
        let (tree, near_first) = match self.shadow_still.as_ref().filter(|_| skip_no_shadow) {
            Some(shadow) => (shadow, false),
            None => (&self.still, self.still.node_count() >= 16),
        };
        if self.moving.is_empty() {
            // `shadow_still` is already ordered largest-occluder-first; deep
            // unfiltered trees (`meadow`, `forest`) descend nearest-child-first
            // in an outlined helper so `counts` stays inlined on both paths.
            if near_first {
                self.meets_still_near(tree, &ray, s, &counts)
            } else {
                tree.any(&ray, self.soon(), |i| {
                    if !counts(i) {
                        return false;
                    }
                    let hot = &self.hot[i as usize];
                    hot.index.as_deref().is_some_and(|index| index.blocked(&self.to_local_at(i, hot, &ray, s), s))
                })
            }
        } else {
            self.meets_with_moving(tree, near_first, &ray, s, &counts)
        }
    }

    #[inline(never)]
    fn meets_still_near(&self, still: &Bvh8, ray: &Ray, s: f32, counts: &impl Fn(u32) -> bool) -> bool {
        still.any_near(ray, self.soon(), |i| {
            if !counts(i) {
                return false;
            }
            let hot = &self.hot[i as usize];
            hot.index.as_deref().is_some_and(|index| index.blocked(&self.to_local_at(i, hot, ray, s), s))
        })
    }

    #[inline(never)]
    fn meets_with_moving(&self, still: &Bvh8, near_first: bool, ray: &Ray, s: f32, counts: &impl Fn(u32) -> bool) -> bool {
        let slabs = Slabs::new(ray);
        let hit_still = if near_first {
            still.any_near_slabs(&slabs, ray, self.soon(), |i| {
                if !counts(i) {
                    return false;
                }
                let hot = &self.hot[i as usize];
                hot.index.as_deref().is_some_and(|index| index.blocked(&self.to_local_at(i, hot, ray, s), s))
            })
        } else {
            still.any_slabs(&slabs, ray, self.soon(), |i| {
                if !counts(i) {
                    return false;
                }
                let hot = &self.hot[i as usize];
                hot.index.as_deref().is_some_and(|index| index.blocked(&self.to_local_at(i, hot, ray, s), s))
            })
        };
        hit_still || self.moving.any_slabs(&slabs, ray, s, self.soon(), |i| {
            if !counts(i) {
                return false;
            }
            let hot = &self.hot[i as usize];
            hot.index.as_deref().is_some_and(|index| index.blocked(&self.to_local_at(i, hot, ray, s), s))
        })
    }

    /// The triangles of items that count which are in the way of some of these lines
    /// while the shutter is open, and perhaps some more; nothing if it takes more
    /// than `most` packets to hold them.
    pub fn between(&self, all: &Lines, most: usize, counts: impl Fn(u32) -> bool) -> Option<Vec<Packet>> {
        let mut found = vec![];
        let mut look = |item: u32| {
            if !counts(item) {
                return false;
            }
            let it = &self.items[item as usize];
            let Some(all) = it.own(all) else { return true };
            let Some(index) = self.hot[item as usize].index.as_deref() else { return false };
            index.bvh.between(&all, |number| {
                found.push(Packet { item, number });
                found.len() > most
            })
        };
        let many = self.still.between(all, &mut look) || (!self.moving.is_empty() && self.moving.between(all, &mut look));
        (!many).then_some(found)
    }

    /// Is any of these triangles between `tmin` and `tmax`?
    #[inline]
    pub fn meets_one_of(&self, packets: &[Packet], ray: Ray, s: f32) -> bool {
        packets.chunk_by(|a, b| a.item == b.item).any(|same| {
            let i = same[0].item;
            let hot = &self.hot[i as usize];
            let Some(index) = hot.index.as_deref() else { return false };
            let local = self.to_local_at(i, hot, &ray, s);
            if let Some(si) = &index.strands {
                same.iter().any(|p| si.meets_packet(p.number, &local, s))
            } else if index.moves.is_empty() {
                same.iter().any(|p| index.test_still(p.number, &local).0.any())
            } else {
                same.iter().any(|p| index.test(p.number, &local, s).0.any())
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes;
    use em_base::{hash::Rng, v3};

    fn brute(w: &World, r: Ray, s: f32) -> f32 {
        let mut best = f32::INFINITY;
        for it in &w.items {
            let l = to_local(&r, &it.inv_at(s));
            for t in 0..it.shape.mesh.tri.len() {
                let [a, b, c] = it.shape.mesh.corners(t, s);
                let (e1, e2) = (b - a, c - a);
                let p = l.d.cross(e2);
                let inv = 1.0 / e1.dot(p);
                let q = (l.o - a).cross(e1);
                let (u, v, t) = ((l.o - a).dot(p) * inv, l.d.dot(q) * inv, e2.dot(q) * inv);
                if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > r.tmin && t < best {
                    best = t;
                }
            }
        }
        best
    }

    /// Rays that go together find what each would by itself, be they close
    /// together or not, and some lanes empty.
    #[test]
    fn bundles_find_what_single_rays_do() {
        let ball = Arc::new(Shape::new(shapes::sphere(10.0, 24)));
        let mut rng = Rng::new(11);
        let place = |rng: &mut Rng, (turn, fall): (f32, f32)| {
            let axis = v3(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)).norm();
            let (to, a) = (v3(rng.range(-90.0, 90.0), rng.range(-90.0, 90.0), rng.range(-90.0, 90.0)), rng.range(0.0, 6.0));
            let at = |a: f32, fall: f32| Xf::translate(to - V3::Y * fall) * Xf::rotate(axis, a) * Xf::scale(v3(1.0, 0.4, 0.7));
            Placed::new(ball.clone(), at(a, 0.0), at(a + turn, fall))
        };
        let world = World::new((0..90).map(|k| place(&mut rng, [(0.0, 0.0), (0.02, 0.1), (0.4, 0.0), (0.3, 60.0)][k % 4])).collect());
        let mut met = 0;
        for k in 0..3000 {
            // From rays of one pixel to such as have nothing in common.
            let wide = [1e-3, 0.05, 2.0][k % 3];
            let (o, d) = (v3(rng.range(-150.0, 150.0), rng.range(-150.0, 150.0), 200.0), v3(rng.range(-0.5, 0.5), rng.range(-0.5, 0.5), -1.0));
            let mut near = |v: V3, by: f32| {
                let all: [V3; LANES] = std::array::from_fn(|_| v + v3(rng.range(-by, by), rng.range(-by, by), rng.range(-by, by)));
                V3x8::from_lanes(|l| all[l])
            };
            let rays = Rays { o: near(o, wide), d: near(d, wide), tmin: Fx8::zero(), tmax: Fx8::splat(f32::INFINITY) };
            let (lanes, s) = (Mx8::from_bits(k as u32 % 251 + 3), Fx8::from_array(std::array::from_fn(|l| l as f32 / 7.0)));
            let hits = world.hit_together(rays.only(lanes), s);
            for (l, (r, h)) in rays.each().into_iter().zip(hits).enumerate() {
                let one = if lanes.has(l) { world.hit(r, s.lane(l)) } else { Hit::MISS };
                assert_eq!((h.item, h.tri), (one.item, one.tri), "bundle {k}, lane {l}");
                assert!(h.t == one.t || (h.t - one.t).abs() < 1e-3, "{} and {}", h.t, one.t);
                met += (h.item != Hit::NONE) as u32;
            }
        }
        assert!(met > 1000, "{met} hits");
    }

    /// A heap that falls by many times the size of what it is made of is no
    /// more work than one that lies.
    #[test]
    fn what_falls_is_as_little_work_as_what_lies() {
        let ball = Arc::new(Shape::new(shapes::sphere(0.3, 12)));
        let steps = |fall: f32| {
            let mut rng = Rng::new(3);
            let mut drop = || {
                let at = Xf::translate(v3(rng.range(-5.0, 5.0), rng.range(-5.0, 5.0), rng.range(-5.0, 5.0)));
                Placed::new(ball.clone(), at, Xf::translate(V3::Y * -fall) * at)
            };
            let world = World::new((0..400).map(|_| drop()).collect());
            let through = |k: usize| {
                let s = (k % 10) as f32 / 9.0;
                let ray = Ray { o: v3((k % 37) as f32 * 0.25 - 4.5, (k % 41) as f32 * 0.22 - 4.5 - fall * s, 50.0), d: -V3::Z, tmin: 0.0, tmax: f32::INFINITY };
                world.hit(ray, s).steps
            };
            (0..1500).map(through).sum::<f32>()
        };
        let (falls, lies) = (steps(40.0), steps(0.0));
        assert!(falls < 1.3 * lies, "{falls} steps against {lies}");
    }

    /// One thing without a surface does not make all others vanish.
    #[test]
    fn nothing_at_all_harms_nobody() {
        let (ball, none) = (Arc::new(Shape::new(shapes::sphere(1.0, 12))), Arc::new(Shape::new(Mesh::default())));
        let sway = |k: f32| Xf { y: v3(k, 1.0, 0.0), ..Xf::ID };
        for ends in [0.0, 1e-3, 0.3].map(|k| [Xf::ID, sway(k)]) {
            let mut things: Vec<Placed> = (0..20).map(|_| Placed::new(none.clone(), ends[0], ends[1])).collect();
            things.push(Placed::new(ball.clone(), Xf::ID, Xf::ID));
            let w = World::new(things);
            assert_eq!(w.hit(Ray { o: v3(0.0, 0.0, 5.0), d: -V3::Z, tmin: 0.0, tmax: f32::INFINITY }, 0.3).item, 20);
            assert!((w.bounds().size().x - 2.0).abs() < 0.1, "{:?}", w.bounds());
        }
    }

    /// What sways a little and what turns fast both stay within their bounds,
    /// arrive where they should, and are where `at` and `inv_at` both say.
    #[test]
    fn moving_things_are_where_they_say() {
        let ball = Arc::new(Shape::new(shapes::sphere(1.0, 12)));
        let here = Xf::translate(v3(40.0, 5.0, -80.0)) * Xf::rotate(v3(0.3, 1.0, 0.2).norm(), 0.8) * Xf::scale(v3(3.0, 20.0, 5.0));
        let lean = |k: f32| Xf { y: v3(k, 1.0, 0.4 * k), ..Xf::ID };
        for (step, kind) in [(Xf::ID, Motion::Still), (lean(0.004), Motion::Sways), (Xf::rotate(V3::Z, 0.5), Motion::Turns)] {
            let there = here * step;
            let i = Placed::new(ball.clone(), here, there);
            assert_eq!(i.motion, kind);
            assert!([(0.0, here), (1.0, there)].iter().all(|(s, x)| (i.at(*s).point(V3::ONE) - x.point(V3::ONE)).len() < 1e-3));
            let b = i.bounds();
            for s in [0.0, 0.3, 0.5, 0.9] {
                for q in i.shape.mesh.p.iter().step_by(7) {
                    let p = i.at(s).point(*q);
                    assert!((i.inv_at(s).point(p) - *q).len() < 1e-4);
                    assert!((p.max(b.lo).min(b.hi) - p).len() < 1e-4, "{p:?} outside {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_shape_that_has_moved_is_as_good_as_new() {
        let old = shapes::sphere(1.0, 40);
        let mut now = old.clone();
        now.p.iter_mut().for_each(|p| *p = v3(p.x * 1.5 + 0.3 * (4.0 * p.y).sin(), p.y * 0.7, p.z + 0.2 * p.x * p.x));
        now.motion = now.p.iter().map(|p| v3(0.1 * p.y, 0.2, -0.1 * p.x)).collect();
        let old = Arc::new(Shape::new(old));
        let (moved, new) = (old.moved(now.clone()), Shape::new(now));
        assert_eq!((moved.bounds().lo, moved.bounds().hi), (new.bounds().lo, new.bounds().hi));
        assert!(old.index.get().is_none(), "no ray has asked for a tree");
        let mut rng = Rng::new(3);
        let mut hits = 0;
        for i in 0..2000 {
            let mut at = |r: f32| v3(rng.range(-r, r), rng.range(-r, r), rng.range(-r, r));
            let (o, to) = (at(4.0), at(1.2));
            let ray = Ray { o, d: (to - o).norm(), tmin: 0.0, tmax: f32::INFINITY };
            let s = (i % 5) as f32 * 0.25;
            let far = |shape: &Shape| {
                let mut r = ray;
                shape.hit(&mut r, s).0.map(|_| r.tmax)
            };
            let (a, b) = (far(&moved), far(&new));
            assert_eq!(a, b, "{ray:?}");
            assert_eq!(moved.blocked(&ray, s), new.blocked(&ray, s));
            hits += a.is_some() as u32;
        }
        assert!(hits > 500, "{hits}");
        assert!(old.index.get().is_some() && moved.before.take().is_none(), "it had the tree of the old one, and let go of it");
    }

    #[test]
    fn a_shape_goes_to_where_it_is_later() {
        let ball = shapes::sphere(1.0, 24);
        let mut later = ball.clone();
        later.p.iter_mut().for_each(|p| *p = v3(p.x * 1.2, p.y + 0.4, p.z));
        let shape = Arc::new(Shape::new(ball.clone()));
        let on_its_way = shape.towards(&later).expect("it moves");
        for t in 0..later.tri.len() {
            let [a, b] = [on_its_way.mesh.corners(t, 1.0), later.corners(t, 0.0)];
            assert!((0..3).all(|k| (a[k] - b[k]).len() < 1e-6));
        }
        assert!(shape.towards(&ball).is_none() && shape.towards(&shapes::sphere(1.0, 25)).is_none());
    }

    #[test]
    fn a_softer_shape_is_hit_where_the_other_is() {
        let spring = Spring { on: None, at: V3::ZERO, dir: V3::Y, len: 1.0, soft: 2.0, flutter: 0.0, corners: 0..9 };
        let old = Arc::new(Shape::new(Mesh { springs: Arc::new(vec![spring]), ..shapes::sphere(1.0, 24) }));
        let soft = old.softer(0.25);
        assert_eq!(soft.mesh.springs[0].soft, 0.5);
        assert!(old.index.get().is_none(), "no ray has asked for a tree");
        let hit = |s: &Shape, x: f32| s.hit(&mut Ray { o: v3(x, 0.3, 5.0), d: -V3::Z, tmin: 0.0, tmax: f32::INFINITY }, 0.0);
        for x in [-0.9, -0.2, 0.0, 0.41, 2.0] {
            assert_eq!(hit(&soft, x), hit(&old, x), "{x}");
        }
    }

    #[test]
    fn a_shape_whose_parts_have_changed_places_is_as_quick_as_new() {
        let mut rng = Rng::new(5);
        let mut strewn = || {
            let mut all = Mesh::default();
            for _ in 0..800 {
                let mut bit = shapes::sphere(0.05, 6);
                bit.transform(&Xf::translate(v3(rng.range(-9.0, 9.0), rng.range(-9.0, 9.0), rng.range(-9.0, 9.0))));
                all.append(&bit);
            }
            all
        };
        let (old, now) = (Arc::new(Shape::new(strewn())), strewn());
        let (moved, new) = (old.moved(now.clone()).index().bvh.cost(), Shape::new(now).index().bvh.cost());
        assert!(moved < new * PARTED, "{moved}, new {new}");
    }

    #[test]
    fn tree_agrees_with_brute_force() {
        let mut rng = Rng::new(7);
        let ball = Arc::new(Shape::new(shapes::sphere(1.0, 24)));
        let cube = Arc::new(Shape::new(shapes::rounded_box(v3(2.0, 1.0, 1.5), 0.2, 3)));
        // A drop that stretches, swings and twists while the shutter is open.
        let mut drop = shapes::sphere(1.0, 24);
        drop.motion = drop.p.iter().map(|p| v3(p.y * 0.8 - p.z * 0.3, p.y.abs() - 0.5, p.x * p.y)).collect();
        let drop = Arc::new(Shape::new(drop));
        let items = (0..40)
            .map(|i| {
                let mut at = || v3(rng.range(-6.0, 6.0), rng.range(-6.0, 6.0), rng.range(-6.0, 6.0));
                let (a, b) = (at(), at());
                let r = Xf::rotate(v3(0.3, 0.9, 0.2).norm(), i as f32);
                let open = Xf::translate(a) * r;
                let close = [Xf::translate(a + b * 0.05) * r, open, Xf::translate(b) * r * r][i % 3];
                Placed::new([&ball, &cube, &drop][i / 2 % 3].clone(), open, close)
            })
            .collect();
        let w = World::new(items);
        let mut hits = 0;
        for _ in 0..3000 {
            let o = v3(rng.range(-9.0, 9.0), rng.range(-9.0, 9.0), rng.range(-9.0, 9.0));
            let to = v3(rng.range(-5.0, 5.0), rng.range(-5.0, 5.0), rng.range(-5.0, 5.0));
            let d = (to - o).norm();
            let (r, s) = (Ray { o, d, tmin: 1e-4, tmax: f32::INFINITY }, rng.f());
            let (a, b) = (w.hit(r, s).t, brute(&w, r, s));
            assert!((a - b).abs() < 1e-3 || (a.is_infinite() && b.is_infinite()), "{a} vs {b}");
            assert_eq!(w.blocked(r, s), b.is_finite());
            hits += b.is_finite() as u32;
        }
        assert!(hits > 500);
    }

    /// A box holds its shape however it is turned and wherever it goes while
    /// the shutter is open, and with less room to spare than a turned box has.
    /// Things that stand, sway, turn, fall and change their shape: whatever is in
    /// the way of a line from one box to another is among what comes between them.
    #[test]
    fn nothing_between_two_boxes_is_missed() {
        let mut rng = Rng::new(3);
        let ball = shapes::sphere(1.0, 16);
        let grown = Mesh { p: ball.p.iter().map(|p| *p * 1.3 + v3(0.2, 0.0, 0.1)).collect(), ..ball.clone() };
        let still = Arc::new(Shape::new(ball));
        let grows = Arc::new(still.towards(&grown).expect("it changes"));
        let items = (0..160).map(|i| {
            let turn = |rng: &mut Rng| Xf::rotate(v3(rng.f(), 1.0, rng.f()).norm(), rng.f() * 6.0);
            let at = Xf::translate(v3(rng.f() * 80.0 - 40.0, rng.f() * 40.0 - 20.0, -20.0 - 60.0 * rng.f()));
            let here = at * turn(&mut rng) * Xf::scale(v3(0.4 + rng.f(), 0.1 + 2.0 * rng.f(), 0.4 + rng.f()));
            let there = match i % 8 {
                0 => Xf::translate(v3(0.0, -6.0, 0.0)) * here,
                1 => Xf { y: v3(0.02, 1.0, 0.01), ..Xf::ID } * here,
                2 if i < 24 => here * turn(&mut rng),
                _ => here,
            };
            Placed::new(if i % 8 == 3 { grows.clone() } else { still.clone() }, here, there)
        });
        let world = World::new(items.collect());
        let counts = |i: u32| i % 5 != 0;
        let (mut clear, mut few, mut many, mut dark) = (0, 0, 0, 0);
        for _ in 0..3000 {
            let mut around = |z: f32, size: f32| {
                let c = v3(rng.f() * 40.0 - 20.0, rng.f() * 20.0 - 10.0, z);
                let half = v3(rng.f(), rng.f(), rng.f()) * size;
                Aabb::new(c - half, c + half)
            };
            let (from, to) = (around(0.0, 0.8), around(-100.0, 0.5));
            let Some(found) = world.between(&Lines::new(from, to), 24, counts) else {
                many += 1;
                continue;
            };
            (clear, few) = (clear + found.is_empty() as usize, few + !found.is_empty() as usize);
            for _ in 0..24 {
                let mut within = |b: &Aabb| b.lo + b.size() * v3(rng.f(), rng.f(), rng.f());
                let (a, b) = (within(&from), within(&to));
                let (ray, s) = (Ray { o: a, d: (b - a).norm(), tmin: 0.0, tmax: (b - a).len() }, rng.f());
                let met = world.meets(ray, s, counts);
                assert_eq!(met, world.meets_one_of(&found, ray, s), "{} packets", found.len());
                dark += met as usize;
            }
        }
        assert!(clear > 300 && few > 300 && many < 1500 && dark > 3000, "{clear} clear, {few} with few, {many} with many, {dark} dark");
    }

    #[test]
    fn boxes_fit_turned_shapes() {
        let ball = Arc::new(Shape::new(shapes::sphere(10.0, 32)));
        let mut rng = Rng::new(5);
        for turn in [0.0, 0.02, 0.4] {
            let (mut fits, mut loose) = (0.0, 0.0);
            for _ in 0..20 {
                let axis = v3(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)).norm();
                let (far, a) = (v3(rng.range(-500.0, 500.0), 0.0, 40.0), rng.range(0.0, 6.0));
                let at = |a: f32| Xf::translate(far) * Xf::rotate(axis, a) * Xf::translate(v3(0.0, 10.0, 0.0));
                let placed = Placed::new(ball.clone(), at(a), at(a + turn));
                let (b, mut own) = (placed.bounds(), Aabb::EMPTY);
                for s in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let xf = placed.at(s);
                    ball.mesh.p.iter().for_each(|p| own.grow(xf.point(*p)));
                }
                assert_eq!((b.lo.min(own.lo), b.hi.max(own.hi)), (b.lo, b.hi), "turned by {turn}");
                fits += b.half_area() / own.half_area();
                loose += ball.bounds().transformed(&placed.at(0.0)).half_area() / own.half_area();
            }
            assert!(fits < 0.85 * loose, "turned by {turn}: {fits} against {loose}");
        }
    }

    /// Compact `HotItem` transforms and `no_shadow` flags match `Placed` across
    /// still, swaying and turning items.
    #[test]
    fn compact_items_match_placed_transforms() {
        let ball = Arc::new(Shape::new(shapes::sphere(2.0, 12)));
        let base = Xf::translate(v3(3.0, -2.0, 4.0)) * Xf::rotate(V3::Y, 0.5);
        let items = vec![
            Placed::new(ball.clone(), base, base),
            Placed::new(ball.clone(), base, Xf::translate(v3(0.0, 0.1, 0.0)) * base).shadowless(true),
            Placed::new(ball, base, Xf::rotate(V3::Z, 0.8) * base),
        ];
        let w = World::new(items);
        assert_eq!(w.sway_inv.len(), 1);
        let ray = Ray { o: v3(1.5, -0.7, 2.3), d: v3(-0.4, 0.8, -0.5).norm(), tmin: 1e-4, tmax: 25.0 };
        for (i, it) in w.items.iter().enumerate() {
            assert_eq!(w.no_shadow(i as u32), it.no_shadow);
            let hot = &w.hot[i];
            for s in [0.0, 0.35, 1.0] {
                let got = w.inv_at(i as u32, hot, s);
                let want = it.inv_at(s);
                assert_eq!(got, want);
                let got_ray = w.to_local_at(i as u32, hot, &ray, s);
                let want_ray = to_local(&ray, &want);
                assert_eq!(got_ray.o, want_ray.o);
                assert_eq!(got_ray.d, want_ray.d);
            }
        }
    }

    /// When `skip_no_shadow` is true, `meets_shadow` walks the caster-only tree
    /// and never passes shadowless items to `counts`, while `skip_no_shadow`
    /// false still visits them.
    #[test]
    fn shadow_tree_omits_shadowless_items() {
        let sheet = Arc::new(Shape::new(shapes::plane(10.0, 10.0)));
        let at = |y: f32| Xf::translate(v3(0.0, y, 0.0));
        let w = World::new(vec![
            Placed::new(sheet.clone(), at(0.0), at(0.0)).shadowless(true),
            Placed::new(sheet, at(-5.0), at(-5.0)),
        ]);
        assert!(w.shadow_still.is_some());
        let ray = Ray { o: v3(0.0, 5.0, 0.0), d: -V3::Y, tmin: 0.0, tmax: 100.0 };
        let seen = std::cell::RefCell::new(vec![]);
        assert!(w.meets_shadow(ray, 0.0, true, |i| {
            seen.borrow_mut().push(i);
            !w.no_shadow(i)
        }));
        assert_eq!(*seen.borrow(), vec![1]);
        seen.borrow_mut().clear();
        assert!(w.meets_shadow(ray, 0.0, false, |i| {
            seen.borrow_mut().push(i);
            i == 0
        }));
        assert!(seen.borrow().contains(&0));
    }

    /// Nearest-child-first `Bvh8::any_near` agrees with `Bvh8::any` on deep
    /// meshes and large multi-node worlds.
    #[test]
    fn any_near_matches_any() {
        let ball = Shape::new(shapes::sphere(2.0, 28));
        let idx = ball.index();
        assert!(idx.bvh.node_count() >= 16, "need a deep mesh, got {}", idx.bvh.node_count());
        let mut rng = Rng::new(314);
        let (mut hits, mut misses) = (0, 0);
        for _ in 0..2000 {
            let o = v3(rng.range(-4.0, 4.0), rng.range(-4.0, 4.0), rng.range(-4.0, 4.0));
            let d = (v3(rng.range(-2.5, 2.5), rng.range(-2.5, 2.5), rng.range(-2.5, 2.5)) - o).norm();
            let r = Ray { o, d, tmin: 1e-4, tmax: rng.range(0.5, 10.0) };
            let a = idx.bvh.any(&r, |_| {}, |k| idx.test_still(k, &r).0.any());
            let b = idx.bvh.any_near(&r, |_| {}, |k| idx.test_still(k, &r).0.any());
            assert_eq!(a, b);
            if a { hits += 1; } else { misses += 1; }
        }
        assert!(hits > 100 && misses > 100);
    }

    /// Deep still worlds (`still.node_count() >= 16`) routed through the
    /// outlined `meets_still_near` helper agree with `World::hit` on every ray.
    #[test]
    fn meets_still_near_matches_hit() {
        let ball = Arc::new(Shape::new(shapes::sphere(0.6, 8)));
        let mut rng = Rng::new(2027);
        let items: Vec<Placed> = (0..160)
            .map(|_| {
                let at = Xf::translate(v3(rng.range(-12.0, 12.0), rng.range(-12.0, 12.0), rng.range(-12.0, 12.0)));
                Placed::new(ball.clone(), at, at)
            })
            .collect();
        let w = World::new(items);
        assert!(w.still.node_count() >= 16, "need deep world tree, got {}", w.still.node_count());
        let (mut hits, mut misses) = (0, 0);
        for _ in 0..1500 {
            let o = v3(rng.range(-16.0, 16.0), rng.range(-16.0, 16.0), rng.range(-16.0, 16.0));
            let d = (v3(rng.range(-10.0, 10.0), rng.range(-10.0, 10.0), rng.range(-10.0, 10.0)) - o).norm();
            let r = Ray { o, d, tmin: 1e-4, tmax: rng.range(5.0, 30.0) };
            let met = w.meets(r, 0.0, |_| true);
            let hit = w.hit(r, 0.0).item != Hit::NONE;
            assert_eq!(met, hit);
            if met { hits += 1; } else { misses += 1; }
        }
        assert!(hits > 100 && misses > 100);
    }

    #[test]
    fn update_in_place_refits_index_and_matches_fresh_shape() {
        // Subdivide into a 6x6 grid so the BVH has multiple internal nodes.
        let mut m = Mesh::default();
        let n = 7usize;
        for j in 0..n {
            for i in 0..n {
                m.push(v3(i as f32 * 2.0 - 6.0, 0.0, j as f32 * 2.0 - 6.0), V3::Y, [i as f32, j as f32]);
            }
        }
        for j in 0..n - 1 {
            for i in 0..n - 1 {
                let k = (j * n + i) as u32;
                m.quad(k, k + n as u32, k + n as u32 + 1, k + 1);
            }
        }
        let mut deform = |mesh: &mut Mesh| {
            mesh.motion = vec![V3::ZERO; mesh.p.len()];
            for (k, p) in mesh.p.iter_mut().enumerate() {
                let dy = 0.4 * (p.x * 0.5).sin() * (p.z * 0.5).cos();
                p.y = dy;
                mesh.motion[k] = v3(0.0, 0.15, 0.0);
            }
        };
        let mut from_rest_cost = 0.0;
        let from_rest = Shape::from_rest(m.clone(), &mut from_rest_cost, &mut deform);
        let moved = Arc::new(Shape::new(m.clone())).moved(from_rest.mesh.clone());
        let mut shape = Shape::new(m);
        let old_ptr: *const Index = shape.index();
        let mut base_cost = 0.0;
        shape.update_in_place(&mut base_cost, &mut deform);
        assert_eq!(shape.index() as *const Index, old_ptr, "index must be refitted in place without reallocating");
        assert!(base_cost > 0.0 && (from_rest_cost - base_cost).abs() < 1e-4);
        let mut rng = Rng::new(99);
        let mut hits = 0;
        for _ in 0..500 {
            let o = v3(rng.range(-8.0, 8.0), 5.0, rng.range(-8.0, 8.0));
            let d = v3(rng.range(-0.3, 0.3), -1.0, rng.range(-0.3, 0.3)).norm();
            for s in [0.0f32, 0.5] {
                let (mut r1, mut r2, mut r3) = (
                    Ray { o, d, tmin: 1e-4, tmax: 50.0 },
                    Ray { o, d, tmin: 1e-4, tmax: 50.0 },
                    Ray { o, d, tmin: 1e-4, tmax: 50.0 },
                );
                let (h1, _) = shape.index().hit(&mut r1, s);
                let (h2, _) = from_rest.index().hit(&mut r2, s);
                let (h3, _) = moved.index().hit(&mut r3, s);
                assert_eq!(h1, h2);
                assert_eq!(h2, h3);
                assert_eq!(r1.tmax, r2.tmax);
                assert_eq!(r2.tmax, r3.tmax);
                if h1.is_some() {
                    hits += 1;
                }
            }
        }
        assert!(hits > 200);
    }

    #[test]
    fn towards_skips_unindexed_intermediate_and_lone_rest_index() {
        let mut m0 = Mesh::default();
        for j in 0..5usize {
            for i in 0..5usize {
                m0.push(v3(i as f32, 0.0, j as f32), V3::Y, [0.0; 2]);
            }
        }
        for j in 0..4usize {
            for i in 0..4usize {
                let k = (j * 5 + i) as u32;
                m0.quad(k, k + 5, k + 6, k + 1);
            }
        }
        let shift = |dy: f32| {
            let mut m = m0.clone();
            m.p.iter_mut().for_each(|p| p.y += dy);
            m
        };
        let first = Arc::new(Shape::new(m0.clone()));
        let mid = Arc::new(first.moved(shift(0.2)));
        let end = shift(0.4);
        let exposed = mid.towards(&end).expect("moved");
        let _ = exposed.index();
        assert!(mid.index.get().is_none(), "intermediate moved shape must not build a dead index");
        // A lone unindexed base (strong_count == 1) builds directly from topology without indexing base.
        let lone_shifted = shift(0.3);
        let lone_base = Arc::new(Shape::new(m0));
        let lone_weak = Arc::downgrade(&lone_base);
        let lone_moved = lone_base.moved(lone_shifted);
        drop(lone_base);
        let _ = lone_moved.index();
        assert!(lone_weak.upgrade().is_none());
    }
}
