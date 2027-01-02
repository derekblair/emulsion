//! Coat geometry generator for `fur`: flow field evaluation (lie, whorls,
//! partings), hierarchical clumping, distinct crimped underwool and longer
//! guard hairs, and camera-distance LOD.

use crate::fur_root::{collect_surface, eval_scalar, eval_vec3, h01, sample_rooted, sample_static, unit_v3, Follicle, MAX_STRANDS};
use crate::group::Solid;
use em_base::hash::combine;
use em_base::{par, v3, V3};
use em_field::Program;
use em_geo::{StrandMeta, Strands};
use std::f32::consts::TAU;

/// Indices of the seven scalar fields in `Spec::fields`.
pub(crate) const F_WHERE: usize = 0;
pub(crate) const F_DENS: usize = 1;
pub(crate) const F_LEN: usize = 2;
pub(crate) const F_THICK: usize = 3;
pub(crate) const F_LIFT: usize = 4;
pub(crate) const F_CURL: usize = 5;
pub(crate) const F_CLUMP: usize = 6;

/// Hairs thinner than two thirds of a pixel are drawn as fewer and wider ones, up to
/// so many times as wide: nobody sees the difference, and an animal far off is light.
const COARSEST: f32 = 16.0;
/// A coat cut down to `MAX_STRANDS` has hairs at most so much wider (one over this).
const THINNED: f32 = 1.0 / 3.0;

/// Vortex centre influencing hair flow around a crown, cheek, or cowlick.
#[derive(Copy, Clone)]
pub(crate) struct Whorl {
    pub center: V3,
    pub spin: f32,
    pub radius: f32,
}

/// Parting line pushing hair smoothly away to both sides.
#[derive(Copy, Clone)]
pub(crate) struct Parting {
    pub center: V3,
    pub normal: V3,
    pub width: f32,
}

/// Compiled formula fields and scalar controls for growing one coat.
pub(crate) struct Spec {
    pub fields: [Option<Program>; 7],
    pub lie_f: Option<Program>,
    pub count: Option<usize>,
    pub guard: f32,
    pub whorl: Option<Whorl>,
    pub parting: Option<Parting>,
    pub time: f32,
    pub seed: u32,
    pub leeway: f32,
    pub rooted: bool,
}

#[derive(Copy, Clone)]
struct Guide {
    root: V3,
    flow: V3,
    normal: V3,
    tilt: V3,
    len: f32,
}

#[inline]
fn pack_cell(c: [i32; 3]) -> u32 {
    ((c[0] & 0x3ff) as u32) | (((c[1] & 0x3ff) as u32) << 10) | (((c[2] & 0x3ff) as u32) << 20)
}

#[inline]
fn cell_of(p: V3, cell: f32) -> [i32; 3] {
    [p.x, p.y, p.z].map(|c| (c / cell).floor() as i32)
}

fn push_pt(p: &mut Vec<[f32; 4]>, pos: V3, r: f32) {
    p.push([pos.x, pos.y, pos.z, r]);
}

fn proj_tan(v: V3, n: V3) -> V3 {
    v - n * v.dot(n)
}

fn gauss_fall(d: f32, r: f32) -> f32 {
    let t = d / r.max(0.05);
    (-(t * t)).exp()
}

fn grav_of(len: f32) -> f32 {
    ((len - 3.2) / 5.5).clamp(0.0, 1.4)
}

/// Smooth low-frequency 3D organic sway so no coat looks combed by a ruler.
fn organic_sway(p: V3) -> V3 {
    v3(
        (p.y * 1.15 + p.z * 0.85).sin() * 0.6 + (p.x * 2.1 - p.z * 1.7).cos() * 0.4,
        (p.z * 1.05 - p.x * 0.90).sin() * 0.6 + (p.y * 1.9 + p.x * 1.4).cos() * 0.4,
        (p.x * 1.10 + p.y * 0.95).sin() * 0.6 + (p.z * 2.0 - p.y * 1.5).cos() * 0.4,
    )
}

fn slice_stats(xs: &[f32], clamp01: bool) -> (f32, f32) {
    let (mut sum, mut hi) = (0.0f32, 0.0f32);
    for &x in xs {
        let v = if clamp01 { x.clamp(0.0, 1.0) } else { x };
        sum += v;
        if v > hi {
            hi = v;
        }
    }
    (sum / xs.len().max(1) as f32, hi)
}

/// Select follicles across `base` with distance LOD and `MAX_STRANDS` thinning.
fn select_follicles(base: &Solid, spec: &Spec) -> (Vec<Follicle>, f32) {
    let (tris, total_area) = collect_surface(base, !spec.rooted);
    if total_area <= 1e-8 || (!spec.rooted && tris.is_empty()) {
        return (vec![], 1.0);
    }
    let probe_density = (1024.0 / total_area).max(0.01);
    let probes = if spec.rooted {
        sample_rooted(base, probe_density, spec.seed ^ 0x71a3).0
    } else {
        sample_static(&tris, probe_density, spec.seed ^ 0x71a3)
    };
    let (_, raw_max_dens) = slice_stats(&eval_scalar(&spec.fields[F_DENS], &probes, spec.time, 900.0), false);
    let (mean_thick, _) = slice_stats(&eval_scalar(&spec.fields[F_THICK], &probes, spec.time, 0.006), false);
    let (mean_keep, _) = slice_stats(&eval_scalar(&spec.fields[F_WHERE], &probes, spec.time, 1.0), true);
    let mean_thick = mean_thick.clamp(0.001, 0.08);
    let raw_max_dens = raw_max_dens.max(1.0);
    let max_dens = if spec.rooted && spec.fields[F_DENS].is_some() {
        2.0f32.powf((raw_max_dens.max(1e-4).log2() * 4.0).ceil() / 4.0)
    } else {
        raw_max_dens
    };
    let mean_keep = mean_keep.max(0.05);

    let lod_scale = if spec.leeway > 0.0 { ((spec.leeway * 0.65) / mean_thick).clamp(1.0, COARSEST) } else { 1.0 };
    let desired_density = match spec.count {
        Some(n) => (n as f32 / (total_area * mean_keep)).max(0.1),
        None => max_dens / lod_scale,
    };
    let expected_kept = desired_density * total_area * mean_keep;
    let cap_scale = if expected_kept > MAX_STRANDS as f32 { (MAX_STRANDS as f32 * 0.92) / expected_kept } else { 1.0 };
    let sample_density = desired_density * cap_scale;
    // Half as many hairs hide the skin as well if they are twice as wide.
    let mut radius_lod = lod_scale / cap_scale.max(THINNED);

    let candidates = if spec.rooted {
        let (fols, extra) = sample_rooted(base, sample_density, spec.seed);
        radius_lod *= extra;
        fols
    } else {
        sample_static(&tris, sample_density, spec.seed)
    };
    let where_vals = eval_scalar(&spec.fields[F_WHERE], &candidates, spec.time, 1.0);
    let dens_vals = if spec.fields[F_DENS].is_some() && spec.count.is_none() {
        eval_scalar(&spec.fields[F_DENS], &candidates, spec.time, max_dens)
    } else {
        vec![max_dens; candidates.len()]
    };
    let mut fols = Vec::with_capacity(candidates.len().min(MAX_STRANDS));
    for i in 0..candidates.len() {
        let f = candidates[i];
        let prob = where_vals[i].clamp(0.0, 1.0) * (dens_vals[i] / max_dens).clamp(0.0, 1.0);
        if prob > 0.0 && h01(spec.seed ^ 0x9e37_79b9, f.id) < prob {
            fols.push(f);
        }
    }
    if fols.len() > MAX_STRANDS {
        let keep_prob = MAX_STRANDS as f32 / fols.len() as f32;
        radius_lod /= keep_prob.sqrt();
        fols.retain(|f| h01(spec.seed ^ 0x517c_c1b7, f.id) < keep_prob);
    }
    (fols, radius_lod)
}

/// Grow the complete `Strands` geometry over `base` according to `spec`.
pub(crate) fn grow_coat(base: &Solid, spec: &Spec) -> Strands {
    let (fols, radius_lod) = select_follicles(base, spec);
    if fols.is_empty() {
        return Strands::default();
    }
    let defaults = [1.2f32, 0.006, 0.32, 0.24, 0.50];
    let mut attrs = Vec::with_capacity(5);
    for (k, &def) in defaults.iter().enumerate() {
        attrs.push(eval_scalar(&spec.fields[F_LEN + k], &fols, spec.time, def));
    }
    let lies = eval_vec3(&spec.lie_f, &fols, spec.time, v3(0.0, -1.0, 0.0));
    let flows = build_flows(&fols, &lies, spec);
    drop(lies);

    let mean_len = slice_stats(&attrs[0], false).0.clamp(0.15, 8.0);
    let raw_cell = (mean_len * 0.19).clamp(0.11, 0.55);
    let clump_cell = if spec.rooted { (raw_cell * 20.0).round().max(2.0) * 0.05 } else { raw_cell };
    let (guides, grid) = build_guides(&fols, &flows, &attrs[0], spec.seed, clump_cell);

    // Each hair by itself, so many at once: a coat may have millions.
    const BATCH: usize = 4096;
    let parts = par::map(fols.len().div_ceil(BATCH), |b| {
        let some = b * BATCH..((b + 1) * BATCH).min(fols.len());
        let (mut p, mut ends, mut meta) = (Vec::with_capacity(some.len() * 4), Vec::with_capacity(some.len()), Vec::with_capacity(some.len()));
        for i in some {
            let f = fols[i];
            let a = [attrs[0][i], attrs[1][i], attrs[2][i], attrs[3][i], attrs[4][i]];
            let is_guard = grow_strand(f, flows[i], a, spec, radius_lod, clump_cell, &guides, &grid, &mut p);
            ends.push(p.len() as u32);
            meta.push(StrandMeta { root: f.root, seed: f.seed, guard: if is_guard { 1.0 } else { 0.0 }, id: f.id });
        }
        (p, ends, meta)
    });
    let mut p = Vec::with_capacity(parts.iter().map(|x| x.0.len()).sum());
    let mut starts = Vec::with_capacity(fols.len() + 1);
    let mut meta = Vec::with_capacity(fols.len());
    starts.push(0);
    for (points, ends, metas) in parts {
        let before = p.len() as u32;
        p.extend(points);
        starts.extend(ends.into_iter().map(|e| before + e));
        meta.extend(metas);
    }
    Strands { p, motion: vec![], starts, meta }
}

/// Build the spatial-hashed clump guide table sorted by packed cell key.
fn build_guides(fols: &[Follicle], flows: &[V3], lengths: &[f32], seed: u32, cell: f32) -> (Vec<Guide>, Vec<(u32, u32)>) {
    let guide_mod: u32 = if fols.len() < 400 { 12 } else if fols.len() > 576_000 { 64 } else { 36 };
    let mut guides = Vec::with_capacity(fols.len() / guide_mod as usize + 8);
    let mut grid = Vec::with_capacity(fols.len() / guide_mod as usize + 8);
    for (i, &f) in fols.iter().enumerate() {
        if !combine(seed ^ 0x6a09_e667, f.id).is_multiple_of(guide_mod) {
            continue;
        }
        let g_idx = guides.len() as u32;
        let h = combine(seed ^ 0x3c6e_f372, f.id);
        let side = f.normal.cross(flows[i]);
        let tilt = side * (h01(h, 1) - 0.5) * 0.22 + f.normal * (h01(h, 2) - 0.45) * 0.14;
        guides.push(Guide { root: f.root, flow: flows[i], normal: f.normal, tilt, len: lengths[i].max(0.05) });
        grid.push((pack_cell(cell_of(f.root, cell)), g_idx));
    }
    grid.sort_unstable();
    (guides, grid)
}

/// Grow one hair strand's control vertices into `p`, returning whether it is a guard hair.
#[allow(clippy::too_many_arguments)]
fn grow_strand(
    f: Follicle,
    flow: V3,
    a: [f32; 5],
    spec: &Spec,
    radius_lod: f32,
    clump_cell: f32,
    guides: &[Guide],
    grid: &[(u32, u32)],
    p: &mut Vec<[f32; 4]>,
) -> bool {
    let (base_len, base_thick) = (a[0].clamp(0.03, 25.0), a[1].clamp(0.001, 0.08));
    let (lift, curl, clump_amt) = (a[2].clamp(0.02, 1.5), a[3].clamp(0.0, 2.5), a[4].clamp(0.0, 1.0));

    let h = combine(spec.seed, f.id ^ 0x85eb_ca6b);
    let r: [f32; 7] = std::array::from_fn(|k| h01(h, k as u32 + 1));
    let (r_kind, r_len, r_rad, r_curl, r_fly, r_jit, r_jit2) = (r[0], r[1], r[2], r[3], r[4], r[5], r[6]);

    let is_guard = r_kind < spec.guard;
    let flyaway = is_guard && r_fly < 0.07;
    let len = if is_guard {
        base_len * (0.94 + 0.34 * r_len) * if flyaway { 1.18 } else { 1.0 }
    } else {
        base_len * (0.56 + 0.28 * r_len)
    };
    let root_r = 0.5 * base_thick * radius_lod * if is_guard { 0.86 + 0.28 * r_rad } else { 0.52 + 0.18 * r_rad };
    let n_segs: usize = if len < 0.55 { 2 } else if len > 6.0 { 8 } else if len > 3.2 { 6 } else if is_guard && len > 1.4 { 5 } else if is_guard && len > 0.9 { 4 } else { 3 };

    let best_g = if clump_amt > 0.01 && !flyaway { nearest_guide(guides, grid, clump_cell, f) } else { None };
    let side = f.normal.cross(flow);
    let eff_lift = lift * if is_guard { 0.88 + 0.30 * r_jit } else { 1.08 + 0.25 * r_jit } * if flyaway { 1.45 } else { 1.0 };
    let eff_curl = curl * if is_guard { 0.55 } else { 1.65 };
    let curl_phase = r_curl * TAU;
    let curl_freq = if is_guard { 2.4 + 1.2 * r_jit2 } else { 5.2 + 2.5 * r_jit2 };

    let grav = grav_of(len);
    let (clump_tip, clump_pull, guide_grav) = match best_g {
        Some(g) => {
            let g_dir = unit_v3(g.flow + g.normal * (lift * 0.35) + g.tilt);
            (g.root + g_dir * (g.len * 0.96), clump_amt * if is_guard { 0.50 + 0.42 * r_fly } else { 0.32 }, grav_of(g.len))
        }
        None => (f.root, 0.0, 0.0),
    };

    let embed = (0.015 * len).min(0.008);
    let mut pos = f.root - f.normal * embed;
    let step_len = len / n_segs as f32;
    let jitter_side = (r_jit - 0.5) * if is_guard { 0.16 } else { 0.30 };
    let jitter_lift = (r_jit2 - 0.5) * 0.14;

    push_pt(p, pos, root_r);
    let droop = if len > 0.7 { 0.12 } else { 0.02 };
    let flow_w = 1.0 - 0.55 * (lift - 0.6).clamp(0.0, 1.0);
    for s in 1..=n_segs {
        let u = s as f32 / n_segs as f32;
        let u_sqrt = u.sqrt();
        let u15 = u * u_sqrt;
        let om = 1.0 - u;
        let arch = eff_lift * om * om.sqrt() - droop * u * u + jitter_lift * om;
        let mut dir = flow * flow_w + side * jitter_side + f.normal * arch;
        if grav > 0.0 {
            dir.y -= grav * (0.45 * u + 2.4 * u * u);
        }
        if eff_curl > 1e-3 {
            let (sa, ca) = (curl_phase + u * curl_freq).sin_cos();
            dir += (side * sa + f.normal * (ca * 0.45)) * (eff_curl * 0.28 * u_sqrt);
        }
        let mut next = pos + unit_v3(dir) * step_len;
        if clump_pull > 1e-3 {
            let mut g_at = f.root.mix(clump_tip, u);
            g_at.y -= guide_grav * 0.42 * len * u * u;
            next = next.mix(g_at, clump_pull * u15);
        }
        let min_above = (0.025 * len * u).max(0.004 * u).min(0.12);
        let above = (next - f.root).dot(f.normal);
        if grav == 0.0 && above < min_above {
            next += f.normal * (min_above - above);
        }
        let near = cell_slice(grid, pack_cell(cell_of(next, clump_cell)));
        if !near.is_empty() {
            let (mut best_push, mut push_n) = (0.0f32, f.normal);
            let lim2 = (clump_cell * 1.4) * (clump_cell * 1.4);
            for &(_, gi) in near {
                let g = &guides[gi as usize];
                let d = next - g.root;
                if d.len2() < lim2 && g.normal.dot(f.normal) > -0.2 {
                    let need = min_above - d.dot(g.normal);
                    if need > best_push && need < len * 0.45 {
                        (best_push, push_n) = (need, g.normal);
                    }
                }
            }
            if best_push > 0.0 {
                next += push_n * best_push;
            }
        }
        let taper = if is_guard {
            ((1.0 + 0.48 * u * om) * (1.0 - 0.92 * u15)).max(0.08)
        } else {
            (1.0 - 0.78 * u15).max(0.18)
        };
        push_pt(p, next, (root_r * taper).max(0.00025));
        pos = next;
    }
    is_guard
}

/// Tangent hair-flow directions combining user `lie`, whorl, parting, and organic sway.
fn build_flows(fols: &[Follicle], lies: &[V3], spec: &Spec) -> Vec<V3> {
    let mut flows = Vec::with_capacity(fols.len());
    for (i, f) in fols.iter().enumerate() {
        let mut dir = lies[i];
        let (b0, b1) = f.normal.basis();
        if let Some(w) = &spec.whorl {
            let delta = f.root - w.center;
            let dist = delta.len();
            let fall = gauss_fall(dist, w.radius);
            if fall > 1e-3 {
                let out = if dist > 1e-4 { delta / dist } else { b0 };
                dir = unit_v3(dir).mix(unit_v3(out + f.normal.cross(out) * w.spin), fall);
            }
        }
        if let Some(pt) = &spec.parting {
            let d = (f.root - pt.center).dot(pt.normal);
            let fall = gauss_fall(d, pt.width);
            if fall > 1e-3 {
                let push = pt.normal * (d / (d.abs() + 0.15 * pt.width.max(0.05)));
                dir = unit_v3(dir).mix(push, fall * 0.85);
            }
        }
        let base_tan = proj_tan(dir, f.normal);
        let tan = if base_tan.len2() > 0.04 {
            proj_tan(dir + organic_sway(f.root) * 0.08, f.normal)
        } else {
            let (sa, ca) = (h01(spec.seed ^ 0x27d4_eb2d, f.id) * TAU).sin_cos();
            base_tan + (b0 * ca + b1 * sa) * 0.35 + proj_tan(organic_sway(f.root * 0.37), f.normal) * 0.08
        };
        flows.push(if tan.len2() > 1e-6 { unit_v3(tan) } else { b0 });
    }
    flows
}

/// Entries in a sorted spatial-cell table matching `key`.
fn cell_slice(grid: &[(u32, u32)], key: u32) -> &[(u32, u32)] {
    let lo = grid.partition_point(|&(c, _)| c < key);
    let hi = lo + grid[lo..].partition_point(|&(c, _)| c == key);
    &grid[lo..hi]
}

/// Nearest compatible clump guide within the 3x3x3 spatial-cell neighbourhood.
fn nearest_guide<'a>(guides: &'a [Guide], grid: &[(u32, u32)], cell: f32, f: Follicle) -> Option<&'a Guide> {
    let c = cell_of(f.root, cell);
    let mut best: Option<&'a Guide> = None;
    // The names of cells repeat every 1024 of them, a metre or two on: a guide that far
    // off would pull the hair across the whole animal.
    let mut best_d2 = 12.0 * cell * cell;
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                for &(_, gi) in cell_slice(grid, pack_cell([c[0] + dx, c[1] + dy, c[2] + dz])) {
                    let g = &guides[gi as usize];
                    if g.normal.dot(f.normal) < 0.35 {
                        continue;
                    }
                    let d2 = (g.root - f.root).len2();
                    if d2 < best_d2 {
                        best_d2 = d2;
                        best = Some(g);
                    }
                }
            }
        }
    }
    best
}
