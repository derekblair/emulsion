//! Compact hair and fur strands traced directly as tapered round capsules.
//!
//! Storing hairs as triangle tubes would spend twenty-four triangles on every
//! strand and overflow memory on a full animal coat. Packing eight tapered
//! segments into one AVX2 structure lets hundreds of thousands of curved hairs
//! live in a few dozen megabytes and trace through the same 8-wide BVH as
//! triangle meshes, with exact cylindrical normals and root-to-tip coordinates.

use crate::bvh::{Bvh8, Ray, Rays};
use em_base::hash;
use em_base::simd::fetch;
use em_base::{par, v3, Aabb, Fx8, Mx8, LANES, V3, V3x8};

/// Unused lane in a packed segment packet.
const VACANT: u32 = u32::MAX;

/// Largest root shift (cm) accepted when matching strands across a shutter
/// interval; guards against a grazing ray slipping onto a far wall behind an
/// eyelid edge.
const MAX_SHUTTER_JUMP: f32 = 0.8;

/// Per-strand attributes shared by every segment along the hair.
#[derive(Copy, Clone, Debug)]
pub struct StrandMeta {
    /// Follicle position on the host surface in coat object space, so coat
    /// markings stay anchored to the skin rather than shearing along tips.
    pub root: V3,
    /// Deterministic per-hair random value in [0, 1).
    pub seed: f32,
    /// 0 for crimped underwool, 1 for longer glossy guard hairs.
    pub guard: f32,
    /// Stable sorted follicle identifier so strands match across frames on a
    /// moving surface even when a few appear or vanish at a closing edge.
    pub id: u32,
}

/// A coat of curved hairs represented as polylines with per-vertex radius.
#[derive(Clone, Debug, Default)]
pub struct Strands {
    /// `[x, y, z, radius]` for every control vertex along every strand, in cm.
    pub p: Vec<[f32; 4]>,
    /// Optional shutter-interval displacement per vertex (empty when still).
    pub motion: Vec<V3>,
    /// Vertex index where each strand begins; length is `meta.len() + 1`.
    pub starts: Vec<u32>,
    /// One entry per strand, ordered by ascending `id`.
    pub meta: Vec<StrandMeta>,
}

impl Strands {
    pub fn is_empty(&self) -> bool {
        self.meta.is_empty() || self.p.len() < 2
    }

    pub fn segment_count(&self) -> usize {
        self.p.len().saturating_sub(self.meta.len())
    }

    /// World-space bounding box of all strands, including radius and shutter motion.
    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        for (i, &[x, y, z, r]) in self.p.iter().enumerate() {
            let (c, e) = (v3(x, y, z), V3::splat(r.max(0.0)));
            b = b.union(&Aabb::new(c - e, c + e));
            if let Some(&m) = self.motion.get(i) {
                b = b.union(&Aabb::new(c + m - e, c + m + e));
            }
        }
        b
    }

    /// Deterministic hash over strand geometry and attributes.
    pub fn key(&self) -> u64 {
        let mut k = hash::combine64(self.p.len() as u64, self.meta.len() as u64);
        let step = (self.p.len() / 512).max(1);
        let mut i = 0;
        while i < self.p.len() {
            let p = self.p[i];
            k = hash::combine64(k, (p[0].to_bits() as u64) | ((p[1].to_bits() as u64) << 32));
            k = hash::combine64(k, (p[2].to_bits() as u64) | ((p[3].to_bits() as u64) << 32));
            if let Some(&m) = self.motion.get(i) {
                k = hash::combine64(k, (m.x.to_bits() as u64) | ((m.y.to_bits() as u64) << 32));
                k = hash::combine64(k, m.z.to_bits() as u64);
            }
            i += step;
        }
        k
    }

    /// Shutter-interval displacement from `self` toward `end`, matching hairs
    /// by ascending `StrandMeta::id` so strands moving on a deforming surface
    /// stay rooted even if a handful enter or leave at a moving rim.
    pub fn towards(&self, end: &Strands) -> Option<Strands> {
        if !self.motion.is_empty() || self.is_empty() || end.is_empty() {
            return None;
        }
        let max_jump2 = MAX_SHUTTER_JUMP * MAX_SHUTTER_JUMP;
        let mut motion = vec![V3::ZERO; self.p.len()];
        let mut moved = false;
        let mut ib = 0usize;
        for ia in 0..self.meta.len() {
            let id = self.meta[ia].id;
            while ib < end.meta.len() && end.meta[ib].id < id {
                ib += 1;
            }
            if ib >= end.meta.len() || end.meta[ib].id != id {
                continue;
            }
            if (end.meta[ib].root - self.meta[ia].root).len2() > max_jump2 {
                continue;
            }
            let (a0, a1) = (self.starts[ia] as usize, self.starts[ia + 1] as usize);
            let (b0, b1) = (end.starts[ib] as usize, end.starts[ib + 1] as usize);
            if a1 - a0 != b1 - b0 {
                continue;
            }
            for k in 0..(a1 - a0) {
                let (p, q) = (self.p[a0 + k], end.p[b0 + k]);
                let d = v3(q[0] - p[0], q[1] - p[1], q[2] - p[2]);
                if d.len2() > 1e-12 {
                    motion[a0 + k] = d;
                    moved = true;
                }
            }
        }
        moved.then(|| Strands { motion, ..self.clone() })
    }
}

/// Eight tapered hair segments packed for simultaneous ray testing.
#[derive(Clone)]
#[repr(C, align(64))]
struct Seg8 {
    p0: V3x8,
    dp: V3x8,
    r0: Fx8,
    dr: Fx8,
    /// Packed `(strand_idx: 24) | (seg_idx: 4 << 24) | ((n_segs - 1): 4 << 28)`,
    /// or `VACANT` for unused lanes.
    id: [u32; 8],
}

/// Shutter-interval change of `(p0, dp)` for eight segments.
type Seg8Motion = [V3x8; 2];

/// Ray basis for projecting 3D segments onto the plane perpendicular to a ray.
#[derive(Copy, Clone)]
struct RayFrame {
    o: V3x8,
    dn: V3x8,
    ux: V3x8,
    uy: V3x8,
    inv_dlen: Fx8,
}

impl RayFrame {
    #[inline(always)]
    fn new(r: &Ray) -> RayFrame {
        let inv = 1.0 / r.d.len().max(1e-20);
        let dn = r.d * inv;
        let (ux, uy) = dn.basis();
        RayFrame { o: V3x8::splat(r.o), dn: V3x8::splat(dn), ux: V3x8::splat(ux), uy: V3x8::splat(uy), inv_dlen: Fx8::splat(inv) }
    }
}

/// Decoded surface geometry at a single hair segment hit, in coat object space.
#[derive(Copy, Clone)]
pub(crate) struct StrandHit {
    pub p_hit: V3,
    pub root: V3,
    pub n: V3,
    pub tangent: V3,
    pub u_hair: f32,
    pub guard: f32,
    pub seed: f32,
    pub radius: f32,
}

/// Packed AVX2 segment packets for a `Strands` coat (its `Bvh8` and `Parts`
/// live directly on `Index` alongside triangle meshes).
#[derive(Clone)]
pub(crate) struct StrandIndex {
    segs: Vec<Seg8>,
    moves: Vec<Seg8Motion>,
}

#[derive(Copy, Clone)]
struct RawSeg {
    v0: u32,
    packed_id: u32,
}

fn seg_bounds(strands: &Strands, v0: u32) -> Aabb {
    let i = v0 as usize;
    let (a, b) = (strands.p[i], strands.p[i + 1]);
    let (pa, pb) = (v3(a[0], a[1], a[2]), v3(b[0], b[1], b[2]));
    let (ra, rb) = (V3::splat(a[3].max(0.0)), V3::splat(b[3].max(0.0)));
    let (mut lo, mut hi) = ((pa - ra).min(pb - rb), (pa + ra).max(pb + rb));
    if !strands.motion.is_empty() {
        let (qa, qb) = (pa + strands.motion[i], pb + strands.motion[i + 1]);
        lo = lo.min((qa - ra).min(qb - rb));
        hi = hi.max((qa + ra).max(qb + rb));
    }
    Aabb::new(lo, hi)
}

#[inline(always)]
pub(crate) fn v3_pack(arr: &[V3; 8]) -> V3x8 {
    V3x8::from_lanes(|l| arr[l])
}

fn pack_packet(strands: &Strands, raw: &[RawSeg], ids: &[u32; 8], has_motion: bool) -> (Seg8, Option<Seg8Motion>) {
    let (mut p0, mut dp) = ([V3::ZERO; 8], [V3::ZERO; 8]);
    let (mut mp0, mut mdp) = ([V3::ZERO; 8], [V3::ZERO; 8]);
    let (mut r0, mut dr) = ([0.0f32; 8], [0.0f32; 8]);
    let mut id = [VACANT; 8];
    for l in 0..8 {
        let k = ids[l];
        if k != VACANT {
            let rs = raw[k as usize];
            let v0 = rs.v0 as usize;
            let (a, b) = (strands.p[v0], strands.p[v0 + 1]);
            (p0[l], dp[l]) = (v3(a[0], a[1], a[2]), v3(b[0] - a[0], b[1] - a[1], b[2] - a[2]));
            r0[l] = a[3].max(0.0);
            dr[l] = b[3].max(0.0) - r0[l];
            if has_motion {
                let m0 = strands.motion[v0];
                (mp0[l], mdp[l]) = (m0, strands.motion[v0 + 1] - m0);
            }
            id[l] = rs.packed_id;
        }
    }
    let seg = Seg8 { p0: v3_pack(&p0), dp: v3_pack(&dp), r0: Fx8::from_array(r0), dr: Fx8::from_array(dr), id };
    (seg, has_motion.then(|| [v3_pack(&mp0), v3_pack(&mdp)]))
}

impl StrandIndex {
    pub(crate) fn new(strands: &Strands) -> (StrandIndex, Bvh8) {
        let mut raw = Vec::with_capacity(strands.segment_count());
        let mut boxes = Vec::with_capacity(strands.segment_count());
        for (si, w) in strands.starts.windows(2).enumerate() {
            let (s0, s1) = (w[0], w[1]);
            if s1 <= s0 + 1 || si > 0x00ff_ffff {
                continue;
            }
            let n_segs = (s1 - s0 - 1).min(16);
            let n_bits = (n_segs - 1) << 28;
            for seg in 0..n_segs {
                let v0 = s0 + seg;
                raw.push(RawSeg { v0, packed_id: (si as u32) | (seg << 24) | n_bits });
                boxes.push(seg_bounds(strands, v0));
            }
        }
        let mut packets: Vec<[u32; 8]> = Vec::with_capacity(raw.len() / 6 + 1);
        let bvh = Bvh8::build(&boxes, 8, |some| {
            let mut it = some.iter().copied();
            packets.push(std::array::from_fn(|_| it.next().unwrap_or(VACANT)));
            packets.len() as u32 - 1
        });
        let has_motion = !strands.motion.is_empty();
        const BATCH: usize = 4096;
        let blank = Seg8 { p0: V3x8::zero(), dp: V3x8::zero(), r0: Fx8::zero(), dr: Fx8::zero(), id: [VACANT; 8] };
        let mut segs = vec![blank; packets.len()];
        par::chunks_mut(&mut segs, BATCH, |c, slice| {
            for (j, dst) in slice.iter_mut().enumerate() {
                *dst = pack_packet(strands, &raw, &packets[c * BATCH + j], false).0;
            }
        });
        let moves = if has_motion {
            let mut m = vec![[V3x8::zero(); 2]; packets.len()];
            par::chunks_mut(&mut m, BATCH, |c, slice| {
                for (j, dst) in slice.iter_mut().enumerate() {
                    *dst = pack_packet(strands, &raw, &packets[c * BATCH + j], true).1.unwrap();
                }
            });
            m
        } else {
            vec![]
        };
        (StrandIndex { segs, moves }, bvh)
    }

    #[inline(always)]
    fn test(&self, k: u32, r: &Ray, f: &RayFrame, s: Fx8) -> (Mx8, Fx8, Fx8) {
        let seg = &self.segs[k as usize];
        if self.moves.is_empty() {
            test_capsule8(seg.p0, seg.dp, seg.r0, seg.dr, r, f)
        } else {
            let mv = &self.moves[k as usize];
            test_capsule8(seg.p0.madd(mv[0], s), seg.dp.madd(mv[1], s), seg.r0, seg.dr, r, f)
        }
    }

    #[inline(always)]
    fn seg_frame(&self, pkt: usize, lane: usize, s: f32) -> (V3, V3, V3, V3, V3) {
        let seg = &self.segs[pkt];
        let (mut p0, mut dp) = (seg.p0.lane(lane), seg.dp.lane(lane));
        if !self.moves.is_empty() {
            let mv = &self.moves[pkt];
            p0 += mv[0].lane(lane) * s;
            dp += mv[1].lane(lane) * s;
        }
        let t_hat = dp.norm();
        let (b1, b2) = t_hat.basis();
        (p0, dp, t_hat, b1, b2)
    }

    #[inline(always)]
    fn hit_phi(&self, k: u32, lane: usize, r: &Ray, t: f32, w: f32, s: f32) -> f32 {
        let (p0, dp, t_hat, b1, b2) = self.seg_frame(k as usize, lane, s);
        let radial = (r.o + r.d * t) - (p0 + dp * w);
        let perp = radial - t_hat * radial.dot(t_hat);
        perp.dot(b2).atan2(perp.dot(b1))
    }

    /// Closest strand hit in object space at shutter time `s`.
    #[inline]
    pub(crate) fn hit(&self, bvh: &Bvh8, ray: &mut Ray, s: f32) -> (Option<(f32, f32, u32)>, u32) {
        let (frame, s8) = (RayFrame::new(ray), Fx8::splat(s));
        let mut best: Option<(f32, f32, u32)> = None;
        let steps = bvh.walk(ray, |k| fetch(&self.segs[k as usize]), |k, r| {
            let (m, t, w) = self.test(k, r, &frame, s8);
            let mut bits = m.bits();
            if bits != 0 {
                let (t_arr, w_arr) = (t.to_array(), w.to_array());
                while bits != 0 {
                    let i = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    if t_arr[i] < r.tmax {
                        r.tmax = t_arr[i];
                        let phi = self.hit_phi(k, i, r, t_arr[i], w_arr[i], s);
                        best = Some((w_arr[i], phi, (k << 3) | i as u32));
                    }
                }
            }
        });
        (best, steps)
    }

    /// Closest hits for an 8-ray bundle through the shared packet BVH.
    pub(crate) fn hit_together(
        &self,
        bvh: &Bvh8,
        rays: &mut Rays,
        waist: f32,
        s: &[f32; LANES],
        mut found: impl FnMut(usize, f32, f32, u32),
    ) -> (u32, bool) {
        let mut each = rays.each();
        let frames: [RayFrame; LANES] = std::array::from_fn(|l| RayFrame::new(&each[l]));
        let mut any_hit = false;
        let mut one = |l: usize, k: u32, r: &mut Ray| -> bool {
            let (m, t, w) = self.test(k, r, &frames[l], Fx8::splat(s[l]));
            let mut bits = m.bits();
            if bits == 0 {
                return false;
            }
            let (t_arr, w_arr) = (t.to_array(), w.to_array());
            let mut shorter = false;
            while bits != 0 {
                let i = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                if t_arr[i] < r.tmax {
                    r.tmax = t_arr[i];
                    let phi = self.hit_phi(k, i, r, t_arr[i], w_arr[i], s[l]);
                    found(l, w_arr[i], phi, (k << 3) | i as u32);
                    shorter = true;
                }
            }
            shorter
        };
        let together = bvh.walk_bundle(rays, waist, |k| fetch(&self.segs[k as usize]), |k, lanes, rays| {
            let mut shorter = false;
            for l in lanes.each() {
                shorter |= one(l, k, &mut each[l]);
            }
            if shorter {
                any_hit = true;
                rays.tmax = Fx8::from_array(std::array::from_fn(|l| each[l].tmax));
            }
            shorter
        });
        let steps = together.map(|(st, _)| st).unwrap_or_else(|| {
            let (mut st, mut shorter) = (0, false);
            for l in rays.lanes().each() {
                st += bvh.walk(&mut each[l], |k| fetch(&self.segs[k as usize]), |k, r| {
                    shorter |= one(l, k, r);
                });
            }
            if shorter {
                any_hit = true;
                rays.tmax = Fx8::from_array(std::array::from_fn(|l| each[l].tmax));
            }
            st
        });
        (steps, any_hit)
    }

    #[inline]
    pub(crate) fn blocked(&self, bvh: &Bvh8, ray: &Ray, s: f32) -> bool {
        let (frame, s8) = (RayFrame::new(ray), Fx8::splat(s));
        bvh.any(ray, |k| fetch(&self.segs[k as usize]), |k| self.test(k, ray, &frame, s8).0.any())
    }

    #[inline]
    pub(crate) fn meets_packet(&self, k: u32, ray: &Ray, s: f32) -> bool {
        self.test(k, ray, &RayFrame::new(ray), Fx8::splat(s)).0.any()
    }

    /// Reconstruct exact object-space hit position, outward cylinder normal,
    /// tangent, root position and along-hair coordinates from a `Hit`.
    #[inline]
    pub(crate) fn sample_hit(&self, strands: &Strands, tri: u32, w: f32, phi: f32, s: f32) -> StrandHit {
        let (pkt, lane) = ((tri >> 3) as usize, (tri & 7) as usize);
        let (p0, dp, tangent, b1, b2) = self.seg_frame(pkt, lane, s);
        let seg = &self.segs[pkt];
        let radius = (seg.r0.lane(lane) + seg.dr.lane(lane) * w).max(1e-6);
        let id = seg.id[lane];
        let meta = strands.meta[(id & 0x00ff_ffff) as usize];
        let seg_idx = ((id >> 24) & 0xf) as f32;
        let n_segs = (((id >> 28) & 0xf) + 1) as f32;
        let (sp, cp) = phi.sin_cos();
        let n = (b1 * cp + b2 * sp).norm();
        let p_hit = (p0 + dp * w) + n * radius;
        let u_hair = ((seg_idx + w) / n_segs).clamp(0.0, 1.0);
        StrandHit { p_hit, root: meta.root, n, tangent, u_hair, guard: meta.guard, seed: meta.seed, radius }
    }
}

/// Intersect eight tapered round capsules against a ray in ray-perpendicular space.
#[inline(always)]
fn test_capsule8(p0: V3x8, dp: V3x8, r0: Fx8, dr: Fx8, r: &Ray, f: &RayFrame) -> (Mx8, Fx8, Fx8) {
    let a = p0 - f.o;
    let (ax, ay, az) = (a.dot(f.ux), a.dot(f.uy), a.dot(f.dn));
    let (dx, dy, dz) = (dp.dot(f.ux), dp.dot(f.uy), dp.dot(f.dn));
    let w = (-(ax * dx + ay * dy) / (dx * dx + dy * dy).max(Fx8::splat(1e-20))).clamp(0.0, 1.0);
    let (qx, qy) = (dx.mul_add(w, ax), dy.mul_add(w, ay));
    let dist2 = qx * qx + qy * qy;
    let rad = dr.mul_add(w, r0);
    let r2 = rad * rad;
    let inside = dist2.le(r2) & r2.gt(Fx8::zero());
    // Swept-sphere offset guarantees |P_hit - P_axis| == rad and seals joints.
    let t = (dz.mul_add(w, az) - (r2 - dist2).max(Fx8::zero()).sqrt()) * f.inv_dlen;
    let hit = inside & Fx8::splat(r.tmin).lt(t) & t.lt(Fx8::splat(r.tmax));
    (hit, t, w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Placed, Shape, World};
    use em_base::Xf;
    use std::sync::Arc;

    #[test]
    fn strand_capsule_hits_and_returns_cylindrical_contact() {
        let strands = Strands {
            p: vec![[0.0, 0.0, 0.0, 0.1], [0.0, 1.0, 0.0, 0.05], [0.0, 2.0, 0.0, 0.02]],
            motion: vec![],
            starts: vec![0, 3],
            meta: vec![StrandMeta { root: V3::ZERO, seed: 0.42, guard: 1.0, id: 7 }],
        };
        let shape = Arc::new(Shape::from_strands(strands.clone()));
        let world = World::new(vec![Placed::new(shape, Xf::ID, Xf::ID)]);
        let r = Ray { o: v3(0.0, 0.5, 2.0), d: -V3::Z, tmin: 0.0, tmax: f32::INFINITY };
        let h = world.hit(r, 0.0);
        assert_ne!(h.item, crate::Hit::NONE);
        assert!((h.t - 1.925).abs() < 1e-3, "t={}", h.t);
        let c = world.contact([&h; LANES], Fx8::zero());
        assert!((c.u.lane(0) - 0.25).abs() < 1e-3);
        assert!((c.v.lane(0) - 1.0).abs() < 1e-5);
        assert!((c.t.lane(0) - V3::Y).len() < 1e-3);
        assert!((c.n.lane(0) - V3::Z).len() < 1e-3);
        assert!((c.hair_r().lane(0) - 0.075).abs() < 1e-3);
        let miss = world.hit(Ray { o: v3(0.2, 0.5, 2.0), d: -V3::Z, tmin: 0.0, tmax: f32::INFINITY }, 0.0);
        assert_eq!(miss.item, crate::Hit::NONE);
        // Matching by id works even when another strand appears at shutter close.
        let end = Strands {
            p: vec![[0.0, 0.0, 0.0, 0.1], [0.0, 0.5, 0.0, 0.05], [0.1, 0.0, 0.0, 0.1], [0.1, 1.0, 0.0, 0.05], [0.1, 2.0, 0.0, 0.02]],
            motion: vec![],
            starts: vec![0, 2, 5],
            meta: vec![
                StrandMeta { root: V3::ZERO, seed: 0.1, guard: 0.0, id: 2 },
                StrandMeta { root: v3(0.1, 0.0, 0.0), seed: 0.42, guard: 1.0, id: 7 },
            ],
        };
        let moved = strands.towards(&end).expect("matched strand should move");
        assert!((moved.motion[0] - v3(0.1, 0.0, 0.0)).len() < 1e-5);
    }
}
