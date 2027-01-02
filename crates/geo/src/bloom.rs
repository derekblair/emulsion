//! Flower heads: petals in rings or in a spiral around a heart, from the rays
//! of a daisy to the nested bowls of a rose.

use crate::plants::mark;
use crate::{Mesh, Spring};
use em_base::hash::Rng;
use em_base::{v3, V3};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// Petals stand on the origin, which is the top of the stem.
pub struct Bloom {
    pub count: usize,
    /// Length of the outermost petals, and of the innermost relative to it.
    pub length: f32,
    pub inner: f32,
    /// Greatest width, how far along the petal that is (0 to 1), and the
    /// width of its foot relative to it.
    pub width: f32,
    pub widest: f32,
    pub foot: f32,
    /// How far the end is drawn out (0 round, 1 pointed) and how deep it is
    /// notched, relative to the length.
    pub tip: f32,
    pub notch: f32,
    /// Radius of the heart around which they grow.
    pub core: f32,
    /// Angle from upright at which the outermost and the innermost petals
    /// leave the heart, degrees.
    pub open: f32,
    pub closed: f32,
    /// Degrees by which they leave the heart flatter than that, until a
    /// quarter of their length has come upright: the round foot of a cup.
    pub seat: f32,
    /// Bending on the way to the tip, outwards if positive, and that of the
    /// rim alone, degrees.
    pub curl: f32,
    pub lip: f32,
    /// Degrees by which each side is bent up, besides following the round of
    /// the flower.
    pub cup: f32,
    /// Undulation of the rim, and depth of the folds that a petal keeps from
    /// being packed in its bud, relative to the width.
    pub wave: f32,
    pub crumple: f32,
    /// Depth of the channel along the middle, relative to the width, and
    /// degrees by which they turn about their own length on the way to the
    /// tip, to either side: broad leaves.
    pub fold: f32,
    pub twist: f32,
    /// Degrees by which some have come loose and lean out more than the rest.
    pub loose: f32,
    /// Depth of lengthwise twin furrows relative to the width, sideways sweep
    /// in degrees, and share of petals that fold sharply or split at the tip.
    pub furrow: f32,
    pub sweep: f32,
    pub torn: f32,
    /// Petals to a ring; 0 sets them in a spiral, as most flowers do that
    /// have many.
    pub ring: usize,
    /// Steps along a petal.
    pub seg: usize,
    pub seed: u32,
}

/// Petals side by side in a spiral are this far apart, radians.
const GOLDEN: f32 = 2.399_963;
/// How much a petal gives way to the wind, relative to a leaf on its stalk.
const SOFT: f32 = 0.3;

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Creases every which way, but most of them along the petal: sums of waves
/// that break at their crests, the narrower the lower.
struct Folds([[f32; 4]; 9]);

impl Folds {
    fn new(seed: u32) -> Folds {
        let mut r = Rng::new(seed);
        Folds(std::array::from_fn(|j| {
            let many = 2.2 * em_base::power(1.36, j as i32);
            let slant = r.range(-0.9, 0.9);
            [many * slant.cos(), many * slant.sin() * 1.3, r.range(0.0, PI), many.powf(-0.8)]
        }))
    }

    /// Height at `x` across, from -1 to 1, and `s` along the petal.
    fn at(&self, x: f32, s: f32) -> f32 {
        self.0.iter().map(|[a, b, p, high]| high * (2.0 / PI - (a * x + b * s + p).sin().abs())).sum()
    }
}

impl Bloom {
    pub fn mesh(&self) -> Mesh {
        let mut m = Mesh::default();
        let mut r = Rng::new(self.seed);
        let first = r.range(0.0, TAU);
        let rings = if self.ring > 0 { self.count.div_ceil(self.ring) } else { self.count };
        // The middle lines of all petals, and where each ends among the
        // triangles.
        let mut petals = vec![];
        for k in 0..self.count {
            let (level, around) = match self.ring {
                0 => (k, k as f32 * GOLDEN),
                n => (k / n, ((k % n) as f32 + 0.5 * (k / n) as f32) * TAU / n as f32),
            };
            // From the innermost, 0, to the outermost, 1.
            let q = if rings > 1 { level as f32 / (rings - 1) as f32 } else { 1.0 };
            let gap = TAU / self.count.min(if self.ring > 0 { self.ring } else { 12 }) as f32;
            let around = first + around + 0.09 * gap * r.gauss();
            let spine = self.petal(&mut m, &mut r, around, q);
            petals.push((spine, m.tri.len()));
        }
        m.smooth(1.3);
        m.springs = Arc::new(springs(&m, &petals));
        m
    }

    /// Half width at `s` along the petal, relative to the greatest.
    fn outline(&self, s: f32) -> f32 {
        let w = self.widest.clamp(0.1, 0.95);
        let k = if s < w { s / w } else { (1.0 - s) / (1.0 - w) };
        let round = (1.0 - (1.0 - k).powi(2)).max(0.0).sqrt();
        if s < w {
            lerp(self.foot, 1.0, round)
        } else {
            lerp(round, k * k * (3.0 - 2.0 * k), self.tip).max(0.01)
        }
    }

    /// Tells where the petal begins and ends.
    fn petal(&self, m: &mut Mesh, r: &mut Rng, around: f32, q: f32) -> [V3; 2] {
        let out = v3(around.cos(), 0.0, around.sin());
        let side = v3(-out.z, 0.0, out.x);
        let size = lerp(self.inner, 1.0, q);
        let len = self.length * size * r.range(0.9, 1.08);
        let half = 0.5 * self.width * size * r.range(0.9, 1.08);
        // The young ones in the middle stay closed for long.
        let lean = lerp(self.closed, self.open, q.powf(1.4)) + 3.5 * r.gauss();
        let curl = (self.curl * r.range(0.75, 1.25)).to_radians();
        let lip = (self.lip * lerp(0.3, 1.0, q) * r.range(0.5, 1.5)).to_radians();
        let cup = (self.cup * r.range(0.7, 1.3)).to_radians();
        let seat = self.seat.to_radians();
        let (phase, skew) = ([r.range(0.0, TAU), r.range(0.0, TAU)], 0.12 * r.gauss());
        let who = r.f();
        // Drawn only if asked for: all others stay as they are.
        let mut some = |by: f32, draw: fn(&mut Rng) -> f32| if by == 0.0 { 0.0 } else { by * draw(r) };
        let lean = (lean + some(self.loose, |r| r.f().powi(4))).to_radians();
        let turned = some(self.twist, Rng::gauss).to_radians();
        let swept = some(self.sweep, Rng::gauss).to_radians();
        let (furrow_k, fold_phase, tip_curl) = if self.furrow == 0.0 {
            (0.0, 0.0, 0.0)
        } else {
            (self.furrow * r.range(0.75, 1.35), r.range(0.0, TAU), r.gauss() * 0.42)
        };
        let (cleft_x, cleft_depth, roll_side, roll_amt, nick_side, nick_s, nick_depth) = if self.torn == 0.0 {
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
        } else {
            let pick = r.f();
            let (cx, cd, rs, ra) = if pick < self.torn * 0.42 {
                (r.range(-0.35, 0.35), r.range(0.08, 0.22), 0.0, 0.0)
            } else if pick < self.torn * 0.85 {
                (0.0, 0.0, if r.f() < 0.5 { -1.0 } else { 1.0 }, r.range(0.30, 0.68))
            } else {
                (0.0, 0.0, 0.0, 0.0)
            };
            // Subtle edge nick or ragged tip tear on a share of petals.
            let (ns, npos, nd) = if r.f() < self.torn * 0.55 {
                (if r.f() < 0.5 { -1.0 } else { 1.0 }, r.range(0.62, 0.90), r.range(0.16, 0.34))
            } else {
                (0.0, 0.0, 0.0)
            };
            (cx, cd, rs, ra, ns, npos, nd)
        };
        // Folds and furrows want enough strips across the width to hold their grooves.
        let square = if self.crumple > 0.0 { (self.width / self.length).max(1.0) * 1.4 } else { 1.0 };
        let ribs = ((self.seg as f32 * square * 2.0 / 3.0) as usize).clamp(2, 48) as u32;
        let ribs = if self.furrow > 0.0 { ribs.max(((self.seg as f32 * 0.9) as u32).clamp(2, 16)) } else { ribs };
        // A channel has its bottom in the middle.
        let ribs = if self.fold == 0.0 && self.furrow == 0.0 { ribs } else { ribs + ribs % 2 };
        let folds = Folds::new(self.seed ^ m.p.len() as u32);
        let base = m.p.len() as u32;
        // Inner petals stand a little higher and closer to the middle.
        let mut c = out * (self.core * lerp(0.82, 1.0, q)) - V3::Y * (0.015 * len * q);
        let foot = c;
        let mut before = 0.0;
        for k in 0..=self.seg {
            // Closer steps where the end rounds off, and a round foot.
            let u = k as f32 / self.seg as f32;
            let s = if seat == 0.0 { 1.0 - (1.0 - u).powf(1.5) } else { lerp(u, u * u * (3.0 - 2.0 * u), 0.6) };
            let tip_hook = tip_curl * ((s - 0.62).max(0.0) / 0.38).powi(2);
            let a = lean + seat * (1.0 - s / 0.25).max(0.0).powi(2) + curl * s.powf(1.3) + lip * ((s - 0.55).max(0.0) / 0.45).powi(2) + tip_hook;
            let (up, away) = (a.cos(), a.sin());
            let along0 = out * away + V3::Y * up;
            let (bsn, bcs) = (swept * s).sin_cos();
            let along = along0 * bcs + side * bsn;
            let side_s = side * bcs - along0 * bsn;
            c += along * (len * (s - before));
            before = s;
            // Towards the middle of the flower.
            let face = V3::Y * away - out * up;
            let (sn, cs) = (turned * s).sin_cos();
            let (side, face) = (side_s * cs + face * sn, face * cs - side_s * sn);
            let w = half * self.outline(s);
            // What stands upright follows the round of the flower.
            let round = w * up.max(0.0) / c.dot(out).max(0.15 * w);
            let bend = (round + cup * (PI * s.min(0.5)).sin()).clamp(-2.6, 2.6);
            let limp = self.wave * half * s * s;
            let packed = self.crumple * half * (s * 3.0).min(1.0);
            let furrow_env = if furrow_k > 0.0 { (PI * s).sin().max(0.0).powf(0.55) } else { 0.0 };
            // At a round foot they lie around the heart like tiles.
            let far = c.dot(out).max(1e-3);
            let laid = if seat == 0.0 { 0.0 } else { (1.0 - up).max(0.0) * (1.0 - s / 0.35).max(0.0) / far };
            for i in 0..=ribs {
                let x = i as f32 / ribs as f32 * 2.0 - 1.0;
                let (across, rise) = if bend.abs() > 1e-3 {
                    ((x * bend).sin() / bend, (1.0 - (x * bend).cos()) / bend)
                } else {
                    (x, 0.0)
                };
                let crumple = (x * 4.1 + s * 5.0 + phase[0]).sin() * 0.6 + (x * 9.7 - s * 8.0 + phase[1]).sin() * 0.4;
                let cleft = if cleft_depth > 0.0 {
                    cleft_depth * len * s.powi(5) * (-((x - cleft_x) / 0.22).powi(2)).exp()
                } else {
                    0.0
                };
                let short = self.notch * len * s.powi(6) * (1.0 - x.abs()).powi(2) + cleft;
                // One or two soft broad longitudinal folds plus twin primary ridges.
                let pleat = if furrow_k > 0.0 {
                    let soft_fold = (PI * 1.45 * x + fold_phase).cos() * 0.55 + (TAU * x).cos() * 0.45;
                    furrow_k * w * furrow_env * (soft_fold * 0.78 + (2.0 * TAU * x).cos() * 0.22)
                } else {
                    0.0
                };
                let margin_fold = if roll_amt > 0.0 {
                    let edge = ((x * roll_side - 0.12) / 0.88).max(0.0);
                    roll_amt * w * edge * edge * s.powf(0.85)
                } else {
                    0.0
                };
                // Edge tear/nick bites inward on one side near the outer third.
                let nick = if nick_depth > 0.0 && x * nick_side > 0.45 {
                    let edge = ((x * nick_side - 0.45) / 0.55).clamp(0.0, 1.0);
                    nick_depth * edge * edge * (-((s - nick_s) / 0.09).powi(2)).exp()
                } else {
                    0.0
                };
                let turn = across * w * laid;
                let across = across * if turn.abs() > 1e-3 { turn.sin() / turn } else { 1.0 };
                let p = c - out * (far * (1.0 - turn.cos())) + side * (across * w * (1.0 - nick - 0.35 * margin_fold / w.max(1e-4)))
                    + face * (rise * w + limp * crumple * (0.35 + 0.65 * x * x) + packed * folds.at(x, s) + (skew * x * s + self.fold * x.abs()) * w + pleat + margin_fold)
                    - along * short;
                m.p.push(p);
                m.n.push(face);
                m.uv.push(mark(who, 0.5 + 0.5 * x, s));
            }
            if k > 0 {
                let row = ribs + 1;
                let (a, b) = (base + (k as u32 - 1) * row, base + k as u32 * row);
                for i in 0..ribs {
                    m.tri.push([a + i, b + i, a + i + 1]);
                    m.tri.push([a + i + 1, b + i, b + i + 1]);
                }
            }
        }
        [foot, c]
    }
}

/// Every petal trembles by itself on the heart, which holds it.
fn springs(m: &Mesh, petals: &[([V3; 2], usize)]) -> Vec<Spring> {
    let mut first = 0;
    let spring = |&([at, tip], last): &([V3; 2], usize)| {
        let corners = m.tri[first..last].iter().flatten();
        let (lo, hi) = corners.fold((u32::MAX, 0), |(lo, hi), &i| (lo.min(i), hi.max(i + 1)));
        first = last;
        let way = tip - at;
        Spring { on: None, at, dir: way.norm(), len: way.len(), soft: SOFT, flutter: 0.6, corners: lo..hi }
    };
    petals.iter().map(spring).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROSE: Bloom = Bloom {
        count: 24,
        length: 4.0,
        inner: 0.5,
        width: 4.0,
        widest: 0.65,
        foot: 0.3,
        tip: 0.2,
        notch: 0.0,
        core: 0.4,
        open: 70.0,
        closed: 4.0,
        seat: 0.0,
        curl: -30.0,
        lip: 60.0,
        cup: 10.0,
        wave: 0.05,
        crumple: 0.0,
        fold: 0.0,
        twist: 0.0,
        loose: 0.0,
        furrow: 0.0,
        sweep: 0.0,
        torn: 0.0,
        ring: 0,
        seg: 12,
        seed: 5,
    };

    #[test]
    fn petals_face_the_middle_and_are_marked() {
        let m = ROSE.mesh();
        assert!(m.tri.len() > 24 * 100);
        for t in 0..m.tri.len() {
            let f = m.face_normal(t, 0.0);
            let marks = m.tri[t].map(|i| m.uv[i as usize][0].floor());
            assert!(marks[0] == marks[1] && marks[1] == marks[2]);
            if f.len() > 1e-4 {
                assert!(m.tri[t].iter().all(|&i| m.n[i as usize].dot(f) > 0.0), "triangle {t}");
            }
        }
        // As wide as petals that lean out this far can be, and no higher
        // than the longest is long.
        let b = m.bounds();
        assert!(b.size().x > 5.0 && b.size().x < 9.5 && b.hi.y < 4.4, "{b:?}");
    }

    #[test]
    fn every_petal_is_held_at_the_heart() {
        let m = ROSE.mesh();
        assert_eq!(m.springs.len(), ROSE.count);
        // One by one they have all the corners there are.
        assert!(m.springs.windows(2).all(|w| w[0].corners.end == w[1].corners.start));
        assert_eq!((m.springs[0].corners.start, m.springs[23].corners.end as usize), (0, m.p.len()));
        for s in m.springs.iter() {
            let away = |i: u32| (m.p[i as usize] - s.at).len();
            let (near, far) = s.corners.clone().map(away).fold((9.0f32, 0.0f32), |(n, f), d| (n.min(d), f.max(d)));
            assert!(near < 1e-3 && far < 1.7 * s.len, "{near} {far} {s:?}");
        }
    }

    #[test]
    fn upright_petals_follow_the_round_of_the_flower() {
        let tube = Bloom { count: 6, ring: 6, core: 2.0, open: 0.0, curl: 0.0, lip: 0.0, cup: 0.0, wave: 0.0, ..ROSE };
        let m = tube.mesh();
        // Each leans a few degrees its own way.
        for p in &m.p {
            assert!((p.x.hypot(p.z) - 2.0).abs() < 0.1 + 0.2 * p.y.max(0.0), "{p:?}");
        }
    }

    #[test]
    fn furrowed_swept_petals_stay_attached_and_grooved() {
        let ray = Bloom {
            count: 36,
            length: 9.0,
            inner: 0.94,
            width: 2.4,
            widest: 0.44,
            foot: 0.30,
            tip: 0.65,
            core: 7.5,
            open: 90.0,
            closed: 78.0,
            curl: 12.0,
            lip: 16.0,
            cup: 14.0,
            wave: 0.08,
            twist: 24.0,
            furrow: 0.09,
            sweep: 14.0,
            torn: 0.30,
            ring: 18,
            seg: 14,
            ..ROSE
        };
        let m = ray.mesh();
        assert_eq!(m.springs.len(), 36);
        // Every vertex stays finite and within the flower envelope.
        assert!(m.p.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()));
        let b = m.bounds();
        assert!(b.size().x > 26.0 && b.size().x < 40.0, "{b:?}");
    }
}
