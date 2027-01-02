//! Trees that grow from a few numbers.
//!
//! A trunk, or the stems it forks into, carries limbs; those carry twigs, and
//! twigs carry sprigs of leaves or needles. Below the crown are the stubs of
//! branches that got no light, and roots that run out over the ground. Limbs grow until they reach the
//! outline of the crown, so its shape is given and everything inside follows.
//! Bark is material slot 0, leaves are slot 1.

use crate::plants::mark;
use crate::{Mesh, Spring};
use em_base::hash::Rng;
use em_base::{v3, V3};
use std::f32::consts::TAU;
use std::sync::Arc;

pub struct Tree {
    pub height: f32,
    /// Radius of the trunk above its foot.
    pub radius: f32,
    /// Share of the height below the crown.
    pub bare: f32,
    /// Width of the crown relative to the height, and where it is widest:
    /// near 0 at its foot like a spruce, near 1 at its top like a stone pine.
    pub spread: f32,
    pub widest: f32,
    /// Stems the trunk splits into where the crown begins.
    pub forks: usize,
    /// Dead branches on the trunk below the crown, most of them broken off.
    pub stubs: usize,
    /// Share of them that still have their twigs, and how stout the others are.
    pub whole: f32,
    pub stout: f32,
    /// Roots that come to light around the foot.
    pub roots: usize,
    /// Limbs of the whole tree, twigs of a long limb, sprigs of a long twig,
    /// leaves of a sprig. Without limbs it is a dead trunk whose top has
    /// broken off.
    pub limbs: usize,
    pub twigs: usize,
    pub sprigs: usize,
    pub leaves: usize,
    /// Degrees between trunk and limbs at the foot of the crown, less above.
    pub angle: f32,
    /// How much limbs turn up towards their ends, and sprigs hang down.
    pub lift: f32,
    pub hang: f32,
    /// How crooked everything grows, 0 to 1.
    pub gnarl: f32,
    /// Length of a leaf, and its width relative to that.
    pub leaf: f32,
    pub slim: f32,
    pub foliage: Foliage,
    /// Built from leaves this many times larger, and fewer of everything. From a
    /// half down its leaves have an outline and a curve that can be looked at.
    pub coarse: f32,
    pub seed: u32,
}

/// What sprigs carry.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Foliage {
    Leaves,
    /// Bundles of long needles around the sprig, as on pines.
    Tufts,
    /// Short needles in a row on both sides, as on firs.
    Combs,
}

/// A piece of wood about to grow.
#[derive(Clone)]
struct Shoot {
    /// What it grows on, by its number among the springs; none for a trunk
    /// and its roots.
    on: Option<u32>,
    p: V3,
    dir: V3,
    len: f32,
    r: f32,
    /// Radius of its end relative to its beginning.
    tip: f32,
    /// 0 for stems, 1 limbs, 2 twigs, 3 sprigs.
    order: usize,
    /// Share of its length before the first branch.
    bare: f32,
    /// How much of its beginning is inside of what carries it, cm.
    hidden: f32,
    /// How many shoots of a tree that is not coarse it stands for.
    many: f32,
    end: End,
    /// It carries no leaves any more.
    dead: bool,
    /// Roots go down into the ground, all others up to the light.
    root: bool,
}

/// How a piece of wood ends.
#[derive(Copy, Clone, PartialEq)]
enum End {
    /// Others go on from there, or it is too thin to tell.
    Open,
    /// Between the stems of a fork.
    Round,
    /// In splinters.
    Broken,
}

/// Place, direction and radius along a grown shoot.
type Joint = (V3, V3, f32);

/// How far wood is from being round: a trunk stands on its roots, a branch
/// widens into what carries it, and all of it has grown unevenly.
struct Girth {
    /// How many roots, and where the first of them is; none for a branch.
    roots: Option<(f32, f32)>,
    /// Where it comes to light, cm from its beginning, and its radius there.
    from: f32,
    r: f32,
    /// Waves around and along it: how many around, radians per cm, phase,
    /// height relative to the radius.
    lumps: Vec<[f32; 4]>,
}

impl Girth {
    fn new(s: &Shoot, from: f32, r: &mut Rng) -> Girth {
        let roots = (s.p == V3::ZERO).then(|| (4.0 + (r.f() * 3.99).floor(), r.f() * TAU));
        // Those of twigs nobody sees.
        let lumps = (0..[8, 4, 0, 0][s.order]).map(|j| {
            let many = 1.0 + (j as f32 * 1.4 + 2.0 * r.f()).floor();
            // Longer than they are wide.
            let along = many / s.r.max(1.0) * r.range(0.15, 0.6) * if r.f() < 0.5 { 1.0 } else { -1.0 };
            [many, along, r.f() * TAU, 0.032 / many.sqrt()]
        });
        let lumps = lumps.collect();
        Girth { roots, from, r: s.r, lumps }
    }

    /// Radius relative to that of a round one, in direction `a` around it and
    /// `far` cm along it.
    fn at(&self, a: f32, far: f32) -> f32 {
        let up = (far - self.from).max(-0.4 * self.r) / self.r;
        let foot = match self.roots {
            Some((n, first)) => {
                let ridge = (0.5 + 0.5 * (n * (a - first) + 0.7 * (2.0 * a + first).sin()).cos()).powf(1.6);
                (-up / 1.25).exp() * (0.20 + 0.95 * ridge) + 0.10 * ridge * (-up / 5.0).exp()
            }
            None => 0.5 * (-up.max(0.0) / 1.1).exp(),
        };
        let lumps: f32 = self.lumps.iter().map(|[n, k, p, high]| high * (n * a + k * far + p).sin()).sum();
        1.0 + foot + lumps
    }
}

struct Growth<'a> {
    t: &'a Tree,
    m: Mesh,
    /// Every shoot and every leaf, for the wind.
    springs: Vec<Spring>,
    r: Rng,
    /// Direction the next branch grows in, seen along what carries it.
    turn: f32,
}

/// Radius relative to its beginning at which wood has broken off, and share of
/// the dead branches that are still whole.
const BROKEN: f32 = 0.72;
pub const WHOLE: f32 = 0.3;
/// How much the wind moves wood without leaves, relative to wood with them.
const DEAD: f32 = 0.15;

/// Width of the facets of a trunk and their height, cm.
const FACET: f32 = 2.4;
const TALL: f32 = 5.0;

/// Angle between successive branches, which keeps them out of each other's
/// shade.
const GOLDEN: f32 = 2.399_963;

/// A unit vector at right angles to `d`, turned by `a` around it.
fn around(d: V3, a: f32) -> V3 {
    let (u, v) = d.basis();
    u * a.cos() + v * a.sin()
}

/// `n` counted down for a coarser tree, but never to nothing.
fn fewer(n: usize, by: f32) -> usize {
    ((n as f32 / by.max(1.0)).ceil() as usize).max(1)
}

/// The same wood in steps of about `step`, bending evenly.
fn even(line: &[Joint], step: f32) -> Vec<Joint> {
    let mut out = vec![line[0]];
    for w in line.windows(2) {
        let ((p, d, r), (q, e, s)) = (w[0], w[1]);
        let long = (q - p).len();
        let n = (long / step).ceil().max(1.0) as usize;
        out.extend((1..=n).map(|i| {
            let t = i as f32 / n as f32;
            let bow = (d * (1.0 - t) - e * t) * (t * (1.0 - t) * long);
            (p + (q - p) * (t * t * (3.0 - 2.0 * t)) + bow, (d + (e - d) * t).norm(), r + (s - r) * t)
        }));
    }
    out
}

fn along(line: &[Joint], q: f32) -> Joint {
    let last = line.len() - 1;
    let x = (q * last as f32).clamp(0.0, last as f32 - 1e-3);
    let (a, b, f) = (line[x as usize], line[x as usize + 1], x.fract());
    (a.0 + (b.0 - a.0) * f, (a.1 + (b.1 - a.1) * f).norm(), a.2 + (b.2 - a.2) * f)
}

impl Tree {
    pub fn mesh(&self) -> Mesh {
        let mut g = Growth { t: self, m: Mesh::default(), springs: vec![], r: Rng::new(self.seed), turn: 0.0 };
        g.tree();
        Mesh { springs: Arc::new(g.springs), ..g.m }
    }

    /// Radius of the crown at height `y`.
    fn crown(&self, y: f32) -> f32 {
        let s = (y / self.height - self.bare) / (1.0 - self.bare).max(1e-3);
        let w = self.widest.clamp(0.02, 0.98);
        let k = if s < w { 0.5 + 0.5 * (s / w).max(-1.0) } else { ((1.0 - s) / (1.0 - w)).max(0.0) };
        // Round if widest high up, straight like a cone if low.
        0.5 * self.spread * self.height * k.max(0.0).powf(1.0 - 0.6 * w)
    }

    /// How far a shoot can grow from `p` in direction `d` within the crown.
    fn room(&self, p: V3, d: V3) -> f32 {
        let step = 0.02 * self.height;
        let inside = |q: V3| v3(q.x, 0.0, q.z).len() < self.crown(q.y);
        (1..60).map(|k| k as f32 * step).take_while(|&t| t < 0.08 * self.height || inside(p + d * t)).last().unwrap_or(step)
    }
}

impl Growth<'_> {
    fn tree(&mut self) {
        let t = self.t;
        let lean = around(V3::Y, self.r.f() * TAU) * (0.02 + 0.10 * t.gnarl * self.r.f());
        let (dir, r) = ((V3::Y + lean).norm(), t.radius);
        self.roots();
        let trunk = Shoot { on: None, p: V3::ZERO, dir, len: t.height, r, tip: 0.05, order: 0, bare: t.bare, hidden: 0.0, many: 1.0, end: End::Open, dead: t.limbs == 0, root: false };
        let me = self.springs.len() as u32;
        if t.limbs == 0 {
            let line = self.wood(&Shoot { tip: BROKEN, end: End::Broken, ..trunk });
            return self.stubs(me, &line, 1.0);
        }
        if t.forks <= 1 {
            let line = self.shoot(trunk);
            return self.stubs(me, &line, t.bare);
        }
        let trunk = self.wood(&Shoot { len: (t.bare + 0.06) * t.height, tip: 0.8, bare: 1.0, end: End::Round, ..trunk });
        self.stubs(me, &trunk, 0.9);
        let first = self.r.f() * TAU;
        for k in 0..t.forks {
            // One stem goes on, the others lean out around it, some of them
            // further down.
            let a = first + (k as f32 + 0.6 * self.r.f()) / t.forks as f32 * TAU;
            let (tilt, part, low) = if k == 0 { (0.10, 0.76, 0.0) } else { (self.r.range(0.4, 0.8), 0.5, 0.4 * self.r.f()) };
            let (p, d, r) = along(&trunk, 0.97 - low);
            let dir = (d + around(d, a) * tilt).norm();
            let len = t.room(p, dir) * self.r.range(0.88, 1.0);
            let hidden = if k == 0 { 0.0 } else { 0.8 * r / (tilt / (1.0 + tilt * tilt).sqrt()) };
            let r = r * part * self.r.range(0.85, 1.1);
            self.shoot(Shoot { on: Some(me), p, dir, len, r, tip: 0.07, order: 0, bare: 0.14, hidden, many: 1.0, end: End::Open, dead: false, root: false });
        }
    }

    /// Roots run out from the foot, now above the ground and now below it.
    fn roots(&mut self) {
        let (n, r) = (self.t.roots, self.t.radius);
        for k in 0..n {
            let a = (k as f32 + 0.7 * self.r.f()) / n as f32 * TAU;
            let out = v3(a.cos(), 0.0, a.sin());
            let (thick, len) = (r * self.r.range(0.28, 0.46), r * self.r.range(3.0, 6.0));
            let p = out * (0.55 * r) + V3::Y * (0.75 * r);
            let dir = (out - V3::Y * self.r.range(0.34, 0.60)).norm();
            self.wood(&Shoot { on: None, p, dir, len, r: thick, tip: 0.3, order: 1, bare: 1.0, hidden: 0.7 * r, many: 1.0, end: End::Open, dead: false, root: true });
        }
    }

    /// Branches that died in the shade, along the share `until` of a trunk,
    /// which is spring `on`.
    fn stubs(&mut self, on: u32, trunk: &[Joint], until: f32) {
        for _ in 0..self.t.stubs {
            let (p, d, r) = along(trunk, until * self.r.range(0.10, 1.0));
            self.turn += GOLDEN + 0.8 * (self.r.f() - 0.5);
            let a = self.r.range(58.0, 104.0).to_radians();
            let dir = d * a.cos() + around(d, self.turn) * a.sin();
            // Some still have their twigs.
            let whole = self.r.f() < self.t.whole;
            let long = if whole { self.r.range(45.0, 190.0) } else { self.t.stout * self.r.range(4.0, 34.0) };
            let thick = 0.011 * long + if whole { 1.0 } else { self.t.stout } * self.r.range(0.4, 1.4);
            let thick = thick.min(0.4 * r);
            let (tip, end) = if whole { (0.2, End::Open) } else { (BROKEN, End::Broken) };
            let stub = Shoot { on: Some(on), p, dir, len: r + long, r: thick, tip, order: 1, bare: 1.0, hidden: r, many: 1.0, end, dead: true, root: false };
            let me = self.springs.len() as u32;
            let line = self.wood(&stub);
            for _ in 0..if whole { 4 } else { 0 } {
                let (p, d, r) = along(&line, self.r.range(0.4, 0.95));
                let dir = (d + around(d, self.r.f() * TAU) * self.r.range(0.5, 1.2)).norm();
                let len = long * self.r.range(0.12, 0.4);
                self.wood(&Shoot { on: Some(me), p, dir, len, r: 0.6 * r, tip: 0.3, order: 2, bare: 1.0, hidden: r, many: 1.0, end: End::Open, dead: true, root: false });
            }
        }
    }

    /// Grow the wood of a shoot and give it its bark. But for roots it is the
    /// next spring.
    fn wood(&mut self, s: &Shoot) -> Vec<Joint> {
        let t = self.t;
        let first = self.m.p.len() as u32;
        let steps = fewer([18, 9, 5, 2][s.order], t.coarse.sqrt()).max(2);
        let wander = t.gnarl * [0.13, 0.30, 0.34, 0.2][s.order] * (9.0 / steps as f32).sqrt();
        let mut line = vec![(s.p, s.dir, s.r)];
        let (mut p, mut d) = (s.p, s.dir);
        for k in 1..=steps {
            let q = k as f32 / steps as f32;
            let push = around(d, self.r.f() * TAU) * (wander * self.r.f());
            // Limbs sag with their weight, then their ends turn to the light.
            let up = match s.order {
                _ if s.root => -0.5 * q,
                0 => 0.0,
                1 => t.lift * (q * 1.6 - 0.35),
                2 => t.lift * 0.4 - t.hang * 0.8 * q,
                _ => -t.hang * 1.6,
            };
            d = (d + push + V3::Y * (up * 2.0 / steps as f32)).norm();
            p += d * (s.len / steps as f32);
            line.push((p, d, s.r * (1.0 - (1.0 - s.tip) * q.powf(1.15))));
        }
        // Wood that is thin beside the leaves is not worth its triangles.
        if t.coarse < [1e9, 24.0, 6.0, 1.5][s.order] {
            let mut skin = line.clone();
            if s.p == V3::ZERO {
                // On a slope the ground falls away below one side.
                skin.insert(0, (s.dir * (-2.5 * s.r), s.dir, s.r));
            }
            if s.end == End::Round {
                let (p, d, r) = line[steps];
                skin.extend([0.5f32, 1.0, 1.5].map(|a| (p + d * (r * a.sin()), d, r * a.cos())));
            }
            self.bark(&skin, s);
        }
        if !s.root {
            let corners = first..self.m.p.len() as u32;
            // A stout collar or forked trunk stump is far stiffer than a slender
            // shoot of the same length. Normal limbs, twigs and sprigs sit near r_usual.
            let r_usual = 0.0085 * s.len * (s.len / 100.0).max(1e-3).powf(0.22);
            let slender = (r_usual / s.r.max(1e-3)).min(1.0);
            let mut soft = if s.dead { DEAD } else { 1.0 } * slender * slender;
            if !s.dead && s.order >= 2 {
                soft *= 1.0 + 0.70 * t.hang.clamp(0.0, 1.0);
            }
            self.springs.push(Spring { on: s.on, at: s.p, dir: s.dir, len: s.len, soft, flutter: 0.0, corners });
        }
        line
    }

    /// Grow a shoot and all that it carries.
    fn shoot(&mut self, s: Shoot) -> Vec<Joint> {
        let t = self.t;
        let me = self.springs.len() as u32;
        let line = self.wood(&s);
        if s.order == 3 {
            self.sprig(me, &line, &s);
            return line;
        }
        // Long shoots carry more than short ones.
        let (most, usual, by) = match s.order {
            0 => (t.limbs, t.height * (1.0 - t.bare) * t.forks.max(1) as f32, t.coarse / 16.0),
            1 => (t.twigs, 0.42 * t.spread * t.height, t.coarse / 6.0),
            _ => (t.sprigs, 0.13 * t.spread * t.height, t.coarse / 1.5),
        };
        let part = (s.len * (1.0 - s.bare) / usual).clamp(0.0, 1.3);
        let all = ((most as f32 * part.powf(0.8)).round() as usize).max(2);
        let n = fewer(all, by);
        let many = s.many * (all + 1) as f32 / (n + 1) as f32;
        for i in 0..n {
            if self.m.is_full() {
                break;
            }
            let q = s.bare + (0.99 - s.bare) * ((i as f32 + 0.15 + 0.7 * self.r.f()) / n as f32);
            let (p, d, r) = along(&line, q);
            self.branch(me, &s, (p, d, r), q, many);
        }
        // The end itself goes on as a finer shoot.
        let (p, d, r) = along(&line, 1.0);
        let len = [0.09 * t.height, 0.3 * s.len, 0.4 * s.len][s.order];
        self.shoot(Shoot { on: Some(me), p, dir: d, len, r, tip: 0.3, order: (s.order + 1).max(2), bare: 0.1, hidden: 0.0, many, end: End::Open, dead: false, root: false });
        line
    }

    /// One branch at `q` along shoot `s`, which is spring `on`.
    fn branch(&mut self, on: u32, s: &Shoot, (p, d, r): Joint, q: f32, many: f32) {
        let t = self.t;
        self.turn += GOLDEN + 0.6 * (self.r.f() - 0.5);
        let (angle, side) = match s.order {
            0 => {
                let up = ((p.y / t.height - t.bare) / (1.0 - t.bare).max(1e-3)).clamp(0.0, 1.0);
                (t.angle * (1.0 - 0.5 * up), around(d, self.turn))
            }
            // Twigs and sprigs spread more to the sides than up and down.
            _ => (52.0 - 14.0 * q, (around(d, self.turn) * v3(1.0, 0.6, 1.0)).norm()),
        };
        let a = (angle + 8.0 * self.r.gauss()).to_radians();
        let dir = (d * a.cos() + side * a.sin()).norm();
        let vary = self.r.range(0.7, 1.08);
        let len = match s.order {
            0 => t.room(p, dir) * vary,
            1 => s.len * (0.46 - 0.26 * q) * vary + 0.012 * t.height,
            _ => (s.len * (0.55 - 0.3 * q) * vary * if t.foliage == Foliage::Combs { 0.55 } else { 1.0 }).max(2.5 * t.leaf),
        };
        // Shoots are as thick as their length needs, thinner than what
        // carries them.
        let hidden = r / a.sin().max(0.4);
        let r = (0.0085 * len * (len / 100.0).powf(0.22)).min(0.72 * r).max(0.1);
        let bare = [0.0, 0.16, 0.12][s.order];
        self.shoot(Shoot { on: Some(on), p, dir, len, r, tip: 0.22, order: s.order + 1, bare, hidden, many, end: End::Open, dead: false, root: false });
    }

    /// A tube along `line`.
    fn bark(&mut self, line: &[Joint], s: &Shoot) {
        let t = self.t;
        let sides = ([14.0, 7.0, 4.0, 3.0][s.order] / t.coarse.sqrt()).round().max(3.0);
        // Close to the lens the wood of a trunk is seen to be uneven.
        let fine = s.order == 0 && t.coarse <= 1.0;
        let sides = if fine { (s.r * TAU / FACET).clamp(sides, 96.0) } else { sides } as u32;
        let even = if fine { even(line, TALL.max(0.3 * s.r)) } else { line.to_vec() };
        let hidden = if s.p == V3::ZERO { (line[1].0 - line[0].0).len() } else { s.hidden };
        let girth = Girth::new(s, hidden, &mut Rng::new(t.seed ^ self.m.p.len() as u32));
        let base = self.m.p.len() as u32;
        let (mut u, _) = line[0].1.basis();
        let mut far = 0.0;
        for (k, &(p, d, r)) in even.iter().enumerate() {
            u = (u - d * u.dot(d)).norm();
            let v = d.cross(u);
            if k > 0 {
                far += (p - even[k - 1].0).len();
            }
            for i in 0..=sides {
                let a = i as f32 / sides as f32 * TAU;
                let (n, turn) = (u * a.cos() + v * a.sin(), v * a.cos() - u * a.sin());
                let wide = girth.at(a, far);
                let (more, on) = (girth.at(a + 0.03, far) - wide, girth.at(a, far + 1.0) - wide);
                self.m.p.push(p + n * (r * wide));
                self.m.n.push((n - turn * (more / (0.03 * wide)) - d * (on * r)).norm());
                self.m.uv.push([a * line[0].2, far]);
            }
        }
        let mut rings = even.len() as u32;
        if s.end == End::Broken {
            rings += self.splinters(even[even.len() - 1], u, sides, [line[0].2, far]);
        }
        let row = sides + 1;
        for k in 0..rings - 1 {
            for i in 0..sides {
                let a = base + k * row + i;
                self.m.tri.push([a, a + 1, a + row]);
                self.m.tri.push([a + 1, a + row + 1, a + row]);
                self.m.slot.extend([0, 0]);
            }
        }
    }

    /// Where wood has broken off it stands up in splinters around a hollow,
    /// highest on the side that held longest. Tells how many rings of corners
    /// that takes; `u` is where each of them begins, `mark` how it goes on on
    /// the bark.
    fn splinters(&mut self, (p, d, r): Joint, u: V3, sides: u32, mark: [f32; 2]) -> u32 {
        let v = d.cross(u);
        let mut dice = Rng::new(self.t.seed ^ self.m.p.len() as u32);
        let held = dice.f() * TAU;
        let angle = |i: u32| i as f32 / sides as f32 * TAU;
        let high = |i: u32| r * (0.15 + 1.3 * (0.5 + 0.5 * (angle(i) - held).cos()).powi(2) + 1.2 * dice.f().powi(3));
        let high: Vec<f32> = (0..sides).map(high).collect();
        // Up on the outside, down on the inside: width, share of the height,
        // and how much they face the middle.
        let rings = [(0.98, 1.0, 0.0), (0.95, 1.0, 1.0), (0.62, 0.3, 1.0), (0.04, 0.05, 1.0)];
        for (wide, up, inwards) in rings {
            for i in 0..=sides {
                let (a, y) = (angle(i), high[(i % sides) as usize] * up);
                let n = u * a.cos() + v * a.sin();
                self.m.p.push(p + n * (r * wide) + d * y);
                self.m.n.push((n * (1.0 - 1.5 * inwards) + d * inwards).norm());
                self.m.uv.push([a * mark[0], mark[1] + y]);
            }
        }
        rings.len() as u32
    }

    /// The leaves of a sprig, which is spring `me`. Leaves move on their
    /// stalks, needles only with what they grow on.
    fn sprig(&mut self, me: u32, line: &[Joint], s: &Shoot) {
        let t = self.t;
        if t.foliage == Foliage::Combs {
            self.comb(line, s);
            self.springs[me as usize].corners.end = self.m.p.len() as u32;
            return;
        }
        // Fewer but larger leaves cover as much.
        let n = fewer(t.leaves, t.coarse);
        let size = t.leaf * (s.many * t.leaves as f32 / n as f32).sqrt();
        for _ in 0..n {
            let (p, d, _) = along(line, self.r.f().powf(0.7));
            self.turn += GOLDEN + 0.8 * self.r.f();
            let out = around(d, self.turn);
            let long = size * self.r.range(0.62, 1.18);
            if t.foliage == Foliage::Tufts {
                self.tuft(p, d, long);
                continue;
            }
            // Leaves stand off the sprig and hang from their stalks.
            let dir = (d * 0.6 + out - V3::Y * (0.15 + 0.75 * self.r.f() * (1.0 + t.hang))).norm();
            let up = (V3::Y + around(V3::Y, self.r.f() * TAU) * (0.9 * self.r.f())).norm();
            let p = p + (dir + out * 0.3) * (0.25 * long.min(s.len));
            let first = self.m.p.len() as u32;
            self.leaf(p, dir, up, long);
            // Petioled leaves on pendulous shoots (birch, aspen) tremble quicker and sooner.
            let petiole = ((t.hang - 0.35) / 0.5).clamp(0.0, 1.0);
            self.springs.push(Spring { on: Some(me), at: p, dir, len: long, soft: 1.0, flutter: 1.0 + 0.8 * petiole, corners: first..self.m.p.len() as u32 });
        }
        if t.foliage == Foliage::Tufts {
            self.springs[me as usize].corners.end = self.m.p.len() as u32;
        }
    }

    /// Two halves that meet at the midrib. Close to the lens each has two
    /// corners of its own, further away one, and covers as much.
    fn leaf(&mut self, p: V3, dir: V3, up: V3, len: f32) {
        let side = dir.cross(up).norm();
        let n = side.cross(dir).norm();
        let w = len * self.t.slim * 0.5;
        let who = self.r.f();
        if self.t.coarse <= 0.5 {
            return self.whole_leaf(p, (dir, side, n), (len, w), who);
        }
        let base = self.m.p.len() as u32;
        // The sides rise above the midrib, the tip droops.
        let mut corner = |s: f32, x: f32, wide: f32, lift: f32| {
            self.m.p.push(p + dir * (s * len) + side * (x * wide * w) + n * (lift * w));
            self.m.n.push((n - side * (0.35 * x) + dir * (0.25 * (s - 0.4))).norm());
            self.m.uv.push(mark(who, x * 0.5 + 0.5, s));
        };
        corner(0.0, 0.0, 0.0, 0.0);
        corner(1.0, 0.0, 0.0, -0.12 / self.t.slim);
        let sides: &[_] = if self.t.coarse <= 1.0 { &[(0.26, 0.86), (0.60, 0.80)] } else { &[(0.42, 1.1)] };
        for x in [-1.0, 1.0] {
            sides.iter().for_each(|&(s, wide)| corner(s, x, wide, 0.3));
        }
        let many = sides.len() as u32;
        for (x, first) in [(-1.0, base + 2), (1.0, base + 2 + many)] {
            // From the foot along the side to the tip.
            let along = (0..many).map(|i| first + i).chain([base + 1]);
            for (a, b) in along.clone().zip(along.skip(1)) {
                self.m.tri.push(if x < 0.0 { [base, b, a] } else { [base, a, b] });
                self.m.slot.push(1);
            }
        }
    }

    /// One to be seen from near: it has a round outline with a tip, hangs in a curve
    /// that is a little different every time, and its halves are not flat.
    fn whole_leaf(&mut self, p: V3, (dir, side, n): (V3, V3, V3), (len, w): (f32, f32), who: f32) {
        const RIB: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
        const SIDE: [(f32, f32); 6] = [(0.05, 0.30), (0.16, 0.65), (0.32, 0.83), (0.52, 0.78), (0.72, 0.54), (0.88, 0.24)];
        let (droop, twist, fold) = (self.r.range(0.05, 0.45), self.r.range(-0.5, 0.5), self.r.range(0.12, 0.45));
        let base = self.m.p.len() as u32;
        // `x` counts half-widths from the midrib, and `s` the length from the stalk.
        let mut corner = |s: f32, x: f32| {
            let (sin, cos) = (twist * s).sin_cos();
            let (across, over) = (side * cos + n * sin, n * cos - side * sin);
            self.m.p.push(p + dir * (len * (s - 0.3 * droop * droop * s * s)) - n * (droop * len * s * s) + across * (x * w) + over * (fold * w * x.abs() * (1.0 - 0.4 * x.abs())));
            self.m.n.push((over + dir * (2.0 * droop * s) - across * (fold * x.signum() * (1.0 - 0.8 * x.abs()) * x.abs().min(0.2) * 5.0)).norm());
            self.m.uv.push(mark(who, x * 0.5 + 0.5, s));
        };
        RIB.iter().for_each(|&s| corner(s, 0.0));
        for x in [-1.0, 1.0] {
            SIDE.iter().for_each(|&(s, wide)| corner(s, x * wide));
        }
        for (x, first) in [(-1.0, base + 5), (1.0, base + 11)] {
            // From the stalk to the tip, between midrib and outline.
            let (mut i, mut k) = (0, None::<usize>);
            while i < RIB.len() - 1 || k.map_or(0, |k| k + 1) < SIDE.len() {
                let (rib, next) = (base + i as u32, k.map_or(0, |k| k + 1));
                let edge = k.map(|k| first + k as u32);
                let outward = next < SIDE.len() && (edge.is_none() || i == RIB.len() - 1 || SIDE[next].0 < RIB[i + 1]);
                let new = if outward { first + next as u32 } else { rib + 1 };
                if let Some(edge) = edge {
                    self.m.tri.push(if x < 0.0 { [rib, new, edge] } else { [rib, edge, new] });
                    self.m.slot.push(1);
                }
                if outward {
                    k = Some(next);
                } else {
                    i += 1;
                }
            }
        }
    }

    /// Needles on both sides of the sprig. At its heart they are so dense that
    /// one strip stands for them.
    fn comb(&mut self, line: &[Joint], s: &Shoot) {
        let t = self.t;
        // Fewer but larger ones cover as much.
        let k = s.many.sqrt();
        let (n, size) = (fewer(t.leaves, t.coarse), t.leaf * k);
        let ((a, d, _), (b, ..)) = (along(line, 0.0), along(line, 1.0));
        let way = (b - a) * k;
        let level = d.cross(V3::Y);
        let side = (level + around(d, self.r.f() * TAU) * (0.1 + 0.4 * level.len())).norm();
        let (side, up) = ((side - d * side.dot(d)).norm(), side.cross(d).norm());
        let who = self.r.f();
        let fan = |g: &mut Growth, tri: [(V3, f32, f32); 3]| {
            let base = g.m.p.len() as u32;
            for (p, x, s) in tri {
                g.m.p.push(p);
                g.m.n.push((up + side * (0.5 * (x - 0.5))).norm());
                g.m.uv.push(mark(who, x, s));
            }
            g.m.tri.push([base, base + 1, base + 2]);
            g.m.slot.push(1);
        };
        let (wide, thin) = (side * (0.2 * size), side * (0.1 * size));
        fan(self, [(a - wide, 0.0, 0.0), (a + wide, 1.0, 0.0), (a + way + thin, 0.8, 1.0)]);
        fan(self, [(a - wide, 0.0, 0.0), (a + way + thin, 0.8, 1.0), (a + way - thin, 0.2, 1.0)]);
        let w = d * (0.5 * t.slim * size);
        for i in 0..2 * n {
            let q = (i as f32 + self.r.f()) / (2 * n) as f32;
            let x = if i % 2 == 0 { 1.0 } else { -1.0 };
            let dir = (d * 0.8 + side * x + up * (0.35 * self.r.gauss())).norm();
            let (p, long) = (a + way * q, size * (1.0 - 0.5 * q) * self.r.range(0.8, 1.2));
            fan(self, [(p - w * x, 0.5, 0.0), (p + w * x, 0.5, 0.0), (p + dir * long, 0.5 + 0.5 * x, 1.0)]);
        }
    }

    /// A bundle of needles around the sprig, pointing forward.
    fn tuft(&mut self, p: V3, d: V3, len: f32) {
        let who = self.r.f();
        for _ in 0..5 {
            self.turn += GOLDEN;
            let dir = (d * self.r.range(0.3, 1.1) + around(d, self.turn)).norm();
            let side = around(dir, self.r.f() * TAU);
            let n = side.cross(dir);
            let w = len * self.t.slim * 0.5;
            let base = self.m.p.len() as u32;
            for (s, x) in [(0.0, -1.0), (0.0, 1.0), (1.0, 0.0)] {
                self.m.p.push(p + dir * (s * len) + side * (x * w));
                self.m.n.push(n);
                self.m.uv.push(mark(who, x * 0.5 + 0.5, s));
            }
            self.m.tri.push([base, base + 1, base + 2]);
            self.m.slot.push(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::Xf;

    fn oak(coarse: f32) -> Tree {
        Tree {
            height: 1400.0,
            radius: 32.0,
            bare: 0.2,
            spread: 0.95,
            widest: 0.5,
            forks: 4,
            stubs: 0,
            whole: WHOLE,
            stout: 1.0,
            roots: 0,
            limbs: 30,
            twigs: 13,
            sprigs: 7,
            leaves: 16,
            angle: 62.0,
            lift: 0.4,
            hang: 0.1,
            gnarl: 0.7,
            leaf: 12.0,
            slim: 0.55,
            foliage: Foliage::Leaves,
            coarse,
            seed: 4,
        }
    }

    /// Area of the leaves.
    fn green(m: &Mesh) -> f32 {
        (0..m.tri.len()).filter(|&t| m.slot[t] == 1).map(|t| m.face_normal(t, 0.0).len() * 0.5).sum()
    }

    #[test]
    fn a_tree_fills_its_crown_with_sound_triangles() {
        let m = oak(1.0).mesh();
        let b = m.bounds();
        assert!(b.hi.y > 1200.0 && b.hi.y < 1650.0, "{b:?}");
        assert!(b.size().x > 1000.0 && b.size().x < 1800.0, "{b:?}");
        assert!(m.tri.len() > 40_000 && m.tri.len() < 280_000, "{}", m.tri.len());
        assert_eq!(m.tri.len(), m.slot.len());
        let agree = (0..m.tri.len()).filter(|&t| m.n[m.tri[t][0] as usize].dot(m.face_normal(t, 0.0)) > 0.0).count();
        assert!(agree as f32 > 0.995 * m.tri.len() as f32, "{agree} of {}", m.tri.len());
        // Its leaves would cover much of the ground below the crown.
        let shade = std::f32::consts::PI * 660.0f32.powi(2);
        assert!(green(&m) / shade > 0.6 && green(&m) / shade < 5.0, "{}", green(&m) / shade);
    }

    /// Of the branches that died in the shade some are whole, the others broken
    /// off, more or less stoutly.
    #[test]
    fn dead_branches_are_broken_or_whole() {
        let pole = |whole: f32, stout: f32| Tree { bare: 1.0, limbs: 0, stubs: 60, whole, stout, ..oak(1.0) };
        // More bark than on the trunk alone.
        let area = |m: &Mesh| m.measure(&Xf::ID).1;
        let trunk = area(&Tree { stubs: 0, ..pole(0.0, 1.0) }.mesh());
        let [broken, stout, whole] = [(0.0, 1.0), (0.0, 2.0), (1.0, 1.0)].map(|(w, s)| area(&pole(w, s).mesh()) - trunk);
        assert!(broken > 0.0 && stout > 2.0 * broken && whole > 3.0 * broken, "{trunk}: {broken} {stout} {whole}");
    }

    /// Leaves with an outline cover as much as plain ones, face the same way, and
    /// belong to a tree with the same wood.
    #[test]
    fn leaves_to_be_seen_from_near_cover_as_much() {
        let [plain, whole] = [1.0, 0.5].map(|coarse| Tree { height: 500.0, leaf: 7.0, limbs: 12, ..oak(coarse) }.mesh());
        let ratio = green(&whole) / green(&plain);
        assert!((0.85..1.25).contains(&ratio), "{ratio}");
        let leaves: Vec<usize> = (0..whole.tri.len()).filter(|&t| whole.slot[t] == 1).collect();
        assert!(leaves.len() > 3 * plain.slot.iter().filter(|s| **s == 1).count());
        let agree = leaves.iter().filter(|&&t| whole.n[whole.tri[t][1] as usize].dot(whole.face_normal(t, 0.0)) > 0.0).count();
        assert!(agree as f32 > 0.99 * leaves.len() as f32, "{agree} of {}", leaves.len());
        assert!((whole.bounds().hi.y / plain.bounds().hi.y - 1.0).abs() < 0.2);
    }

    #[test]
    fn coarser_trees_keep_their_crown() {
        let fine = oak(1.0).mesh();
        // One tree may lose a stem, a wood does not: its leaves and its height.
        let wood = |coarse: f32| {
            (4..24).fold((0.0, 0.0), |(leaves, tall), seed| {
                let m = Tree { seed, ..oak(coarse) }.mesh();
                (leaves + green(&m), tall + m.bounds().hi.y)
            })
        };
        let full = wood(1.0);
        for (coarse, less) in [(2.0, 2), (8.0, 20), (32.0, 200)] {
            let m = oak(coarse).mesh();
            assert!(m.tri.len() * less < fine.tri.len(), "{coarse}: {} of {}", m.tri.len(), fine.tri.len());
            let (leaves, tall) = wood(coarse);
            assert!((leaves / full.0 - 1.0).abs() < 0.25, "{coarse}: leaf area changes by {}", leaves / full.0);
            assert!((tall / full.1 - 1.0).abs() < 0.15, "{coarse}: height changes by {}", tall / full.1);
        }
    }
}
