//! How plants answer the wind. What is soft leans as a whole, every stem at a
//! pitch of its own; what has springs in it bends: leaves and petals tremble,
//! twigs nod, limbs sway, and a trunk hardly moves.

use super::{Viewpoint, Wind};
use em_base::{hash, par, v3, Xf, V3};
use em_geo::{Mesh, Shape, Spring};
use em_scene::Item;
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::sync::Arc;

/// Swings per second of a stem 1 cm high; taller ones are slower, as the root
/// of their height: 0.9 for a daisy, 1.2 for a tuft of grass, 0.6 for a poppy.
const NODS: f32 = 4.6;
/// What a stem remembers of the wind: share of the critical damping, swings
/// until it has forgotten, and moments looked at in that time.
const DAMPED: f32 = 0.28;
const SWINGS: f32 = 1.75;
const PAST: usize = 14;
/// How far it leans in a wind of 1 m/s, as a tangent, and how far eddies swing
/// it about that, along the wind and across it. The push grows with the square
/// of the wind.
const LEANS: f32 = 0.0085;
const SWAYS: (f32, f32) = (0.45, 0.30);

/// Swings per second of wood 1 cm long; longer shoots are slower, as the root
/// of their length: ~1.5 Hz for a bush sprig, ~0.8–1.1 for a tree sprig,
/// ~0.5 for a twig, ~0.3 for a limb.
const WOOD_PITCH: f32 = 6.0;
/// Swings per second of a leaf 1 cm long on its stalk: 1 to 2.5 Hz for most
/// leaves, quicker for petioled ones such as birch and aspen (2 to 4 Hz).
const LEAF_PITCH: f32 = 4.5;
/// By how many radians wood and leaves turn in a wind of 1 m/s, scaled by
/// `len` for wood (beam allometry) and `sqrt(len)` for leaves.
const WOOD_GIVES: f32 = 0.22;
const LEAF_GIVES: f32 = 0.060;
/// What is shorter than this, cm, feels the same wind as what it hangs from.
const SMALL: f32 = 16.0;
/// A leaf also twists on its stalk, by this share of how far it gives way.
const TWISTS: f32 = 0.50;
/// What leans by less than this, as a tangent, does not lean.
const UPRIGHT: f32 = 1e-4;

/// Smooth 1D value noise in [0, 1], one knot per unit interval.
#[inline]
fn wave(x: f32, seed: u32) -> f32 {
    let i = x.floor();
    let u = x - i;
    let u = u * u * (3.0 - 2.0 * u);
    let k = i as i32 as u32;
    let a = hash::unit(hash::combine(seed, k));
    let b = hash::unit(hash::combine(seed, k.wrapping_add(1)));
    a + (b - a) * u
}

/// Smoothstep threshold in [0, 1] for intermittent eddy-driven flutter.
#[inline]
fn burst(eddy: f32, onset: f32) -> f32 {
    if eddy <= onset {
        return 0.0;
    }
    let b = (eddy - onset) / (1.0 - onset);
    b * b * (3.0 - 2.0 * b)
}

/// A thing that bends: its shape, where it stands as the shutter opens and
/// closes, and a number of its own.
struct Bending {
    shape: Arc<Shape>,
    xf: [Xf; 2],
    who: u32,
}

/// How far the wind has pushed the top of a thing out of the upright of its own
/// frame, for each cm of height. What was only turned, like a stem in a
/// bouquet, does not lean.
fn lean_of(xf: &Xf) -> V3 {
    let up = xf.z.cross(xf.x).norm();
    xf.y - up * up.dot(xf.y)
}

/// Let everything that can bend do so while the shutter is open, from the
/// first to the second of two instants, in seconds. What leans bends by itself.
/// Copies of a thing that stands upright, as trees do, bend alike: they are
/// turned every which way, and nobody compares them.
pub fn stir(items: &mut [Item], wind: &Wind, view: &Viewpoint, shutter: [f32; 2]) {
    if wind.over_land() <= 0.0 {
        return;
    }
    // Shapes that bend: how near they have to be for that to show, how large
    // they are, and which of those that do show they are.
    let mut known: HashMap<*const Shape, (f32, f32, Option<usize>)> = HashMap::new();
    let mut each: Vec<Bending> = vec![];
    let mut which = vec![];
    for (i, x) in items.iter().enumerate().filter(|(_, x)| !x.shape.mesh.springs.is_empty()) {
        let (near, size, alike) = known.entry(Arc::as_ptr(&x.shape)).or_insert_with(|| {
            let b = x.shape.bounds();
            (view.loses(wind.moves(&x.shape.mesh)), b.lo.len().max(b.hi.len()), None)
        });
        if view.distance(x.xf[0].o) < *near && view.sees(x.xf[0].o, *size) {
            // Heavy sown shapes already sway per spot through `xf`; share one bent
            // spring copy per unique shape instead of cloning millions of moving triangles.
            let leans = x.shape.mesh.tri.len() <= 8_000 && lean_of(&x.xf[0]).len() > UPRIGHT * x.xf[0].y.len();
            let mut one = |who, upright: bool| {
                let xf = if upright { [Xf::translate(x.xf[0].o); 2] } else { x.xf };
                each.push(Bending { shape: x.shape.clone(), xf, who });
                each.len() - 1
            };
            let k = if leans { one(x.id as u32, false) } else { *alike.get_or_insert_with(|| one(0, x.shape.mesh.tri.len() > 8_000)) };
            which.push((i, k));
        }
    }
    let bent = par::map(each.len(), |k| Arc::new(each[k].shape.moved(wind.bends(&each[k], shutter))));
    which.into_iter().for_each(|(i, k)| items[i].shape = bent[k].clone());
}

impl Wind {
    /// How far something soft at `p`, `tall` cm high, leans at time `t`, as the
    /// tangent of the angle in x and z. Gusts push it over, it swings back and
    /// past; and eddies, no two alike, keep it nodding irregularly at its own
    /// pitch, now more and now less.
    pub fn lean(&self, p: V3, t: f32, tall: f32, id: u64) -> V3 {
        let id32 = id as u32 ^ (id >> 32) as u32;
        let own = |k: u32| hash::unit(hash::combine(id32, k));
        let f0 = NODS / tall.max(1.0).sqrt() * (0.75 + 0.5 * own(0));
        let pitch = TAU * f0;
        let step = SWINGS * TAU / pitch / PAST as f32;
        let (mut push, mut all) = (0.0, 0.0);
        for k in 0..PAST {
            let ago = (k as f32 + 0.5) * step;
            let still = (-DAMPED * pitch * ago).exp() * (pitch * ago).sin();
            push += still * self.gust(p, t - ago);
            all += still;
        }
        let felt = (push / all).max(0.0);
        let far = LEANS * (0.65 + 0.7 * own(1)) * felt * felt;
        let onset = (0.55 - 0.08 * felt).clamp(0.0, 0.55);
        let e1 = burst(wave(t * (0.32 * f0) + 13.7 * own(2), id32 ^ 0x51a7), onset);
        let e2 = burst(wave(t * (0.28 * f0) + 19.1 * own(3), id32 ^ 0x9e37), onset);
        let along = if e1 > 0.0 { SWAYS.0 * e1 * (pitch * t + TAU * own(4)).sin() } else { 0.0 };
        let across = if e2 > 0.0 { SWAYS.1 * e2 * (0.87 * pitch * t + TAU * own(5)).sin() } else { 0.0 };
        let side = v3(-self.dir.z, 0.0, self.dir.x);
        let give = far / (1.0 + far);
        self.dir * give + (self.dir * along + side * across) * (give / (1.0 + far))
    }

    /// By how many radians the end of a spring turns in a wind of `speed` m/s
    /// that blows across it.
    fn gives(speed: f32, s: &Spring) -> f32 {
        let len = s.len.max(1.0);
        let push = if s.flutter > 0.0 {
            LEAF_GIVES * s.soft * (0.7 + 0.3 * s.flutter) * speed * speed / len.sqrt()
        } else {
            WOOD_GIVES * s.soft * speed * speed / len
        };
        push / (1.0 + push)
    }

    /// About how far, in cm, the ends of its springs move, summing along each
    /// branch from trunk to leaf.
    fn moves(&self, mesh: &Mesh) -> f32 {
        let base = self.over_land();
        let mut reach = Vec::with_capacity(mesh.springs.len());
        let mut most = 0.0f32;
        for s in mesh.springs.iter() {
            let own = 0.5 * Wind::gives(base * Wind::stronger_at(s.at.y), s) * s.len;
            let total = own + s.on.map_or(0.0, |i| reach[i as usize]);
            reach.push(total);
            most = most.max(total);
        }
        most
    }

    /// The mesh of a thing on its way from one time to another.
    fn bends(&self, thing: &Bending, times: [f32; 2]) -> Mesh {
        let Bending { shape, xf, who } = thing;
        let (mesh, back) = (&shape.mesh, xf[0].inverse());
        let sides = [self.dir, self.dir.cross(V3::Y)].map(|d| back.vector(d).norm());
        let same = times[0] == times[1];
        let mut felt: Vec<([f32; 2], [f32; 2])> = Vec::with_capacity(mesh.springs.len());
        let mut bent = mesh.bent(|k, s| {
            let who = who.wrapping_add(k as u32);
            let (gusts, twig_eddy) = if s.flutter > 0.0 {
                match s.on {
                    Some(i) => felt[i as usize],
                    None => {
                        let at = xf[0].point(s.at);
                        let high = Wind::stronger_at(at.y - xf[0].o.y);
                        let g = if same { [self.gust(at, times[0]) * high; 2] } else { times.map(|t| self.gust(at, t) * high) };
                        let off = 11.7 * hash::unit(who);
                        let e = if same { [wave(times[0] * 0.45 + off, who ^ 0x3c6e); 2] } else { times.map(|t| wave(t * 0.45 + off, who ^ 0x3c6e)) };
                        (g, e)
                    }
                }
            } else {
                let g = match s.on {
                    Some(i) if s.len < SMALL => felt[i as usize].0,
                    _ => {
                        let at = xf[0].point(s.at);
                        let high = Wind::stronger_at(at.y - xf[0].o.y);
                        if same { [self.gust(at, times[0]) * high; 2] } else { times.map(|t| self.gust(at, t) * high) }
                    }
                };
                // Cached once per wood spring so its leaves share the twig eddy without re-hashing.
                let off = 11.7 * hash::unit(who);
                let e = if same { [wave(times[0] * 0.45 + off, who ^ 0x3c6e); 2] } else { times.map(|t| wave(t * 0.45 + off, who ^ 0x3c6e)) };
                (g, e)
            };
            felt.push((gusts, twig_eddy));
            turn(s, who, gusts, twig_eddy, sides, times, same)
        });
        bent.curve(xf.map(|xf| back.vector(lean_of(&xf))));
        bent
    }
}

/// How the end of spring `who` turns at both ends of the shutter: wood bends
/// smoothly with passing gusts and irregular damped sway (1 to 2 Hz for
/// sprigs, slower for twigs and limbs); leaves ride their sprig and add
/// intermittent eddy-driven damped flutter (1 to 4 Hz, quicker for petioled
/// ones).
fn turn(s: &Spring, who: u32, gusts: [f32; 2], twig_eddy: [f32; 2], [along, across]: [V3; 2], times: [f32; 2], same: bool) -> [V3; 2] {
    let own = |j: u32| hash::unit(hash::combine(who, j));
    let ca = s.dir.cross(along);
    let len = s.len.max(1.0);
    let root = len.sqrt();
    if s.flutter > 0.0 {
        let scale = LEAF_GIVES * s.soft * (0.7 + 0.3 * s.flutter) / root;
        let (o1, o2) = (0.35 + 0.25 * own(1), 19.3 * own(2));
        let active_at = |end: usize| -> (f32, f32) {
            let speed = gusts[end];
            let push = scale * speed * speed;
            let far = push / (1.0 + push);
            let onset = (0.74 - 0.095 * speed * s.flutter).clamp(0.0, 0.74);
            let eddy = 0.45 * twig_eddy[end] + 0.55 * wave(times[end] * o1 + o2, who ^ 0x7f4a);
            (far, burst(eddy, onset))
        };
        let (far0, act0) = active_at(0);
        let (far1, act1) = if same { (far0, act0) } else { active_at(1) };
        if act0 <= 0.0 && act1 <= 0.0 {
            return [ca * (0.40 * far0), ca * (0.40 * far1)];
        }
        let cc = s.dir.cross(across);
        let rate = 0.5 + 0.5 * s.flutter;
        let f0 = LEAF_PITCH / root.max(3.0f32.sqrt()) * (0.78 + 0.44 * own(0)) * rate;
        let pitch = TAU * f0;
        let (p1, p2, pt) = (TAU * own(3), TAU * own(4), TAU * own(5));
        let twist_k = TWISTS * (s.flutter - 0.4).max(0.0);
        let eval = |end: usize, far: f32, active: f32| {
            let mean = ca * (0.40 * far);
            if active <= 0.0 {
                return mean;
            }
            let t = times[end];
            let a = far * active;
            let s1 = (pitch * t + p1).sin();
            let s2 = (0.83 * pitch * t + p2).sin();
            let st = (1.20 * pitch * t + pt).sin();
            mean + (ca * (0.55 * s1) + cc * (0.40 * s2) + s.dir * (twist_k * st)) * a
        };
        if same { [eval(0, far0, act0); 2] } else { [eval(0, far0, act0), eval(1, far1, act1)] }
    } else {
        let scale = WOOD_GIVES * s.soft / len;
        let f0 = WOOD_PITCH / root.max(12.0f32.sqrt()) * (0.80 + 0.40 * own(0));
        let pitch = TAU * f0;
        let (o1, o2) = (17.3 * own(1), 23.1 * own(2));
        let cc = s.dir.cross(across);
        let (p1, p2) = (TAU * own(3), TAU * own(4));
        let at = |end: usize| {
            let speed = gusts[end];
            let push = scale * speed * speed;
            let far = push / (1.0 + push);
            let t = times[end];
            let e1 = burst(wave(t * (0.30 * f0) + o1, who ^ 0x51a7), 0.25);
            let e2 = burst(wave(t * (0.26 * f0) + o2, who ^ 0x9e37), 0.25);
            let s1 = if e1 > 0.0 { 0.50 + 0.50 * e1 * (pitch * t + p1).sin() } else { 0.50 };
            let s2 = if e2 > 0.0 { 0.35 * e2 * (0.83 * pitch * t + p2).sin() } else { 0.0 };
            (ca * s1 + cc * s2) * far
        };
        if same { [at(0); 2] } else { [at(0), at(1)] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_geo::tree::{Foliage, Tree};

    fn beech() -> Mesh {
        let t = Tree {
            height: 1200.0,
            radius: 12.0,
            bare: 0.3,
            spread: 0.5,
            widest: 0.5,
            forks: 1,
            stubs: 4,
            whole: em_geo::tree::WHOLE,
            stout: 1.0,
            roots: 4,
            limbs: 20,
            twigs: 8,
            sprigs: 5,
            leaves: 6,
            angle: 55.0,
            lift: 0.4,
            hang: 0.1,
            gnarl: 0.4,
            leaf: 9.0,
            slim: 0.6,
            foliage: Foliage::Leaves,
            coarse: 1.0,
            seed: 3,
        };
        t.mesh()
    }

    /// How far corners have moved: those of the trunk up to a height of 2 m,
    /// and the leaves on the whole.
    fn moved(a: &Mesh, b: &Mesh) -> (f32, f32) {
        let way = |i: usize| (a.p[i] - b.p[i]).len();
        let trunk = |p: V3| p.y < 200.0 && p.x.hypot(p.z) < 25.0;
        let foot = (0..a.p.len()).filter(|&i| trunk(a.p[i])).map(way).fold(0.0, f32::max);
        let leaves: Vec<f32> = (0..a.tri.len()).filter(|&t| a.slot_of(t) == 1).map(|t| way(a.tri[t][1] as usize)).collect();
        (foot, leaves.iter().sum::<f32>() / leaves.len() as f32)
    }

    #[test]
    fn leaves_tremble_and_the_trunk_stands() {
        let tree = beech();
        let xf = Xf::translate(v3(300.0, 0.0, -500.0));
        let thing = Bending { shape: Arc::new(Shape::new(tree.clone())), xf: [xf; 2], who: 0 };
        let at = |speed: f32, t: f32| Wind { dir: V3::X, speed: Some(speed) }.bends(&thing, [t, t + 1.0 / 48.0]);
        let mean = |speed: f32| (0..8).map(|k| moved(&tree, &at(speed, k as f32 * 0.7))).fold((0.0f32, 0.0), |m, w| (m.0.max(w.0), m.1 + w.1 / 8.0));
        let (light, fresh) = (mean(2.2), mean(8.0));
        assert!(light.0 < 0.3 && light.1 > 0.3 && light.1 < 4.0, "{light:?}");
        assert!(fresh.0 < 3.0 && fresh.1 > 4.0 * light.1 && fresh.1 < 60.0, "{fresh:?}");
        // From frame to frame everything goes only a part of its way, and
        // half of that while the shutter is open.
        let (now, next) = (at(2.2, 1.0), at(2.2, 1.0 + 1.0 / 24.0));
        let later = Mesh { p: now.p.iter().zip(&now.motion).map(|(p, m)| *p + *m).collect(), ..now.clone() };
        let (step, blur) = (moved(&now, &next).1, moved(&now, &later).1);
        assert!(step > 0.0 && step < 0.6 * light.1, "{step} {light:?}");
        assert!((blur / step - 0.5).abs() < 0.1, "{blur} {step}");
    }

    #[test]
    fn a_stem_that_is_only_turned_keeps_its_shape() {
        let turned = Xf::translate(v3(3.0, 0.0, 9.0)) * Xf::rotate(v3(1.0, 0.0, 0.4).norm(), 0.5) * Xf::rotate(V3::Y, 1.1);
        assert!(lean_of(&turned).len() < 1e-6);
        let pushed = Xf { y: v3(0.2, 0.98, 0.0), ..Xf::rotate(V3::Y, 1.1) };
        assert!((lean_of(&pushed) - v3(0.2, 0.0, 0.0)).len() < 1e-6);
    }

    #[test]
    fn all_of_a_tree_hangs_together() {
        let tree = beech();
        let thing = Bending { shape: Arc::new(Shape::new(tree.clone())), xf: [Xf::ID; 2], who: 0 };
        let bent = Wind { dir: V3::Z, speed: Some(3.0) }.bends(&thing, [2.0; 2]);
        // No triangle is torn; leaves bend, which makes them a little longer.
        let edge = |m: &Mesh, t: usize| (0..3).map(|k| (m.p[m.tri[t][k] as usize] - m.p[m.tri[t][(k + 1) % 3] as usize]).len()).fold(0.0, f32::max);
        for t in 0..tree.tri.len() {
            assert!((edge(&bent, t) / edge(&tree, t).max(1e-3) - 1.0).abs() < 0.06 || edge(&tree, t) < 1e-3, "triangle {t}");
        }
        // Every spring grows out of the one that holds it.
        for s in tree.springs.iter() {
            let Some(on) = s.on.map(|i| &tree.springs[i as usize]) else { continue };
            let from = s.at - on.at;
            let beside = (from - on.dir * from.dot(on.dir)).len();
            assert!(from.len() < 1.6 * on.len + 5.0 && beside < on.len, "{s:?} on {on:?}");
        }
        let rest = tree.springs.iter().map(|s| s.corners.len()).sum::<usize>();
        assert!(rest < tree.p.len() && rest as f32 > 0.95 * tree.p.len() as f32, "all but the roots: {rest} of {}", tree.p.len());
    }

    fn bush() -> Mesh {
        Tree {
            height: 110.0,
            radius: 110.0 * 0.013,
            bare: 0.02,
            spread: 1.25,
            widest: 0.3,
            forks: 9,
            stubs: 0,
            whole: em_geo::tree::WHOLE,
            stout: 1.0,
            roots: 0,
            limbs: 54,
            twigs: 9,
            sprigs: 6,
            leaves: 10,
            angle: 62.0,
            lift: 0.35,
            hang: 0.2,
            gnarl: 0.8,
            leaf: 6.0,
            slim: 0.62,
            foliage: Foliage::Leaves,
            coarse: 1.0,
            seed: 7,
        }
        .mesh()
    }

    fn birch() -> Mesh {
        Tree {
            height: 1200.0,
            radius: 1200.0 * 0.0105,
            bare: 0.28,
            spread: 0.42,
            widest: 0.35,
            forks: 1,
            stubs: 0,
            whole: em_geo::tree::WHOLE,
            stout: 1.0,
            roots: 0,
            limbs: 30,
            twigs: 10,
            sprigs: 6,
            leaves: 12,
            angle: 48.0,
            lift: 0.25,
            hang: 0.85,
            gnarl: 0.42,
            leaf: 7.0,
            slim: 0.8,
            foliage: Foliage::Leaves,
            coarse: 1.0,
            seed: 7,
        }
        .mesh()
    }

    #[test]
    fn bush_leaves_ride_their_twig_and_few_tremble_at_light() {
        let m = bush();
        // The short forked trunk stump at the foot must stay stiff, not shake the whole bush.
        assert!(m.springs[0].soft < 0.05, "bush trunk stump too soft: {}", m.springs[0].soft);

        // Pick sibling leaf pairs sharing a sprig.
        let mut by_sprig: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, s) in m.springs.iter().enumerate() {
            if s.flutter > 0.0 {
                if let Some(p) = s.on {
                    by_sprig.entry(p).or_default().push(i);
                }
            }
        }
        let pairs: Vec<(usize, usize, usize)> = by_sprig.into_iter().filter(|(_, v)| v.len() >= 2).take(40).map(|(p, v)| (p as usize, v[0], v[1])).collect();
        let thing = Bending { shape: Arc::new(Shape::new(m.clone())), xf: [Xf::ID; 2], who: 0 };
        let w = Wind { dir: v3(-1.0, 0.0, 0.0), speed: None };
        let tip = |mesh: &Mesh, si: usize| mesh.p[(m.springs[si].corners.end - 1) as usize];

        let mut prev: Vec<[V3; 3]> = vec![];
        let (mut dot_ab, mut na2, mut nb2, mut twig_step, mut rel_step) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for f in 0..36 {
            let t = 3.5 + f as f32 / 24.0;
            let bm = w.bends(&thing, [t, t]);
            let cur: Vec<[V3; 3]> = pairs.iter().map(|&(p, a, b)| [tip(&bm, p), tip(&bm, a), tip(&bm, b)]).collect();
            if !prev.is_empty() {
                for (c, o) in cur.iter().zip(&prev) {
                    let (vp, va, vb) = (c[0] - o[0], c[1] - o[1], c[2] - o[2]);
                    dot_ab += va.dot(vb) as f64;
                    na2 += va.dot(va) as f64;
                    nb2 += vb.dot(vb) as f64;
                    twig_step += vp.len() as f64;
                    rel_step += (va - vp).len() as f64;
                }
            }
            prev = cur;
        }
        let corr = dot_ab / (na2 * nb2).sqrt().max(1e-12);
        assert!(corr > 0.55, "sibling leaves should move together on their sprig: r={corr:.3}");
        assert!(twig_step > rel_step, "twig should carry most of the motion: twig={twig_step:.3} rel={rel_step:.3}");

        // In light wind most leaves stay nearly still and a few tremble in turn; more wake up in fresh wind.
        let active_share = |speed: f32| -> f32 {
            let w = Wind { dir: v3(-1.0, 0.0, 0.0), speed: Some(speed) };
            let (mut act, mut tot) = (0usize, 0usize);
            for (i, s) in m.springs.iter().enumerate().filter(|(_, s)| s.flutter > 0.0).step_by(20) {
                let twig = s.on.unwrap_or(i as u32);
                let at = m.springs[twig as usize].at;
                let o1 = 0.35 + 0.25 * hash::unit(hash::combine(i as u32, 1));
                let o2 = 19.3 * hash::unit(hash::combine(i as u32, 2));
                let twig_off = 11.7 * hash::unit(twig);
                for k in 0..8 {
                    let t = 2.0 + k as f32 * 0.6;
                    let gust = w.gust(at, t) * Wind::stronger_at(at.y);
                    let onset = (0.74 - 0.095 * gust * s.flutter).clamp(0.0, 0.74);
                    let eddy = 0.45 * wave(t * 0.45 + twig_off, twig ^ 0x3c6e) + 0.55 * wave(t * o1 + o2, i as u32 ^ 0x7f4a);
                    if burst(eddy, onset) > 0.05 {
                        act += 1;
                    }
                    tot += 1;
                }
            }
            act as f32 / tot as f32
        };
        let (calm, light, fresh) = (active_share(1.0), active_share(2.2), active_share(8.0));
        assert!(calm < 0.25 && light > calm && light < 0.50 && fresh > 0.65, "active shares: calm={calm:.2} light={light:.2} fresh={fresh:.2}");
    }

    #[test]
    fn petioled_birch_leaves_tremble_quicker_than_beech() {
        let mean_normal_hz = |m: &Mesh| -> f32 {
            let leaves: Vec<usize> = m.springs.iter().enumerate().filter(|(_, s)| s.flutter > 0.0).map(|(i, _)| i).step_by(200).take(48).collect();
            let thing = Bending { shape: Arc::new(Shape::new(m.clone())), xf: [Xf::ID; 2], who: 0 };
            let w = Wind { dir: v3(-1.0, 0.0, 0.0), speed: Some(2.2) };
            let frames = 72usize;
            let mut series = vec![vec![0.0f64; frames]; leaves.len()];
            for f in 0..frames {
                let bm = w.bends(&thing, [3.0 + f as f32 / 24.0; 2]);
                for (row, &si) in series.iter_mut().zip(&leaves) {
                    let c = &m.springs[si].corners;
                    row[f] = bm.n[(c.start + c.len() as u32 / 2) as usize].x as f64;
                }
            }
            let hann: Vec<f64> = (0..frames).map(|n| 0.5 * (1.0 - (TAU as f64 * n as f64 / (frames - 1) as f64).cos())).collect();
            let mut pwr = vec![0.0f64; frames / 2 + 1];
            for s in &series {
                let mean = s.iter().sum::<f64>() / frames as f64;
                for (k, bin) in pwr.iter_mut().enumerate().skip(1) {
                    let (mut re, mut im) = (0.0, 0.0);
                    for (n, (&sn_val, &hw)) in s.iter().zip(&hann).enumerate() {
                        let (sn, cs) = (TAU as f64 * k as f64 * n as f64 / frames as f64).sin_cos();
                        let v = (sn_val - mean) * hw;
                        re += v * cs;
                        im -= v * sn;
                    }
                    *bin += re * re + im * im;
                }
            }
            let tot: f64 = pwr[1..].iter().sum();
            let df = 24.0 / frames as f64;
            ((1..pwr.len()).map(|k| k as f64 * df * pwr[k]).sum::<f64>() / tot.max(1e-18)) as f32
        };
        let (bch, brc) = (mean_normal_hz(&beech()), mean_normal_hz(&birch()));
        assert!(brc > bch * 1.8 && brc < 4.5, "birch ({brc:.2} Hz) should tremble noticeably quicker than beech ({bch:.2} Hz)");
    }

    #[test]
    fn meadow_stems_nod_irregularly_and_stay_smooth() {
        let w = Wind { dir: v3(-1.0, 0.0, 0.0), speed: Some(2.2) };
        let frames = 96usize;
        let xs: Vec<f32> = (0..frames).map(|f| w.lean(V3::ZERO, 2.0 + f as f32 / 24.0, 24.0, 17).x * 24.0).collect();
        let lag1: f32 = xs.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / (frames - 1) as f32;
        let lag4: f32 = xs.windows(5).map(|w| (w[4] - w[0]).abs()).sum::<f32>() / (frames - 4) as f32;
        assert!(lag1 > 0.005 && lag1 < 0.25 && lag1 / lag4 < 0.50, "lag1={lag1:.4} lag4={lag4:.4}");
        // Eddy bursts grow and die away: activity is neither always zero nor uniform.
        let win: Vec<f32> = xs.chunks(12).map(|c| c.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>()).collect();
        let lo = win.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = win.iter().copied().fold(0.0f32, f32::max);
        assert!(hi > 2.0 * lo, "meadow sway should rise and fall irregularly: lo={lo:.4} hi={hi:.4}");
    }
}
