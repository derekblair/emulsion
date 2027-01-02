//! Deterministic follicle placement and field evaluation for `fur`.
//!
//! Static coats sample triangles evenly with an R2 low-discrepancy sequence.
//! Coats growing on a moving or re-triangulated `solid` (such as a blinking
//! eyelid) instead cast fixed isotropic lines from the host's bounding sphere
//! so every hair stays rooted to the same patch of skin across frames and
//! across the shutter interval.

use crate::group::Solid;
use em_base::hash::{combine, unit};
use em_base::{par, v3, Xf, V3};
use em_field::{Input, Program};
use em_geo::{Mesh, Ray};
use std::f32::consts::TAU;

/// Most hairs of one coat, about 900 MB of them, so that a slip in a formula cannot
/// use up the memory. A whole zebra in full HD takes 2.8 million of each kind; with a
/// tenth of that, and each hair wider for it, a coat looks like carpet.
pub(crate) const MAX_STRANDS: usize = 3_000_000;

/// Cap on isotropic lattice candidate lines cast for a rooted moving coat.
const MAX_ROOTED_RAYS: usize = 32_000_000;

/// Minimum `|d · n|` accepted on a rooted line; grazing lines slide along the
/// surface when it shifts slightly. Rejecting `|d · n| < 0.5` drops one quarter
/// of outward hits, which the line count makes up for with a 4/3 factor.
const MIN_HIT_COS: f32 = 0.5;

/// R2 low-discrepancy plastic-constant step for even follicle spacing inside triangles.
const R2_U: f32 = 0.754_877_7;
const R2_V: f32 = 0.569_840_3;

/// One follicle anchored on the host surface in coat object space.
#[derive(Copy, Clone)]
pub(crate) struct Follicle {
    pub root: V3,
    pub normal: V3,
    pub seed: f32,
    pub id: u32,
}

/// Deterministic surface triangle collected in coat space.
pub(crate) struct TriInfo {
    a: V3,
    b: V3,
    c: V3,
    na: V3,
    nb: V3,
    nc: V3,
    area: f32,
    tri_hash: u32,
}

#[inline(always)]
pub(crate) fn unit_v3(v: V3) -> V3 {
    v.norm()
}

#[inline(always)]
pub(crate) fn h01(h: u32, k: u32) -> f32 {
    unit(combine(h, k))
}

fn eval_program(p: &Program, fols: &[Follicle], time: f32) -> Vec<Vec<f32>> {
    p.eval(fols.len(), |inp, i| {
        let f = fols[i];
        match inp {
            Input::X | Input::Wx => f.root.x,
            Input::Y | Input::Wy => f.root.y,
            Input::Z | Input::Wz => f.root.z,
            Input::Nx => f.normal.x,
            Input::Ny => f.normal.y,
            Input::Nz => f.normal.z,
            Input::Up => f.normal.y,
            Input::Id => f.seed,
            Input::Time => time,
            _ => 0.0,
        }
    })
}

/// Evaluate a scalar field program at follicles, or fill a constant fallback.
pub(crate) fn eval_scalar(prog: &Option<Program>, fols: &[Follicle], time: f32, default: f32) -> Vec<f32> {
    match prog {
        None => vec![default; fols.len()],
        Some(p) => eval_program(p, fols, time).swap_remove(0),
    }
}

/// Evaluate a 3D vector field program at follicles, or fill a default flow vector.
pub(crate) fn eval_vec3(prog: &Option<Program>, fols: &[Follicle], time: f32, default: V3) -> Vec<V3> {
    match prog {
        None => vec![default; fols.len()],
        Some(p) => {
            let res = eval_program(p, fols, time);
            let (xs, ys, zs) = (&res[0], &res[1], &res[2]);
            (0..fols.len()).map(|i| v3(xs[i], ys[i], zs[i])).collect()
        }
    }
}

/// Collect triangles (when `store` is true) and total surface area of `base` in coat space.
pub(crate) fn collect_surface(base: &Solid, store: bool) -> (Vec<TriInfo>, f32) {
    let mut tris = Vec::new();
    let mut total_area = 0.0f32;
    for (pk, piece) in base.group.pieces.iter().enumerate() {
        if piece.slight || piece.shape.mesh.tri.is_empty() {
            continue;
        }
        let m = &piece.shape.mesh;
        let inv = if store { piece.xf.inverse() } else { Xf::ID };
        let mirrored = store && piece.xf.det() < 0.0;
        for (ti, &[i0, i1, i2]) in m.tri.iter().enumerate() {
            let (a, b, c) = (
                piece.xf.point(m.p[i0 as usize]),
                piece.xf.point(m.p[i1 as usize]),
                piece.xf.point(m.p[i2 as usize]),
            );
            let area = 0.5 * (b - a).cross(c - a).len();
            if area <= 1e-10 {
                continue;
            }
            total_area += area;
            if store {
                let mut n = [i0, i1, i2].map(|i| unit_v3(inv.normal_by_inverse(m.n[i as usize])));
                if mirrored {
                    n = n.map(|v| -v);
                }
                let tri_hash = combine(combine(pk as u32, ti as u32), 0x4f1b_bcd1);
                tris.push(TriInfo { a, b, c, na: n[0], nb: n[1], nc: n[2], area, tri_hash });
            }
        }
    }
    (tris, total_area)
}

/// Place follicles across static triangles using deterministic R2 sampling.
pub(crate) fn sample_static(tris: &[TriInfo], target_density: f32, seed: u32) -> Vec<Follicle> {
    let mut out = Vec::with_capacity(1024);
    let mut accum = 0.0f32;
    let mut id = 0u32;
    for t in tris {
        accum += t.area * target_density;
        let k = accum.floor() as usize;
        accum -= k as f32;
        if k == 0 {
            continue;
        }
        let h0 = combine(seed, t.tri_hash);
        let (u0, v0) = (h01(h0, 1), h01(h0, 2));
        for j in 0..k {
            let jf = j as f32;
            let (mut u, mut v) = ((u0 + jf * R2_U).fract(), (v0 + jf * R2_V).fract());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            let w = 1.0 - u - v;
            let root = t.a * w + t.b * u + t.c * v;
            let normal = unit_v3(t.na * w + t.nb * u + t.nc * v);
            out.push(Follicle { root, normal, seed: h01(h0, j as u32 + 17), id });
            id = id.wrapping_add(1);
        }
    }
    out
}

fn mesh_hit(m: &Mesh, tri: usize, u: f32, v: f32) -> (V3, V3) {
    let [i0, i1, i2] = m.tri[tri].map(|i| i as usize);
    let w = 1.0 - u - v;
    (m.p[i0] * w + m.p[i1] * u + m.p[i2] * v, unit_v3(m.n[i0] * w + m.n[i1] * u + m.n[i2] * v))
}

fn piece_lines(p: &crate::group::Piece, target_density: f32) -> Option<(V3, f32, f32, f32)> {
    if p.slight || p.shape.mesh.tri.is_empty() {
        return None;
    }
    let b = p.shape.bounds();
    let (mid, far) = (b.center(), 0.5 * b.size().len());
    let apart = 4f32.powf((2.0 * far.max(1e-6)).log(4.0).ceil());
    let apart_w = apart * p.xf.mean_scale();
    let cell_area = (16.0 / 3.0) * apart_w * apart_w;
    (cell_area > 1e-8).then_some((mid, far, apart, (cell_area * target_density).max(1.0)))
}

/// Place follicles on a changing or re-triangulated shape by casting fixed
/// world-lattice lines independent of `shape.bounds()`. Outward non-grazing
/// hits (`d · n < -0.5`) yield uniform area density `target_density` sorted by
/// ascending `id`. Also returns any extra LOD factor if capped.
pub(crate) fn sample_rooted(base: &Solid, target_density: f32, seed: u32) -> (Vec<Follicle>, f32) {
    let raw_total: f32 = base.group.pieces.iter().filter_map(|p| piece_lines(p, target_density)).map(|x| x.3).sum();
    if raw_total <= 0.0 {
        return (vec![], 1.0);
    }
    let (scale, extra_lod) = if raw_total > MAX_ROOTED_RAYS as f32 {
        let s = MAX_ROOTED_RAYS as f32 / raw_total;
        (s, 1.0 / s.sqrt())
    } else {
        (1.0, 1.0)
    };

    let mut out = Vec::new();
    let (mut pk, mut base_id) = (0u32, 0u32);
    for p in &base.group.pieces {
        let Some((mid, far, apart, raw_lines)) = piece_lines(p, target_density) else { continue };
        let (inv, mirrored) = (p.xf.inverse(), p.xf.det() < 0.0);
        let n_lines = ((raw_lines * scale).round() as usize).max(1);
        let piece_seed = combine(seed, pk ^ 0x517c_c1b7);
        pk += 1;
        let (far2, inv_apart) = (far * far, 1.0 / apart);
        const BATCH: usize = 2048;
        let parts: Vec<Vec<Follicle>> = par::map(n_lines.div_ceil(BATCH), |b| {
            let mut local = Vec::new();
            let end = ((b + 1) * BATCH).min(n_lines);
            for i in b * BATCH..end {
                let lh = combine(piece_seed, i as u32);
                let u: [f32; 4] = std::array::from_fn(|k| h01(lh, k as u32));
                let y = 2.0 * u[0] - 1.0;
                let (sa, ca) = (TAU * u[1]).sin_cos();
                let flat = (1.0 - y * y).max(0.0).sqrt();
                let d = v3(flat * ca, y, flat * sa);
                let (side, up) = d.basis();
                let px = u[2] - mid.dot(side) * inv_apart;
                let pz = u[3] - mid.dot(up) * inv_apart;
                let (x, z) = ((px - px.round()) * apart, (pz - pz.round()) * apart);
                if x * x + z * z >= far2 {
                    continue;
                }
                let mut ray = Ray { o: mid + side * x + up * z - d * (1.01 * far), d, tmin: 0.0, tmax: 2.02 * far };
                let (limit, step) = (ray.tmax, 1e-4 * ray.tmax);
                let mut entry = 0u32;
                while let (Some((bu, bv, tri)), _) = p.shape.hit(&mut ray, 0.0) {
                    let (p_obj, n_obj) = mesh_hit(&p.shape.mesh, tri as usize, bu, bv);
                    if ray.d.dot(n_obj) < -MIN_HIT_COS {
                        let root = p.xf.point(p_obj);
                        let mut normal = unit_v3(inv.normal_by_inverse(n_obj));
                        if mirrored {
                            normal = -normal;
                        }
                        let id = base_id.wrapping_add(i as u32).wrapping_mul(4).wrapping_add(entry.min(3));
                        local.push(Follicle { root, normal, seed: h01(lh, 7 + entry), id });
                        entry = entry.saturating_add(1);
                    }
                    (ray.tmin, ray.tmax) = (ray.tmax + step, limit);
                }
            }
            local
        });
        for part in parts {
            out.extend(part);
        }
        base_id = base_id.wrapping_add(n_lines as u32);
    }
    (out, extra_lod)
}
