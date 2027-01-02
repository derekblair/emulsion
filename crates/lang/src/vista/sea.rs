//! `sea`: open water to the horizon, moving with the clock.
//!
//! One net of particles serves the whole shot, fine where the lens comes
//! close. Each exposure asks the waves where the particles are and where they
//! go. Waves too short for the net are left to the material. Where the land
//! comes up, waves break and leave a belt of foam.

use super::horizon::Horizon;
use super::{Conditions, Soil, Viewpoint, Vista, REACH};
use crate::args::Want;
use crate::ast::{Arg, Span};
use crate::build::{Builder, Names};
use crate::error::Result;
use crate::group::Piece;
use crate::material::{Mat, MatRef};
use crate::place::Place;
use crate::sizes::Measure;
use crate::value::Val;
use em_base::{v3, Xf, V3};
use em_geo::ripples::Ripples;
use em_geo::terrain::{flat_terrain, Edge};
use em_geo::waves::{Waves, Weather};
use em_geo::{Mesh, Shape};
use em_scene::Water;
use std::cell::{Cell, RefCell};
use std::f32::consts::TAU;
use std::rc::Rc;
use std::sync::Arc;

/// Material of water that is given none.
const WATER: &str = "seawater";
/// Wind over the sea when the film does not say, m/s.
const BREEZE: f32 = 6.0;
/// Edges of the net in pixels, along the view as well as across it: from low
/// down waves are seen one behind the other, and what shows of each is as
/// high as it is, not as long as the water it covers.
const EDGE: f32 = 4.5;
const MOST: usize = 1_100_000;
/// Height of waves, trough to crest, below which they only lap, and from which
/// on they break on the shore, cm.
const LAPS: f32 = 12.0;
const BREAKS: f32 = 45.0;
/// How far out from the land there is foam, in wave heights.
const BELT: [f32; 3] = [0.0, 1.5, 4.0];

/// A recorded `sea` statement.
pub struct Sea {
    /// Open water upwind in km, old waves in metres, usual wind in m/s.
    fetch: f32,
    swell: f32,
    breeze: f32,
    skin: MatRef,
    at: Span,
}

impl Sea {
    /// Does one hear it? The waves of a lake or a brook break without a noise.
    pub fn is_open(&self) -> bool {
        self.fetch >= 1.0 || self.swell >= 0.02
    }
}

/// A sea made ready for one shot.
pub struct Swell {
    waves: Waves,
    mat: Mat,
    /// Rest `(x, z)` coordinates of particles (y = 0 at rest).
    rest_xz: Vec<[f32; 2]>,
    /// Triangles before they move into `last` on the first exposure.
    tri: RefCell<Vec<[u32; 3]>>,
    /// Distance to the neighbours of each particle.
    spacing: Vec<f32>,
    /// Share of foam that waves leave at each particle when they break on the
    /// shore, and their height.
    surf: Vec<f32>,
    tall: f32,
    /// Wet splash reach and fading damp band above still level, cm, and horizon rise.
    reach: f32,
    damp: f32,
    end: Horizon,
    rough: bool,
    /// Reusable animated sea shape moved in place when the previous frame is done.
    last: RefCell<Option<Arc<Shape>>>,
    base_cost: Cell<f32>,
}

/// Where waves `tall` cm high break: in water less deep than they are high,
/// and somewhat further out. `clearance` is the height of the land above rest
/// water at each vertex of `net`.
fn surf(net: &[V3], clearance: &[f32], tall: f32, soil: &Soil, at: V3) -> Vec<f32> {
    let much = ((tall - LAPS) / (BREAKS - LAPS)).clamp(0.0, 1.0);
    if much == 0.0 || soil.land.is_none() || net.is_empty() {
        return vec![];
    }
    let mut foam: Vec<f32> = clearance
        .iter()
        .map(|&c| much * (1.3 + c / tall).clamp(0.0, 1.0))
        .collect();
    for (k, out) in BELT.into_iter().enumerate().skip(1) {
        let cap = much * (1.0 - 0.13 * out);
        // Vertices already at or above what this ring can contribute cannot increase.
        let need: Vec<usize> = foam.iter().enumerate().filter(|(_, &f)| f < cap).map(|(i, _)| i).collect();
        if need.is_empty() {
            continue;
        }
        for i in 0..6 {
            let (s, c) = ((i as f32 + 0.5 * k as f32) / 6.0 * TAU).sin_cos();
            let shift = at + v3(c, 0.0, s) * (out * tall);
            let there: Vec<V3> = need.iter().map(|&idx| net[idx] + shift).collect();
            for (&idx, ground) in need.iter().zip(soil.on(&there)) {
                let shallow = (1.3 + (ground.y - soil.end.rise(ground) - at.y) / tall).clamp(0.0, 1.0);
                foam[idx] = foam[idx].max(cap * shallow);
            }
        }
    }
    foam
}

/// Drop triangles of the water net that lie safely underground beneath the
/// land, keeping every wet triangle and a two-ring border around the shore.
/// Coarse dry triangles are probed at their interior before being dropped so a
/// narrow gully cannot slip between their corners.
fn prune_buried(
    net: Mesh,
    spacing: Vec<f32>,
    rise: Vec<f32>,
    clearance: Vec<f32>,
    tall: f32,
    probe: impl Fn(&[V3]) -> Vec<f32>,
) -> (Mesh, Vec<f32>, Vec<f32>, Vec<f32>) {
    // Allow five standard deviations above rest level plus a margin for chop.
    let crest = 1.25 * tall + 5.0;
    let mut keep_v: Vec<bool> = clearance.iter().map(|&c| c <= crest).collect();
    // Expand twice along triangles so the water net always tucks cleanly under the shore.
    for _ in 0..2 {
        let mut next = keep_v.clone();
        for t in &net.tri {
            if t.iter().any(|&v| keep_v[v as usize]) {
                t.iter().for_each(|&v| next[v as usize] = true);
            }
        }
        keep_v = next;
    }
    let mut keep_tri = vec![false; net.tri.len()];
    // Dry triangles of moderate size whose interior needs probing before dropping.
    let mut probe_tris: Vec<(usize, u8)> = vec![];
    let mut probe_pts: Vec<V3> = vec![];
    for (ti, &t) in net.tri.iter().enumerate() {
        let [a, b, c] = t.map(|v| v as usize);
        if keep_v[a] || keep_v[b] || keep_v[c] {
            keep_tri[ti] = true;
            continue;
        }
        let edge = (net.p[a] - net.p[b])
            .len2()
            .max((net.p[b] - net.p[c]).len2())
            .max((net.p[c] - net.p[a]).len2())
            .sqrt();
        let min_clear = clearance[a].min(clearance[b]).min(clearance[c]);
        if edge <= 50.0 || min_clear > crest + 1.5 * edge {
            continue;
        }
        if edge > 800.0 {
            keep_tri[ti] = true;
            continue;
        }
        let mid = (net.p[a] + net.p[b] + net.p[c]) * (1.0 / 3.0);
        probe_pts.push(mid);
        if edge > 200.0 {
            probe_pts.push((net.p[a] + net.p[b]) * 0.5);
            probe_pts.push((net.p[b] + net.p[c]) * 0.5);
            probe_pts.push((net.p[c] + net.p[a]) * 0.5);
            probe_tris.push((ti, 4));
        } else {
            probe_tris.push((ti, 1));
        }
    }
    if !probe_pts.is_empty() {
        let probed = probe(&probe_pts);
        let mut off = 0usize;
        for (ti, count) in probe_tris {
            let any_wet = (0..count as usize).any(|k| probed[off + k] <= crest);
            off += count as usize;
            if any_wet {
                keep_tri[ti] = true;
            }
        }
    }
    let kept_count = keep_tri.iter().filter(|&&k| k).count();
    if kept_count * 20 >= net.tri.len() * 19 {
        return (net, spacing, rise, clearance);
    }
    let mut remap = vec![u32::MAX; net.p.len()];
    let mut out = Mesh::default();
    let (mut new_spacing, mut new_rise, mut new_clear) = (vec![], vec![], vec![]);
    for (ti, &t) in net.tri.iter().enumerate() {
        if !keep_tri[ti] {
            continue;
        }
        let mapped = t.map(|v| {
            let i = v as usize;
            if remap[i] == u32::MAX {
                remap[i] = out.p.len() as u32;
                out.p.push(net.p[i]);
                out.n.push(net.n[i]);
                out.uv.push(net.uv[i]);
                new_spacing.push(spacing[i]);
                new_rise.push(rise[i]);
                new_clear.push(clearance[i]);
            }
            remap[i]
        });
        out.tri.push(mapped);
    }
    (out, new_spacing, new_rise, new_clear)
}

/// Mean length of the edges at each vertex.
fn spacing(m: &Mesh) -> Vec<f32> {
    let mut sum = vec![(0.0f32, 0.0f32); m.p.len()];
    for t in &m.tri {
        for k in 0..3 {
            let (a, b) = (t[k] as usize, t[(k + 1) % 3] as usize);
            let l = (m.p[a] - m.p[b]).len();
            for i in [a, b] {
                sum[i] = (sum[i].0 + l, sum[i].1 + 1.0);
            }
        }
    }
    sum.iter().map(|s| s.0 / s.1.max(1.0)).collect()
}

/// Width of the meshes in sight as a share of their distance.
fn grain(net: &[V3], spacing: &[f32], at: V3, view: &Viewpoint) -> f32 {
    let (mut sum, mut n) = (0.0, 0.0);
    for (p, gap) in net.iter().zip(spacing).filter(|(p, _)| view.sees(**p + at, 0.0)) {
        sum += gap / view.nearest(*p + at).len().max(1.0);
        n += 1.0;
    }
    if n > 0.0 { sum / n } else { EDGE * view.net }
}

impl Builder<'_> {
    pub(super) fn sea(&mut self, args: &[Arg], at: Span, names: &Names) -> Result<(Sea, Place)> {
        let want = ["fetch", "swell", "breeze"].map(|n| (n.to_string(), Want::Named));
        let got = self.arguments("sea", &want, false, args, names)?;
        if self.is_authors() {
            want.iter().try_for_each(|(n, _)| got.check(n, Measure::Share, None))?;
        }
        let num = |n: &str, d: f32| got.vals.get(n).and_then(|v| v.num()).unwrap_or(d).max(0.0);
        let (fetch, swell, breeze) = (num("fetch", 300.0), num("swell", 0.5), num("breeze", BREEZE));
        let own = got.mat.unwrap_or_else(|| self.skin.dress(MatRef::named(WATER)));
        let mut skin = self.skin.wear(Some(own)).edited(&got.edits);
        self.worn.add(&skin);
        // Nobody has touched it.
        skin.mods.push(("clean".into(), vec![]));
        Ok((Sea { fetch: fetch.max(1e-3), swell, breeze, skin, at }, got.place))
    }

    /// Prepare a sea for the camera of the shot.
    fn swell(&mut self, s: &Sea, v: &Vista, soil: &Soil, now: &Conditions) -> Result<Swell> {
        let (view, wind) = (now.view, &now.wind);
        let weather = Weather { wind: wind.speed.unwrap_or(s.breeze), dir: wind.dir, fetch: s.fetch, swell: s.swell };
        let at = v.at;
        let excess = |e: &Edge| {
            let mid = e.mid + at;
            let to_eye = view.nearest(mid);
            let unseen = if view.sees(mid, e.len) { 1.0 } else { 10.0 };
            let span = (EDGE * view.net * to_eye.len().max(1.0)).max(0.75 * view.far_blur(mid));
            e.len / (span * unseen)
        };
        let net = flat_terrain(REACH, view.share(MOST), &excess);
        let spacing = spacing(&net);
        let waves = Waves::new(&weather, v.id as u32);
        // What the material must know to go on where the net ends.
        let mut skin = s.skin.clone();
        let eye = view.middle();
        let (slope, ripples) = waves.slope_per_octave();
        let swing = waves.swing();
        let told = [
            ("eye", Val::vec3(eye)),
            ("wind", Val::vec3(weather.dir)),
            ("edge", Val::k(grain(&net.p, &spacing, v.at, view))),
            ("slope", Val::k(slope)),
            ("ripples", Val::k(ripples)),
            ("swing", Val::k(swing.max(1.0))),
        ];
        skin.sets.extend(told.into_iter().filter(|t| self.takes(&s.skin.name, t.0)).map(|(n, v)| (n.to_string(), v)));
        let mut mat = self.material(&skin, s.at)?;
        let mut m = (*mat.mat).clone();
        m.ripples = Some(Arc::new(Ripples::new(&weather, &waves, v.id as u32)));
        mat.mat = Arc::new(m);
        mat.key = em_base::hash::combine64(mat.key, v.id);
        let tall = 4.0 * swing;
        let (net, spacing, surf) = if soil.land.is_some() {
            let rise: Vec<f32> = net.p.iter().map(|p| soil.end.rise(*p + at)).collect();
            let shifted: Vec<V3> = net.p.iter().map(|p| *p + at).collect();
            let clearance: Vec<f32> = soil.on(&shifted).into_iter().zip(&rise).map(|(g, &r)| g.y - r - at.y).collect();
            let probe = |pts: &[V3]| {
                let world: Vec<V3> = pts.iter().map(|&p| p + at).collect();
                soil.on(&world).into_iter().map(|g| g.y - soil.end.rise(g) - at.y).collect()
            };
            let (net, spacing, _, clearance) = prune_buried(net, spacing, rise, clearance, tall, probe);
            let foam = surf(&net.p, &clearance, tall, soil, v.at);
            (net, spacing, foam)
        } else {
            (net, spacing, vec![])
        };
        let flowing = s.skin.mods.iter().any(|(n, _)| n == "flowing");
        let churned = s.skin.mods.iter().any(|(n, _)| n == "churned");
        let (reach, damp) = if churned {
            (16.0, 18.0)
        } else if flowing {
            (10.0, 11.0)
        } else {
            let runup = (3.5 + 0.65 * tall).min(120.0);
            (runup, 4.5 + 0.45 * runup)
        };
        let rest_xz: Vec<[f32; 2]> = net.p.iter().map(|p| [p.x, p.z]).collect();
        let tri = net.tri;
        Ok(Swell {
            surf,
            tall,
            reach,
            damp,
            end: soil.end,
            waves,
            mat,
            spacing,
            rest_xz,
            tri: RefCell::new(tri),
            rough: self.cache.grain.leeway > 0.0,
            last: RefCell::new(None),
            base_cost: Cell::new(0.0),
        })
    }

    /// The water while the shutter is open, and its shore-wetting record.
    pub(super) fn raise_sea(&mut self, s: &Sea, v: &Vista, soil: &Soil, now: &Conditions) -> Result<Option<(Piece, Water)>> {
        let Some(exposure) = now.exposure else { return Ok(None) };
        let swell = match self.cache.seas.get(&v.id) {
            Some(k) => k.clone(),
            None => {
                let k = Rc::new(self.swell(s, v, soil, now)?);
                self.cache.seas.insert(v.id, k.clone());
                k
            }
        };
        if swell.rest_xz.is_empty() {
            return Ok(None);
        }
        let t = self.env.clock.t;
        let mut fill = |mesh: &mut Mesh| {
            swell.waves.at_xz_into(&swell.rest_xz, &swell.spacing, t, exposure, &mut mesh.p, &mut mesh.n, &mut mesh.motion, &mut mesh.normal_motion, &mut mesh.uv);
            if !swell.surf.is_empty() {
                for (([foam, _], &surf), p) in mesh.uv.iter_mut().zip(&swell.surf).zip(&mesh.p) {
                    // More of it where a crest comes in.
                    *foam = foam.max((surf * (0.8 + p.y / swell.tall)).clamp(0.0, 1.0));
                }
            }
            for (p, &[x, z]) in mesh.p.iter_mut().zip(&swell.rest_xz) {
                p.y += swell.end.rise(v3(x, 0.0, z) + v.at);
            }
        };
        let prev = swell.last.borrow_mut().take();
        let shape = match prev {
            Some(arc) => match Arc::try_unwrap(arc) {
                Ok(mut shape) => {
                    let mut cost = swell.base_cost.get();
                    shape.update_in_place(&mut cost, &mut fill);
                    swell.base_cost.set(cost);
                    Arc::new(shape)
                }
                Err(shared) => {
                    let mut mesh = Mesh { tri: shared.mesh.tri.clone(), ..Mesh::default() };
                    fill(&mut mesh);
                    Arc::new(shared.moved(mesh))
                }
            },
            None => {
                let p = swell.rest_xz.iter().map(|&[x, z]| v3(x, 0.0, z)).collect();
                let rest = Mesh { p, tri: std::mem::take(&mut *swell.tri.borrow_mut()), ..Mesh::default() };
                let mut cost = swell.base_cost.get();
                let shape = Shape::from_rest(rest, &mut cost, &mut fill).roughly(swell.rough);
                swell.base_cost.set(cost);
                Arc::new(shape)
            }
        };
        *swell.last.borrow_mut() = Some(shape.clone());
        let piece = Piece {
            shape,
            xf: Xf::translate(v.at),
            mats: vec![swell.mat.clone()].into(),
            id: v.id,
            light: None,
            no_shadow: false,
            off_camera: false,
            slight: false,
        };
        let shore = Water {
            level: v.at.y,
            span: None,
            reach: swell.reach,
            damp: swell.damp,
            horizon: swell.end.params(),
            id: v.id,
        };
        Ok(Some((piece, shore)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buried_water_triangles_are_dropped_with_a_shore_collar() {
        // 10x10 grid of 5 cm cells; only x <= 10 is below water.
        let mut m = Mesh::default();
        let n = 11usize;
        for j in 0..n {
            for i in 0..n {
                m.push(v3(i as f32 * 5.0, 0.0, j as f32 * 5.0), V3::Y, [0.0; 2]);
            }
        }
        for j in 0..n - 1 {
            for i in 0..n - 1 {
                let k = (j * n + i) as u32;
                m.quad(k, k + n as u32, k + n as u32 + 1, k + 1);
            }
        }
        let sp = spacing(&m);
        let rise = vec![0.0; m.p.len()];
        let clear: Vec<f32> = m.p.iter().map(|p| if p.x <= 10.0 { -20.0 } else { 80.0 }).collect();
        let (pruned, sp2, _, _) = prune_buried(m.clone(), sp, rise, clear, 4.0, |pts| vec![80.0; pts.len()]);
        // Columns 0..2 are wet, two rings expand keep_v to col 4, keeping 5 of 10 columns (100 of 200 tris).
        assert_eq!(pruned.tri.len(), 100, "{} of {}", pruned.tri.len(), m.tri.len());
        let max_x = pruned.p.iter().map(|p| p.x).fold(0.0f32, f32::max);
        assert_eq!(max_x, 25.0);
        assert_eq!(pruned.p.len(), sp2.len());

        // A coarse triangle whose corners are dry but whose centre dips below water is kept.
        let mut coarse = Mesh::default();
        for p in [v3(0.0, 0.0, 0.0), v3(120.0, 0.0, 0.0), v3(0.0, 0.0, 120.0)] {
            coarse.push(p, V3::Y, [0.0; 2]);
        }
        coarse.tri.push([0, 1, 2]);
        let (kept, _, _, _) = prune_buried(coarse.clone(), vec![120.0; 3], vec![0.0; 3], vec![40.0; 3], 4.0, |pts| vec![-5.0; pts.len()]);
        assert_eq!(kept.tri.len(), 1);
        let (dropped, _, _, _) = prune_buried(coarse, vec![120.0; 3], vec![0.0; 3], vec![40.0; 3], 4.0, |pts| vec![40.0; pts.len()]);
        assert_eq!(dropped.tri.len(), 0);
    }

    #[test]
    fn sea_reuses_shape_in_place_across_frames_and_releases() {
        let film = crate::Film::compile("sea fetch 5 swell .3\nshot 1s 50mm f8 from 0,200,0 to 0,0,-2000 still").unwrap();
        let mut stage = film.stage(0, crate::Cache::default()).unwrap();
        let s0 = stage.scene(0).unwrap();
        let sea0 = s0.items.iter().max_by_key(|i| i.shape.mesh.tri.len()).expect("sea");
        let ptr0 = Arc::as_ptr(&sea0.shape);
        let near = sea0
            .shape
            .mesh
            .p
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (**a - v3(0.0, 0.0, -500.0)).len2().total_cmp(&(**b - v3(0.0, 0.0, -500.0)).len2()))
            .unwrap()
            .0;
        let p0 = sea0.shape.mesh.p[near];
        drop(s0);
        let s1 = stage.scene(1).unwrap();
        let sea1 = s1.items.iter().max_by_key(|i| i.shape.mesh.tri.len()).expect("sea");
        assert_eq!(Arc::as_ptr(&sea1.shape), ptr0, "sea shape must be updated in place once prior frame drops");
        assert_ne!(sea1.shape.mesh.p[near], p0, "waves must advance between frames");
        drop(s1);
        assert!(!stage.cache.seas.is_empty());
        stage.release_shot(false);
        assert!(stage.cache.seas.is_empty());
    }

    #[test]
    fn blurred_far_sea_is_coarser_than_focused_sea() {
        let tris = |shot: &str| {
            let film = crate::Film::compile(&format!("sea fetch 3 swell .2\n{shot}")).unwrap();
            let mut stage = film.stage(0, crate::Cache::default()).unwrap();
            let scene = stage.scene(0).unwrap();
            scene.items.iter().map(|i| i.shape.mesh.tri.len()).max().unwrap_or(0)
        };
        let focused = tris("shot 1s 95mm f11 from 0,260,44 to 0,0,-2000 still");
        let blurred = tris("shot 1s 95mm f11 from 0,260,44 to 0,249,0 still");
        assert!(blurred > 1_000 && blurred * 5 < focused, "blurred={blurred} focused={focused}");
    }
}
