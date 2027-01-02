//! From ray hits to the geometry that shading needs, eight at a time.

use crate::mesh::Mesh;
use crate::world::{splat_xf, Hit, Motion, Placed, World};
use em_base::simd::{columns8, Normals8, LANES};
use em_base::{Fx8, Mx8, V3x8, Xf8, V3};

/// Position, u, normal and v of a vertex: one row that loads in one go.
pub(crate) type Vertex = [f32; 8];

pub(crate) fn vertices(m: &Mesh) -> Vec<Vertex> {
    let row = |((p, n), uv): ((&V3, &V3), &[f32; 2])| [p.x, p.y, p.z, uv[0], n.x, n.y, n.z, uv[1]];
    m.p.iter().zip(&m.n).zip(&m.uv).map(row).collect()
}

/// Where eight rays met surfaces.
#[derive(Clone)]
pub struct Contact {
    /// Object-space position and unit shading normal.
    pub po: V3x8,
    pub no: V3x8,
    /// Surface coordinates.
    pub u: Fx8,
    pub v: Fx8,
    /// World position.
    pub p: V3x8,
    /// Unit world normals pointing out of the object: of the flat triangle,
    /// and interpolated between its corners.
    pub ng: V3x8,
    pub n: V3x8,
    /// World direction in which u grows; its length means nothing.
    pub t: V3x8,
    /// Typical length of an object unit in the world.
    pub scale: Fx8,
    /// Bitmask of lanes that hit a strand coat (0 for ordinary meshes).
    /// On strand lanes `corners[1].uv` stores `[hair_r, strand_id]`.
    pub strand_bits: u8,
    pub(crate) corners: [Corner; 3],
    pub(crate) xf: Xf8,
    pub(crate) normals: Normals8,
}

/// One corner of eight triangles, in object space.
#[derive(Copy, Clone)]
pub(crate) struct Corner {
    pub(crate) p: V3x8,
    pub(crate) n: V3x8,
    pub(crate) uv: [Fx8; 2],
}

impl Contact {
    /// Lanes that hit a strand coat rather than a triangle mesh.
    #[inline(always)]
    pub fn is_strand(&self) -> Mx8 {
        Mx8::from_bits(self.strand_bits as u32)
    }

    /// Hair cylinder radius in world cm (0 on triangle lanes).
    #[inline(always)]
    pub fn hair_r(&self) -> Fx8 {
        if self.strand_bits != 0 { self.is_strand().select(self.corners[1].uv[0], Fx8::zero()) } else { Fx8::zero() }
    }

    /// Deterministic per-hair random value in [0, 1) on strand lanes.
    #[inline(always)]
    pub fn strand_id(&self) -> Fx8 {
        self.corners[1].uv[1]
    }

    /// World direction of an object-space normal, unit length.
    #[inline(always)]
    pub fn normal(&self, n: V3x8) -> V3x8 {
        self.normals.apply(n)
    }

    /// How the shading normal turns along the surface, in the world, as two
    /// ways and two slopes: a step `v` changes it by the sum of `slope *
    /// v.dot(way)`.
    pub fn turns(&self) -> ([V3x8; 2], [V3x8; 2]) {
        let [a, b, c] = &self.corners;
        let (e1, e2) = (self.xf.vector(b.p - a.p), self.xf.vector(c.p - a.p));
        let nn = e1.cross(e2);
        let k = nn.len2().max(Fx8::splat(1e-30)).recip();
        let n = self.normal(a.n);
        ([e2.cross(nn) * k, nn.cross(e1) * k], [self.normal(b.n) - n, self.normal(c.n) - n])
    }

    /// The same surface a small `step` further in the world, as if the triangle
    /// went on beyond its edges.
    pub fn moved(&self, step: V3x8) -> Contact {
        let [a, b, c] = &self.corners;
        let (ways, _) = self.turns();
        let (x, y) = (step.dot(ways[0]), step.dot(ways[1]));
        let uv = |k: usize| (b.uv[k] - a.uv[k]) * x + (c.uv[k] - a.uv[k]) * y;
        let no = (self.no + (b.n - a.n) * x + (c.n - a.n) * y).norm();
        Contact {
            po: self.po + (b.p - a.p) * x + (c.p - a.p) * y,
            no,
            u: self.u + uv(0),
            v: self.v + uv(1),
            p: self.p + step,
            n: self.normal(no),
            ..self.clone()
        }
    }

    /// Strongest curvature along the edges of the triangles, in 1/cm of object
    /// space: how fast the normal turns. Positive where the shape bulges.
    pub fn curvature(&self) -> Fx8 {
        let stronger = |a: Fx8, b: Fx8| b.abs().gt(a.abs()).select(b, a);
        let [a, b, c] = self.curvatures();
        stronger(stronger(a, b), c)
    }

    /// Curvature in the direction in which there is least: that of a ball,
    /// but none for a pipe.
    pub fn roundness(&self) -> Fx8 {
        let weaker = |a: Fx8, b: Fx8| b.abs().lt(a.abs()).select(b, a);
        let [a, b, c] = self.curvatures();
        weaker(weaker(a, b), c)
    }

    fn curvatures(&self) -> [Fx8; 3] {
        [(0, 1), (1, 2), (2, 0)].map(|(a, b)| {
            let (a, b) = (&self.corners[a], &self.corners[b]);
            let e = b.p - a.p;
            (b.n - a.n).dot(e) / e.len2().max(Fx8::splat(1e-12))
        })
    }

    /// Mean horizontal edge length of the hit triangle, in object units: tells
    /// water materials the exact local mesh spacing for seamless wave handoff.
    pub fn spacing(&self) -> Fx8 {
        let [a, b, c] = &self.corners;
        let edge = |u: &Corner, v: &Corner| {
            let (dx, dz) = (v.p.x - u.p.x, v.p.z - u.p.z);
            (dx * dx + dz * dz).sqrt()
        };
        (edge(a, b) + edge(b, c) + edge(c, a)) * (1.0 / 3.0)
    }

    /// Object-space gradient of a surface coordinate: 0 for u, 1 for v.
    pub fn slope(&self, c: usize) -> V3x8 {
        let [a, b, d] = &self.corners;
        let (e1, e2) = (b.p - a.p, d.p - a.p);
        let n = e1.cross(e2);
        let along = e2.cross(n) * (b.uv[c] - a.uv[c]) + n.cross(e1) * (d.uv[c] - a.uv[c]);
        along * n.len2().max(Fx8::splat(1e-20)).recip()
    }
}

impl World {
    /// Geometry at eight hits, each at its own shutter time. Every lane must
    /// hold a real hit.
    #[inline]
    pub fn contact(&self, hits: [&Hit; LANES], s: Fx8) -> Contact {
        if self.has_strands && hits.iter().any(|h| self.items[h.item as usize].shape.strands.is_some()) {
            return self.contact_strands(hits, s);
        }
        self.contact_mesh(hits, s)
    }

    #[inline(always)]
    pub(crate) fn contact_mesh(&self, hits: [&Hit; LANES], s: Fx8) -> Contact {
        let i0 = hits[0].item;
        let same = hits[1].item == i0
            && hits[2].item == i0
            && hits[3].item == i0
            && hits[4].item == i0
            && hits[5].item == i0
            && hits[6].item == i0
            && hits[7].item == i0;
        let (corners, xf, scale) = if same {
            self.contact_same(i0, hits, s)
        } else {
            self.contact_mixed(hits, s)
        };
        let [ca, cb, cc] = &corners;
        let b = Fx8::from_array([hits[0].u, hits[1].u, hits[2].u, hits[3].u, hits[4].u, hits[5].u, hits[6].u, hits[7].u]);
        let c = Fx8::from_array([hits[0].v, hits[1].v, hits[2].v, hits[3].v, hits[4].v, hits[5].v, hits[6].v, hits[7].v]);
        let a = Fx8::one() - b - c;
        let uv = |k: usize| ca.uv[k].mul_add(a, cb.uv[k].mul_add(b, cc.uv[k] * c));
        let po = ca.p * a + cb.p * b + cc.p * c;
        let no = (ca.n * a + cb.n * b + cc.n * c).norm();
        let (e1, e2) = (cb.p - ca.p, cc.p - ca.p);
        let (du1, dv1) = (cb.uv[0] - ca.uv[0], cb.uv[1] - ca.uv[1]);
        let (du2, dv2) = (cc.uv[0] - ca.uv[0], cc.uv[1] - ca.uv[1]);
        let tangent = (e1 * dv2 - e2 * dv1) * Fx8::one().copysign(du1 * dv2 - du2 * dv1);

        let normals = xf.normals();
        Contact {
            po,
            no,
            u: uv(0),
            v: uv(1),
            p: xf.point(po),
            ng: normals.apply(e1.cross(e2)),
            n: normals.apply(no),
            t: xf.vector(tangent),
            scale,
            strand_bits: 0,
            corners,
            xf,
            normals,
        }
    }

    #[inline(always)]
    fn contact_same(&self, i0: u32, hits: [&Hit; LANES], s: Fx8) -> ([Corner; 3], Xf8, Fx8) {
        let it = &self.items[i0 as usize];
        let hot = &self.hot[i0 as usize];
        let verts = hot.index.as_deref().expect("hit item has an index").vertices.as_slice();
        let mesh = &it.shape.mesh;
        let tri = [
            mesh.tri[hits[0].tri as usize],
            mesh.tri[hits[1].tri as usize],
            mesh.tri[hits[2].tri as usize],
            mesh.tri[hits[3].tri as usize],
            mesh.tri[hits[4].tri as usize],
            mesh.tri[hits[5].tri as usize],
            mesh.tri[hits[6].tri as usize],
            mesh.tri[hits[7].tri as usize],
        ];
        let mut corners = [corner_same(verts, &tri, 0), corner_same(verts, &tri, 1), corner_same(verts, &tri, 2)];
        if !mesh.motion.is_empty() {
            deform_same(&mesh.motion, &mesh.normal_motion, &tri, s, &mut corners);
        }
        let xf = if hot.motion == Motion::Still { splat_xf(&it.xf[0]) } else { xf_moving_same(it, s) };
        (corners, xf, Fx8::splat(it.scale))
    }

    #[inline(never)]
    fn contact_mixed(&self, hits: [&Hit; LANES], s: Fx8) -> ([Corner; 3], Xf8, Fx8) {
        let items: [&Placed; LANES] = [
            &self.items[hits[0].item as usize],
            &self.items[hits[1].item as usize],
            &self.items[hits[2].item as usize],
            &self.items[hits[3].item as usize],
            &self.items[hits[4].item as usize],
            &self.items[hits[5].item as usize],
            &self.items[hits[6].item as usize],
            &self.items[hits[7].item as usize],
        ];
        let verts: [&[Vertex]; LANES] = [
            self.hot[hits[0].item as usize].index.as_deref().expect("hit item has an index").vertices.as_slice(),
            self.hot[hits[1].item as usize].index.as_deref().expect("hit item has an index").vertices.as_slice(),
            self.hot[hits[2].item as usize].index.as_deref().expect("hit item has an index").vertices.as_slice(),
            self.hot[hits[3].item as usize].index.as_deref().expect("hit item has an index").vertices.as_slice(),
            self.hot[hits[4].item as usize].index.as_deref().expect("hit item has an index").vertices.as_slice(),
            self.hot[hits[5].item as usize].index.as_deref().expect("hit item has an index").vertices.as_slice(),
            self.hot[hits[6].item as usize].index.as_deref().expect("hit item has an index").vertices.as_slice(),
            self.hot[hits[7].item as usize].index.as_deref().expect("hit item has an index").vertices.as_slice(),
        ];
        let tri = [
            items[0].shape.mesh.tri[hits[0].tri as usize],
            items[1].shape.mesh.tri[hits[1].tri as usize],
            items[2].shape.mesh.tri[hits[2].tri as usize],
            items[3].shape.mesh.tri[hits[3].tri as usize],
            items[4].shape.mesh.tri[hits[4].tri as usize],
            items[5].shape.mesh.tri[hits[5].tri as usize],
            items[6].shape.mesh.tri[hits[6].tri as usize],
            items[7].shape.mesh.tri[hits[7].tri as usize],
        ];
        let mut corners = [corner_mixed(&verts, &tri, 0), corner_mixed(&verts, &tri, 1), corner_mixed(&verts, &tri, 2)];
        if items.iter().any(|i| !i.shape.mesh.motion.is_empty()) {
            deform_mixed(&items, &tri, s, &mut corners);
        }
        let all_still = self.hot[hits[0].item as usize].motion == Motion::Still
            && self.hot[hits[1].item as usize].motion == Motion::Still
            && self.hot[hits[2].item as usize].motion == Motion::Still
            && self.hot[hits[3].item as usize].motion == Motion::Still
            && self.hot[hits[4].item as usize].motion == Motion::Still
            && self.hot[hits[5].item as usize].motion == Motion::Still
            && self.hot[hits[6].item as usize].motion == Motion::Still
            && self.hot[hits[7].item as usize].motion == Motion::Still;
        let xf = if all_still {
            Xf8::load([
                &items[0].xf[0],
                &items[1].xf[0],
                &items[2].xf[0],
                &items[3].xf[0],
                &items[4].xf[0],
                &items[5].xf[0],
                &items[6].xf[0],
                &items[7].xf[0],
            ])
        } else {
            xf_moving_mixed(&items, s)
        };
        let scale = Fx8::from_array([
            items[0].scale,
            items[1].scale,
            items[2].scale,
            items[3].scale,
            items[4].scale,
            items[5].scale,
            items[6].scale,
            items[7].scale,
        ]);
        (corners, xf, scale)
    }
}

#[inline(always)]
fn corner_same(verts: &[Vertex], tri: &[[u32; 3]; LANES], k: usize) -> Corner {
    let [x, y, z, u, nx, ny, nz, v] = columns8([
        &verts[tri[0][k] as usize],
        &verts[tri[1][k] as usize],
        &verts[tri[2][k] as usize],
        &verts[tri[3][k] as usize],
        &verts[tri[4][k] as usize],
        &verts[tri[5][k] as usize],
        &verts[tri[6][k] as usize],
        &verts[tri[7][k] as usize],
    ]);
    Corner { p: V3x8::new(x, y, z), n: V3x8::new(nx, ny, nz), uv: [u, v] }
}

#[inline(always)]
fn corner_mixed(verts: &[&[Vertex]; LANES], tri: &[[u32; 3]; LANES], k: usize) -> Corner {
    let [x, y, z, u, nx, ny, nz, v] = columns8([
        &verts[0][tri[0][k] as usize],
        &verts[1][tri[1][k] as usize],
        &verts[2][tri[2][k] as usize],
        &verts[3][tri[3][k] as usize],
        &verts[4][tri[4][k] as usize],
        &verts[5][tri[5][k] as usize],
        &verts[6][tri[6][k] as usize],
        &verts[7][tri[7][k] as usize],
    ]);
    Corner { p: V3x8::new(x, y, z), n: V3x8::new(nx, ny, nz), uv: [u, v] }
}

#[cold]
#[inline(never)]
fn deform_same(motion: &[V3], normal_motion: &[V3], tri: &[[u32; 3]; LANES], s: Fx8, corners: &mut [Corner; 3]) {
    for k in 0..3 {
        corners[k].p = corners[k].p.madd(V3x8::from_lanes(|l| motion[tri[l][k] as usize]), s);
    }
    if !normal_motion.is_empty() {
        for k in 0..3 {
            corners[k].n = corners[k].n.madd(V3x8::from_lanes(|l| normal_motion[tri[l][k] as usize]), s);
        }
    }
}

#[cold]
#[inline(never)]
fn deform_mixed(items: &[&Placed; LANES], tri: &[[u32; 3]; LANES], s: Fx8, corners: &mut [Corner; 3]) {
    for k in 0..3 {
        let travel = |l: usize| items[l].shape.mesh.motion.get(tri[l][k] as usize).copied().unwrap_or(V3::ZERO);
        corners[k].p = corners[k].p.madd(V3x8::from_lanes(travel), s);
    }
    if items.iter().any(|i| !i.shape.mesh.normal_motion.is_empty()) {
        for k in 0..3 {
            let ntravel = |l: usize| items[l].shape.mesh.normal_motion.get(tri[l][k] as usize).copied().unwrap_or(V3::ZERO);
            corners[k].n = corners[k].n.madd(V3x8::from_lanes(ntravel), s);
        }
    }
}

#[inline(never)]
fn xf_moving_same(it: &Placed, s: Fx8) -> Xf8 {
    let t = s.to_array();
    let at = [it.at(t[0]), it.at(t[1]), it.at(t[2]), it.at(t[3]), it.at(t[4]), it.at(t[5]), it.at(t[6]), it.at(t[7])];
    Xf8::load([&at[0], &at[1], &at[2], &at[3], &at[4], &at[5], &at[6], &at[7]])
}

#[inline(never)]
fn xf_moving_mixed(items: &[&Placed; LANES], s: Fx8) -> Xf8 {
    let t = s.to_array();
    let at = [
        items[0].at(t[0]),
        items[1].at(t[1]),
        items[2].at(t[2]),
        items[3].at(t[3]),
        items[4].at(t[4]),
        items[5].at(t[5]),
        items[6].at(t[6]),
        items[7].at(t[7]),
    ];
    Xf8::load([&at[0], &at[1], &at[2], &at[3], &at[4], &at[5], &at[6], &at[7]])
}

#[cfg(test)]
mod tests {
    use crate::{shapes, Hit, Placed, Ray, Shape, World};
    use em_base::{hash::Rng, v3, Fx8, V3x8, Xf, V3};
    use std::sync::Arc;

    /// Every lane reports the point its ray hit and normals that belong to
    /// the surface there, for still, moving and deforming objects alike.
    #[test]
    fn contacts_lie_where_rays_hit() {
        let ball = shapes::sphere(1.0, 48);
        let mut swell = ball.clone();
        swell.motion = ball.p.iter().map(|&p| p * 0.5).collect();
        let shapes = [Arc::new(Shape::new(ball)), Arc::new(Shape::new(swell))];
        let at = |i: usize| v3(i as f32 * 4.0 - 6.0, 0.0, 0.0);
        let turn = Xf::rotate(V3::Y, 0.4) * Xf::scale(V3::splat(1.3));
        let items = (0..4)
            .map(|i| {
                let open = Xf::translate(at(i)) * turn;
                let close = if i > 1 { Xf::translate(at(i) + V3::Y) * turn } else { open };
                Placed::new(shapes[i % 2].clone(), open, close)
            })
            .collect();
        let w = World::new(items);
        let mut r = Rng::new(4);
        let mut found = vec![];
        while found.len() < 800 {
            let (o, s) = (v3(r.range(-8.0, 8.0), r.range(-3.0, 3.0), 9.0), r.f());
            let to = at(r.u32() as usize % 4) + v3(r.range(-1.0, 1.0), r.range(-1.0, 1.0), 0.0);
            let d = (to - o).norm();
            let h = w.hit(Ray { o, d, tmin: 0.0, tmax: f32::INFINITY }, s);
            if h.item != Hit::NONE {
                found.push((h, s, o + d * h.t));
            }
        }
        for g in found.chunks_exact(8) {
            let c = w.contact(std::array::from_fn(|l| &g[l].0), Fx8::from_array(std::array::from_fn(|l| g[l].1)));
            for (l, (h, s, p)) in g.iter().enumerate() {
                assert!((c.p.lane(l) - *p).len() < 1e-3);
                let out = (*p - at(h.item as usize) - V3::Y * if h.item > 1 { *s } else { 0.0 }).norm();
                assert!(c.n.lane(l).dot(out) > 0.999 && c.ng.lane(l).dot(out) > 0.99);
                assert!((c.normal(c.no).lane(l) - c.n.lane(l)).len() < 1e-6 && (c.scale.lane(l) - 1.3).abs() < 1e-5);
                // The swelling ball is flatter by the end.
                let r = if h.item % 2 == 1 { 1.0 + 0.5 * s } else { 1.0 };
                assert!([c.curvature(), c.roundness()].iter().all(|k| (k.lane(l) * r - 1.0).abs() < 0.01));
            }
        }
    }

    /// A step along a triangle leads to what a ray meets there.
    #[test]
    fn steps_lead_to_what_is_there() {
        let mut ball = shapes::sphere(1.0, 24);
        ball.motion = ball.p.iter().map(|&p| p * 0.2).collect();
        let turn = Xf::rotate(V3::Y, 0.4) * Xf::rotate(V3::X, 0.3) * Xf::scale(v3(1.3, 0.8, 1.0));
        let w = World::new(vec![Placed::new(Arc::new(Shape::new(ball)), turn, Xf::translate(V3::X * 0.1) * turn)]);
        let hit = |x: f32, y: f32| w.hit(Ray { o: v3(x, y, 9.0), d: -V3::Z, tmin: 0.0, tmax: f32::INFINITY }, 0.5);
        let mut met = 0;
        for i in 0..400 {
            let (x, y) = ((i % 20) as f32 * 0.06 - 0.6, (i / 20) as f32 * 0.05 - 0.5);
            let (from, to) = (hit(x, y), hit(x + 0.01, y - 0.02));
            if from.item == Hit::NONE || to.item == Hit::NONE || from.tri != to.tri {
                continue;
            }
            met += 1;
            let [from, to] = [&from, &to].map(|h| w.contact([h; 8], Fx8::splat(0.5)));
            let step = to.p - from.p;
            let there = from.moved(step);
            let off = |a: V3x8, b: V3x8| (a - b).lane(5).len();
            assert!(off(there.p, to.p) < 1e-5 && off(there.po, to.po) < 1e-4, "{}", off(there.po, to.po));
            assert!(off(there.n, to.n) < 1e-3 && off(there.no, to.no) < 1e-3, "{}", off(there.n, to.n));
            assert!((there.u - to.u).lane(5).abs() < 1e-4 && (there.v - to.v).lane(5).abs() < 1e-4);
        }
        assert!(met > 200, "{met}");
    }

    /// Along the slope of a coordinate the coordinate grows as it says.
    #[test]
    fn slopes_follow_the_surface_coordinates() {
        let sheet = |p: V3| [3.0 * p.x + 0.5 * p.z, -2.0 * p.z];
        let mut m = shapes::plane(4.0, 4.0);
        m.uv = m.p.iter().map(|&p| sheet(p)).collect();
        let w = World::new(vec![Placed::new(Arc::new(Shape::new(m)), Xf::ID, Xf::ID)]);
        let h = w.hit(Ray { o: v3(0.3, 5.0, -0.9), d: -V3::Y, tmin: 0.0, tmax: f32::INFINITY }, 0.0);
        let c = w.contact([&h; 8], Fx8::zero());
        assert!((c.slope(0).lane(3) - v3(3.0, 0.0, 0.5)).len() < 1e-4 && (c.slope(1).lane(3) - v3(0.0, 0.0, -2.0)).len() < 1e-4);
    }

    /// Same-item and mixed-item contact paths agree lane for lane across still,
    /// swaying, turning and deforming items.
    #[test]
    fn same_and_mixed_contacts_match_exactly() {
        let ball = shapes::sphere(1.0, 20);
        let mut swell = ball.clone();
        swell.motion = ball.p.iter().map(|&p| p * 0.25).collect();
        let s_still = Arc::new(Shape::new(ball));
        let s_deform = Arc::new(Shape::new(swell));
        let base = Xf::rotate(V3::Y, 0.3) * Xf::scale(v3(1.2, 0.9, 1.1));
        let items = vec![
            Placed::new(s_still.clone(), Xf::translate(v3(-6.0, 0.0, 0.0)) * base, Xf::translate(v3(-6.0, 0.0, 0.0)) * base),
            Placed::new(s_still.clone(), Xf::translate(v3(-2.0, 0.0, 0.0)) * base, Xf::translate(v3(-2.0, 0.4, 0.0)) * base),
            Placed::new(
                s_still.clone(),
                Xf::translate(v3(2.0, 0.0, 0.0)) * base,
                Xf::translate(v3(2.0, 0.0, 0.0)) * Xf::rotate(V3::Z, 0.8) * base,
            ),
            Placed::new(s_deform, Xf::translate(v3(6.0, 0.0, 0.0)) * base, Xf::translate(v3(6.0, 0.0, 0.0)) * base),
        ];
        let w = World::new(items);
        let mut r = Rng::new(19);
        let mut per_item: [Vec<(Hit, f32)>; 4] = Default::default();
        for item in 0..4 {
            let cx = item as f32 * 4.0 - 6.0;
            while per_item[item].len() < 8 {
                let s = r.f();
                let o = v3(cx + r.range(-0.6, 0.6), r.range(-0.6, 0.6), 5.0);
                let h = w.hit(Ray { o, d: -V3::Z, tmin: 0.0, tmax: f32::INFINITY }, s);
                if h.item == item as u32 {
                    per_item[item].push((h, s));
                }
            }
        }
        let batches: [[&Hit; 8]; 2] = [
            std::array::from_fn(|l| &per_item[l % 4][l / 4].0),
            std::array::from_fn(|l| &per_item[if l % 2 == 0 { 0 } else { 3 }][l / 2].0),
        ];
        let times: [Fx8; 2] = [
            Fx8::from_array(std::array::from_fn(|l| per_item[l % 4][l / 4].1)),
            Fx8::from_array(std::array::from_fn(|l| per_item[if l % 2 == 0 { 0 } else { 3 }][l / 2].1)),
        ];
        for (mixed_h, mixed_s) in batches.into_iter().zip(times) {
            let mixed = w.contact(mixed_h, mixed_s);
            for l in 0..8 {
                let single = w.contact([mixed_h[l]; 8], Fx8::splat(mixed_s.lane(l)));
                for (a, b) in [
                    (mixed.p.lane(l), single.p.lane(l)),
                    (mixed.po.lane(l), single.po.lane(l)),
                    (mixed.n.lane(l), single.n.lane(l)),
                    (mixed.ng.lane(l), single.ng.lane(l)),
                    (mixed.no.lane(l), single.no.lane(l)),
                    (mixed.t.lane(l), single.t.lane(l)),
                ] {
                    assert_eq!(a.x.to_bits(), b.x.to_bits());
                    assert_eq!(a.y.to_bits(), b.y.to_bits());
                    assert_eq!(a.z.to_bits(), b.z.to_bits());
                }
                assert_eq!(mixed.u.lane(l).to_bits(), single.u.lane(l).to_bits());
                assert_eq!(mixed.v.lane(l).to_bits(), single.v.lane(l).to_bits());
                assert_eq!(mixed.scale.lane(l).to_bits(), single.scale.lane(l).to_bits());
            }
        }
    }
}
