//! Shapes that grow.
//!
//! Every part carries a random number of its own in the whole part of `u`
//! (in 256ths), so that one material can colour thousands of blades or leaves
//! differently; `fract(u)` runs across the part and `v` along it.

use crate::{Mesh, Spring};
use em_base::hash::Rng;
use em_base::{v3, V3};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// Blades springing from one spot: grass, reeds, needles, spikes.
pub struct Clump {
    pub count: usize,
    /// Radius of the spot.
    pub radius: f32,
    pub height: f32,
    pub width: f32,
    /// Mean lean at the foot and further bending up to the tip, degrees.
    pub lean: f32,
    pub curl: f32,
    /// Depth of the fold along the middle, relative to the width.
    pub fold: f32,
    pub seg: usize,
    pub seed: u32,
}

/// Texture coordinates of a part with random number `r` in [0, 1).
pub(crate) fn mark(r: f32, across: f32, along: f32) -> [f32; 2] {
    [(r * 256.0).floor() + 0.02 + 0.96 * across, along]
}

/// How one blade of a clump grows.
pub struct Course {
    /// The random number that it carries.
    pub mark: f32,
    pub len: f32,
    /// Places from its foot to its tip.
    pub at: Vec<Station>,
}

/// A place on the middle of a blade.
#[derive(Copy, Clone)]
pub struct Station {
    pub p: V3,
    /// Towards the tip, to one edge, and out of its upper side.
    pub along: V3,
    pub across: V3,
    pub face: V3,
    /// Half its width.
    pub w: f32,
}

impl Clump {
    /// With so many pieces a blade is meant to be seen from close by.
    const CLOSE: usize = 16;

    pub fn mesh(&self) -> Mesh {
        let mut m = Mesh::default();
        for c in &self.courses() {
            self.blade(&mut m, c);
            if m.is_full() {
                break;
            }
        }
        m
    }

    /// Ways across a blade, from one edge to the other, -1 to 1.
    fn ways(&self) -> &'static [f32] {
        match (self.fold > 0.0, self.seg >= Clump::CLOSE) {
            (true, true) => &[-1.0, -0.66, -0.33, -0.08, 0.08, 0.33, 0.66, 1.0],
            (true, false) => &[-1.0, 0.0, 1.0],
            _ => &[-1.0, 1.0],
        }
    }

    pub fn courses(&self) -> Vec<Course> {
        let mut r = Rng::new(self.seed);
        (0..self.count).map(|_| self.course(&mut r)).collect()
    }

    fn course(&self, r: &mut Rng) -> Course {
        let (d, a) = (self.radius * r.f().sqrt(), r.range(0.0, TAU));
        let foot = v3(d * a.cos(), 0.0, d * a.sin());
        // Blades at the edge of the clump lean outwards, others anywhere.
        let out = a + r.gauss() * (0.5 + 1.2 * (1.0 - d / self.radius.max(1e-6)));
        let dir = v3(out.cos(), 0.0, out.sin());
        let side = v3(-dir.z, 0.0, dir.x);
        let len = self.height * (0.45 + 0.65 * r.f().powf(0.7));
        let width = self.width * r.range(0.65, 1.25);
        let lean = (self.lean * r.range(0.2, 1.8)).to_radians();
        let curl = (self.curl * r.range(0.1, 1.9)).to_radians();
        // Blades twist a little as they grow.
        let (twist, turn) = (r.gauss() * 0.7, r.gauss() * 0.35);
        let mark = r.f();
        let mut p = foot;
        let station = |k: usize| {
            let s = k as f32 / self.seg as f32;
            let bend = (lean + curl * s.powf(1.6)).min(2.8);
            let along = dir * bend.sin() + V3::Y * bend.cos();
            if k > 0 {
                p += along * (len / self.seg as f32);
                // Tips that bend all the way down come to lie on the ground.
                p.y = p.y.max(0.02 * len);
            }
            let up = V3::Y * bend.sin() - dir * bend.cos();
            let (sn, cs) = (turn + twist * s).sin_cos();
            let across = side * cs + up * sn;
            // Narrow at the foot, widest at a third, drawn out to a point.
            let w = width * 0.5 * (0.55 + 1.5 * s).min(1.0) * (1.0 - s.powf(2.4)).max(0.0) + 1e-3 * width;
            Station { p, along, across, face: across.cross(along), w }
        };
        Course { mark, len, at: (0..=self.seg).map(station).collect() }
    }

    fn blade(&self, m: &mut Mesh, c: &Course) {
        let (base, ways) = (m.p.len() as u32, self.ways());
        let ribs = ways.len() as u32;
        for (k, at) in c.at.iter().enumerate() {
            for x in ways {
                m.p.push(at.place(*x, self.fold));
                // Close by the fold is a crease, and its two halves are flat.
                let half = if ways.len() > 3 { (x / 0.08).clamp(-1.0, 1.0) * (0.8 + 0.2 * x.abs()) } else { *x };
                m.n.push((at.face + at.across * -(half * self.fold)).norm());
                m.uv.push(mark(c.mark, 0.5 + 0.5 * x, k as f32 / self.seg as f32));
            }
            if k > 0 {
                let (a, b) = (base + (k as u32 - 1) * ribs, base + k as u32 * ribs);
                for i in 0..ribs - 1 {
                    m.tri.push([a + i, a + i + 1, b + i]);
                    m.tri.push([a + i + 1, b + i + 1, b + i]);
                }
            }
        }
    }
}

impl Station {
    /// The place `x` of the way from the middle to an edge, on a blade with
    /// such a fold.
    pub fn place(&self, x: f32, fold: f32) -> V3 {
        self.p + self.across * (x * self.w) - self.face * (fold * self.w * (1.0 - x.abs()))
    }

    /// Between this one and the next.
    pub fn towards(&self, b: &Station, t: f32) -> Station {
        let mix = |a: V3, b: V3| a * (1.0 - t) + b * t;
        Station {
            p: mix(self.p, b.p),
            along: mix(self.along, b.along).norm(),
            across: mix(self.across, b.across).norm(),
            face: mix(self.face, b.face).norm(),
            w: self.w + (b.w - self.w) * t,
        }
    }
}

impl Course {
    /// The place a share `s` of the way up.
    pub fn at(&self, s: f32) -> Station {
        let k = s.clamp(0.0, 1.0) * (self.at.len() - 1) as f32;
        let i = (k as usize).min(self.at.len() - 2);
        self.at[i].towards(&self.at[i + 1], k - i as f32)
    }
}

/// One leaf lying along +z from the origin, seen from above.
pub struct Leaf {
    pub length: f32,
    pub width: f32,
    /// Where along the leaf it is widest, 0 to 1.
    pub widest: f32,
    /// How far the tip is drawn out: 0 round, 1 long.
    pub tip: f32,
    /// Lobes on each side and how deep they cut, and fine teeth.
    pub lobes: f32,
    pub depth: f32,
    pub teeth: f32,
    /// Fold along the middle, drooping of the tip, waviness of the edge.
    pub fold: f32,
    pub droop: f32,
    pub wave: f32,
    /// Heart-shaped basal lobes sweeping back around the stalk, 0 to 1.
    pub heart: f32,
    /// Length of the stalk.
    pub stalk: f32,
    pub seg: usize,
    pub seed: u32,
}

impl Leaf {
    /// Half width at `s` along the blade.
    fn outline(&self, s: f32) -> f32 {
        let w = self.widest.clamp(0.1, 0.9);
        // Two arcs meeting smoothly at `w`; cordate leaves use a C1 shoulder so
        // there is never a corner or blunt edge when the blade hangs forward.
        let body = if s < w {
            let k = s / w;
            (1.0 - (1.0 - k).powi(2)).max(0.0).sqrt()
        } else if self.heart > 0.0 {
            let t = ((1.0 - s) / (1.0 - w)).clamp(0.0, 1.0);
            let p = 0.75 + 0.45 * self.tip;
            t.powf(p) * (1.0 + p * (1.0 - t))
        } else {
            let k = (1.0 - s) / (1.0 - w);
            let round = (1.0 - (1.0 - k).powi(2)).max(0.0).sqrt();
            let sharp = k * k * (3.0 - 2.0 * k);
            round + (sharp - round) * self.tip
        };
        let lobe = if self.lobes > 0.0 { 1.0 - self.depth * (0.5 - 0.5 * (TAU * self.lobes * s.powf(0.85) + PI * 0.4).cos()) } else { 1.0 };
        let t = (s * self.teeth).fract();
        let tooth = if self.teeth > 0.0 { 1.0 - 0.09 * t } else { 1.0 };
        0.5 * self.width * body * lobe * tooth
    }

    pub fn mesh(&self) -> Mesh {
        let mut m = Mesh::default();
        let mut r = Rng::new(self.seed);
        let mark_of = r.f();
        let (phase, twist) = (r.range(0.0, TAU), r.gauss() * 0.15);
        let cordate = self.heart > 0.0;
        let ribs = if cordate && self.seg >= 6 { 10u32 } else { 4u32 };
        // Cordate leaves sit at the tip of an arched 3D petiole and hang smoothly along a curve.
        let foot = if cordate && self.stalk > 0.0 {
            v3(0.0, 0.28 * self.stalk, 0.92 * self.stalk)
        } else {
            v3(0.0, 0.0, self.stalk)
        };
        let droop_rad = self.droop.to_radians();
        let mut spine = Vec::with_capacity(self.seg + 1);
        if cordate {
            let mut p = foot;
            let ds = self.length / self.seg.max(1) as f32;
            spine.push(p);
            for k in 1..=self.seg {
                let sm = (k as f32 - 0.5) / self.seg as f32;
                let pitch = 0.22 - droop_rad * sm.powf(1.15);
                p += v3(0.0, pitch.sin() * ds, pitch.cos() * ds);
                spine.push(p);
            }
        } else {
            let bend = |s: f32| {
                let a = droop_rad * s;
                v3(0.0, -a.sin() * s * self.length * 0.5, s * self.length * (1.0 - 0.16 * a * a))
            };
            for k in 0..=self.seg {
                spine.push(bend(k as f32 / self.seg as f32) + foot);
            }
        }
        let widest = self.widest.clamp(0.1, 0.9);
        for k in 0..=self.seg {
            let s = k as f32 / self.seg as f32;
            let w = self.outline(s).max(self.length * 1.5e-3);
            let c = spine[k];
            // Smooth rounded heart lobes sweep back around the petiole sinus without a blunt base edge.
            let back_env = if cordate {
                0.15 * self.heart * self.length * (s / widest).min(1.0).powf(0.75) * (1.0 - s).powf(2.6)
            } else {
                0.0
            };
            let tang = if k == 0 {
                (spine[1] - spine[0]).norm()
            } else if k == self.seg {
                (spine[k] - spine[k - 1]).norm()
            } else {
                (spine[k + 1] - spine[k - 1]).norm()
            };
            let up_dir = if cordate { v3(0.0, tang.z, -tang.y).norm() } else { V3::Y };
            for i in 0..=ribs {
                let x = i as f32 / ribs as f32 * 2.0 - 1.0;
                // Broad cordate leaves rise gently from the midrib then arch softly downward
                // at their margins so hanging shoulders never jut up like stiff folded corners.
                let fold_y = if cordate {
                    (0.55 * (PI * x.abs()).sin() - 0.55 * x * x) * w * self.fold
                } else {
                    x.abs() * w * self.fold
                };
                let wave_y = self.wave * w * x * x * (s * 14.0 + phase + x).sin() * if cordate { (PI * s).sin().max(0.0) } else { 1.0 };
                let up = fold_y + wave_y;
                let back = if cordate { -back_env * (0.5 - 0.5 * (PI * x).cos()) } else { 0.0 };
                let pt = c + v3(x * w * (1.0 - 0.25 * self.fold), 0.0, 0.0) + up_dir * (up + x * w * twist * s) + tang * back;
                m.p.push(pt);
                m.n.push(up_dir);
                m.uv.push(mark(mark_of, x * 0.5 + 0.5, s));
            }
            if k > 0 {
                let row = ribs + 1;
                let (a, b) = ((k as u32 - 1) * row, k as u32 * row);
                for i in 0..ribs {
                    m.tri.push([a + i, b + i, a + i + 1]);
                    m.tri.push([a + i + 1, b + i, b + i + 1]);
                }
            }
        }
        if self.stalk > 0.0 {
            if cordate {
                // Visible arched 3D petiole rising gently from the main stem into the leaf base.
                let steps = if self.seg >= 6 { 4usize } else { 2usize };
                let sides = if self.seg >= 6 { 5usize } else { 3usize };
                let r0 = (0.017 * self.length).max(0.18);
                let r1 = (0.011 * self.length).max(0.12);
                let mut prev: Option<u32> = None;
                for k in 0..=steps {
                    let u = k as f32 / steps as f32;
                    let arch = 4.0 * u * (1.0 - u) * 0.08 * self.stalk;
                    let ctr = foot * u + v3(0.0, arch, 0.0);
                    let rad = r0 + (r1 - r0) * u;
                    let dir = (foot + v3(0.0, (1.0 - 2.0 * u) * 0.32 * self.stalk, 0.0)).norm();
                    let side_v = V3::X;
                    let up_v = dir.cross(side_v).norm();
                    let ring = m.p.len() as u32;
                    for j in 0..sides {
                        let a = TAU * j as f32 / sides as f32;
                        let n = side_v * a.cos() + up_v * a.sin();
                        m.push(ctr + n * rad, n, mark(mark_of, 0.5, 0.0));
                    }
                    if let Some(p0) = prev {
                        let s = sides as u32;
                        for j in 0..s {
                            let j1 = (j + 1) % s;
                            m.tri.push([p0 + j, p0 + j1, ring + j]);
                            m.tri.push([p0 + j1, ring + j1, ring + j]);
                        }
                    }
                    prev = Some(ring);
                }
            } else {
                let w = 0.012 * self.length + 0.01;
                let base = m.p.len() as u32;
                for (x, z) in [(-w, 0.0), (w, 0.0), (-w, self.stalk), (w, self.stalk)] {
                    m.p.push(v3(x, 0.0, z));
                    m.n.push(V3::Y);
                    m.uv.push(mark(mark_of, 0.5, 0.0));
                }
                m.tri.push([base, base + 2, base + 1]);
                m.tri.push([base + 1, base + 2, base + 3]);
            }
        }
        m.smooth(1.2);
        let tip = *spine.last().unwrap_or(&foot);
        if tip.len() > 1e-3 {
            m.springs = Arc::new(vec![Spring { on: None, at: V3::ZERO, dir: tip.norm(), len: tip.len(), soft: 0.65, flutter: 0.6, corners: 0..m.p.len() as u32 }]);
        }
        m
    }
}

/// Stiff hairs that stand off a stem, a bud or a brush on all sides.
pub struct Bristles {
    pub count: usize,
    pub long: f32,
    pub width: f32,
    pub seed: u32,
}

impl Bristles {
    /// Hairs all over the round body of varying radius along `path`.
    pub fn mesh(&self, path: &[(V3, f32)]) -> Mesh {
        let mut m = Mesh::default();
        let mut r = Rng::new(self.seed);
        let mut ends = vec![0.0f32];
        for w in path.windows(2) {
            ends.push(ends[ends.len() - 1] + (w[1].0 - w[0].0).len());
        }
        let all = ends[ends.len() - 1];
        for i in 0..self.count {
            let at = all * (i as f32 + r.f()) / self.count as f32;
            let k = ends.partition_point(|e| *e <= at).clamp(1, path.len() - 1);
            let ((a, wide), (b, narrow)) = (path[k - 1], path[k]);
            let t = ((at - ends[k - 1]) / (ends[k] - ends[k - 1]).max(1e-6)).min(1.0);
            let along = (b - a).norm();
            let (u, v) = along.basis();
            let (sn, cs) = r.range(0.0, TAU).sin_cos();
            let out = u * cs + v * sn;
            let foot = a + (b - a) * t + out * (0.9 * (wide + (narrow - wide) * t));
            let dir = (out + along * (0.25 * r.gauss()) + (v * cs - u * sn) * (0.2 * r.gauss())).norm();
            let side = dir.cross(along).norm() * r.range(0.4, 1.0) + along * r.range(-0.8, 0.8);
            let (tip, half) = (foot + dir * (self.long * r.range(0.6, 1.1)), side.norm() * (0.5 * self.width));
            let (n, who, base) = (dir.cross(half).norm(), r.f(), m.p.len() as u32);
            for (p, x, s) in [(foot - half, 0.0, 0.0), (foot + half, 1.0, 0.0), (tip, 0.5, 1.0)] {
                m.p.push(p);
                m.n.push(n);
                m.uv.push(mark(who, x, s));
            }
            m.tri.push([base, base + 1, base + 2]);
        }
        m
    }
}

/// Leaves that fell on the ground, dry and curled.
pub struct Fallen {
    pub count: usize,
    /// Radius of the patch they cover, how high they pile up.
    pub radius: f32,
    pub deep: f32,
    /// Length of a leaf, and its width relative to that.
    pub length: f32,
    pub slim: f32,
    /// Beyond 1 their outline has fewer corners.
    pub coarse: f32,
    pub seed: u32,
}

impl Fallen {
    pub fn mesh(&self) -> Mesh {
        let mut m = Mesh::default();
        let mut r = Rng::new(self.seed);
        for _ in 0..self.count {
            self.one(&mut m, &mut r);
        }
        m
    }

    fn one(&self, m: &mut Mesh, r: &mut Rng) {
        let (d, a) = (self.radius * r.f().sqrt(), r.range(0.0, TAU));
        // Most lie flat, some lean on others or stand on edge.
        let askew = if r.f() < 0.35 { 0.9 } else { 0.24 };
        let up = (V3::Y + v3(r.gauss(), 0.0, r.gauss()) * askew).norm();
        let along = {
            let b = r.range(0.0, TAU);
            let flat = v3(b.cos(), 0.0, b.sin());
            (flat - up * flat.dot(up)).norm()
        };
        let side = along.cross(up);
        let len = self.length * r.range(0.6, 1.2);
        let w = 0.5 * self.slim * len * r.range(0.75, 1.15);
        // Dry leaves roll in from the sides and bend along the midrib.
        let (roll, bend) = (1.2 * r.f().powi(2), r.range(-0.3, 0.7));
        let who = r.f();
        let base = m.p.len() as u32;
        let near = [(0.0, 0.08), (0.12, 0.50), (0.30, 0.90), (0.50, 1.0), (0.70, 0.80), (0.87, 0.42), (1.0, 0.03)];
        let rows = if self.coarse <= 1.0 { &near[..] } else { &[(0.0, 0.12), (0.28, 0.85), (0.62, 0.8), (1.0, 0.05)] };
        for &(s, wide) in rows {
            let q = s - 0.45;
            let c = along * (q * len) + up * (bend * q * q * len);
            for x in [-1.0f32, 0.0, 1.0] {
                m.p.push(c + side * (x * wide * w * (1.0 - 0.3 * roll)) + up * (roll * x.abs() * wide * w * 0.8));
                m.n.push((up - side * (0.7 * roll * x) - along * (2.0 * bend * q)).norm());
                m.uv.push(mark(who, 0.5 + 0.5 * x, s));
            }
        }
        for k in 0..rows.len() as u32 - 1 {
            for i in 0..2 {
                let a = base + k * 3 + i;
                m.tri.push([a, a + 1, a + 3]);
                m.tri.push([a + 1, a + 4, a + 3]);
            }
        }
        // It lies on what fell before it.
        let low = m.p[base as usize..].iter().fold(f32::MAX, |l, p| l.min(p.y));
        let at = v3(d * a.cos(), self.deep * r.f().powi(2) - low, d * a.sin());
        m.p[base as usize..].iter_mut().for_each(|p| *p += at);
    }
}

/// Leaves made of many leaflets along a midrib, springing from one spot:
/// ferns, palms, ash, acacia.
pub struct Fronds {
    pub count: usize,
    pub length: f32,
    /// Across the leaflets of both sides where they are longest, and where
    /// along the frond that is.
    pub width: f32,
    pub widest: f32,
    /// Leaflets on each side, and how wide they are relative to their length.
    pub pairs: usize,
    pub slim: f32,
    /// Lobes on each side of a leaflet, for ferns.
    pub lobes: usize,
    /// Mean angle from upright at the foot, how far it varies among fronds,
    /// and the further bending up to the tip, degrees.
    pub lean: f32,
    pub vary: f32,
    pub curl: f32,
    /// Degrees by which leaflets hang below the plane of the frond.
    pub droop: f32,
    /// Share of the midrib without leaflets.
    pub bare: f32,
    pub seed: u32,
}

impl Fronds {
    pub fn mesh(&self) -> Mesh {
        let mut m = Mesh::default();
        let mut r = Rng::new(self.seed);
        let first = r.range(0.0, TAU);
        for k in 0..self.count {
            // The youngest stand upright in the middle.
            let age = (k as f32 + r.f()) / self.count as f32;
            let lean = (self.lean + self.vary * (2.0 * age - 1.0)).to_radians();
            let around = first + k as f32 * 2.399_963 + 0.3 * r.gauss();
            self.frond(&mut m, &mut r, around, lean, 0.75 + 0.25 * age.sqrt());
            if m.is_full() {
                break;
            }
        }
        m
    }

    fn frond(&self, m: &mut Mesh, r: &mut Rng, around: f32, lean: f32, size: f32) {
        let out = v3(around.cos(), 0.0, around.sin());
        let len = self.length * size * r.range(0.85, 1.12);
        let curl = (self.curl * r.range(0.6, 1.4)).to_radians();
        let (twist, who) = (0.35 * r.gauss(), r.f());
        let steps = self.pairs.max(4);
        let rib = 0.006 * self.length;
        let mut p = V3::ZERO;
        let mut row = None;
        for k in 0..=steps {
            let s = k as f32 / steps as f32;
            let a = lean + curl * s.powf(1.4);
            let along = out * a.sin() + V3::Y * a.cos();
            p += along * (len / steps as f32);
            let level = v3(-out.z, 0.0, out.x);
            let up = level.cross(along) * -1.0;
            let (sn, cs) = (twist * s).sin_cos();
            let (side, up) = (level * cs + up * sn, up * cs - level * sn);
            // The midrib is a ridge of two strips.
            let w = rib * (1.0 - 0.85 * s);
            let base = m.p.len() as u32;
            for (x, h) in [(-1.0, 0.0), (0.0, 0.6), (1.0, 0.0)] {
                m.p.push(p + side * (x * w) + up * (h * w));
                m.n.push((up + side * (0.7 * x)).norm());
                m.uv.push(mark(who, 0.5, s));
            }
            if let Some(a) = row.replace(base) {
                for i in 0..2 {
                    m.tri.push([a + i, a + i + 1, base + i]);
                    m.tri.push([a + i + 1, base + i + 1, base + i]);
                }
            }
            let q = (s - self.bare) / (1.0 - self.bare).max(1e-3);
            if q <= 0.0 {
                continue;
            }
            let w = self.widest.clamp(0.05, 0.95);
            let k = if q < w { 0.35 + 0.65 * (q / w).sqrt() } else { 1.0 - ((q - w) / (1.0 - w)).powf(1.6) };
            let long = 0.5 * self.width * size * k.max(0.05);
            for hand in [-1.0, 1.0] {
                // Leaflets point forward, more so towards the tip.
                let f = 0.25 + 0.75 * q * q + 0.12 * r.gauss();
                let d = (side * hand + along * f).norm();
                let drop = (self.droop * r.range(0.6, 1.4)).to_radians();
                let d = (d * drop.cos() - up * drop.sin()).norm();
                self.leaflet(m, p, d, up, long * r.range(0.85, 1.1), hand, mark(who, 0.0, 0.0)[0].floor());
            }
        }
    }

    /// One leaflet from `p` along `d`; its tip bends down with its weight.
    #[allow(clippy::too_many_arguments)]
    fn leaflet(&self, m: &mut Mesh, p: V3, d: V3, up: V3, len: f32, hand: f32, who: f32) {
        let side = d.cross(up).norm() * hand;
        let up = side.cross(d) * hand;
        let w = 0.5 * self.slim * len;
        let sag = 0.25 * len * (self.droop / 45.0 + 0.2);
        let spine = |s: f32| p + d * (s * len) - V3::Y * (sag * s * s);
        let mut tri = |q: [V3; 3], s: [f32; 3], x: [f32; 3]| {
            let base = m.p.len() as u32;
            for k in 0..3 {
                m.p.push(q[k]);
                m.n.push((up - side * (0.3 * (x[k] - 0.5))).norm());
                m.uv.push([who + 0.02 + 0.96 * x[k], s[k]]);
            }
            let n = (q[1] - q[0]).cross(q[2] - q[0]);
            m.tri.push(if n.dot(up) > 0.0 { [base, base + 1, base + 2] } else { [base, base + 2, base + 1] });
        };
        if self.lobes == 0 {
            // A narrow blade in two pieces, creased along the middle.
            let (a, b, c) = (spine(0.0), spine(0.45), spine(1.0));
            for x in [-1.0, 1.0] {
                let e = b + side * (x * w) + up * (0.25 * w);
                let u = 0.5 + 0.5 * x;
                tri([a, b, e], [0.0, 0.45, 0.45], [0.5, 0.5, u]);
                tri([b, c, e], [0.45, 1.0, 0.45], [0.5, 0.5, u]);
            }
            return;
        }
        for k in 0..self.lobes {
            let (s0, s1) = (k as f32 / self.lobes as f32, (k as f32 + 1.0) / self.lobes as f32);
            let (a, b) = (spine(s0), spine(s1));
            let wide = w * (1.0 - s0 * s0).max(0.08);
            for x in [-1.0, 1.0] {
                let tip = a + (b - a) * 0.95 + side * (x * wide) - up * (0.12 * wide);
                let u = 0.5 + 0.5 * x;
                tri([a, b, tip], [s0, s1, s1], [0.5, 0.5, u]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_marked_and_normals_agree_with_faces() {
        let c = Clump { count: 40, radius: 2.0, height: 12.0, width: 0.4, lean: 15.0, curl: 40.0, fold: 0.3, seg: 5, seed: 7 };
        let l = Leaf {
            length: 8.0,
            width: 4.0,
            widest: 0.4,
            tip: 0.7,
            lobes: 0.0,
            depth: 0.0,
            teeth: 12.0,
            fold: 0.2,
            droop: 30.0,
            wave: 0.1,
            heart: 0.0,
            stalk: 2.0,
            seg: 14,
            seed: 3,
        };
        let cordate = Leaf { length: 24.0, width: 20.0, widest: 0.28, heart: 0.9, stalk: 6.0, ..l };
        let cm = cordate.mesh();
        assert!(cm.bounds().lo.z < 0.5 && cm.bounds().hi.y > 0.5, "arched 3D petiole leaves origin cleanly: {:?}", cm.bounds());
        // Base row (s = 0) and tip row (s = 1) both converge smoothly without blunt cut edges.
        let base_span = cm.p.iter().zip(&cm.uv).filter(|(_, u)| u[1] < 1e-4).map(|(p, _)| p.x.abs()).fold(0.0f32, f32::max);
        let tip_span = cm.p.iter().zip(&cm.uv).filter(|(_, u)| u[1] > 0.999).map(|(p, _)| p.x.abs()).fold(0.0f32, f32::max);
        assert!(base_span < 0.5 && tip_span < 0.2, "cordate base/tip must converge smoothly, got base={base_span} tip={tip_span}");
        assert_eq!(cm.springs.len(), 1);
        for m in [c.mesh(), l.mesh(), cm] {
            assert!(m.tri.len() > 100);
            for t in 0..m.tri.len() {
                let f = m.face_normal(t, 0.0);
                let marks = m.tri[t].map(|i| m.uv[i as usize][0].floor());
                assert!(marks[0] == marks[1] && marks[1] == marks[2]);
                if f.len() > 1e-4 {
                    assert!(m.tri[t].iter().all(|&i| m.n[i as usize].dot(f) > 0.0), "triangle {t}");
                }
            }
        }
        // The tallest blade stays below the asked height and most reach half.
        let top = c.mesh().bounds().hi.y;
        assert!(top < 13.3 && top > 6.0, "{top}");
    }
}
