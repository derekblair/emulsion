//! Where beams landed: small elliptical patches of light, and finding the
//! ones that cover a point.

use super::follow::Landing;
use crate::neighbours::{PEAK, REACH, SPECTRUM};
use crate::patches::Patches;
use crate::path::ALWAYS;
use em_base::{Aabb, Fx8, Ix8, Mx8, V3x8, V3};
use std::array::from_fn;
use std::f32::consts::PI;

/// Colours have parted if they lie this many deviations of their patch asunder.
const PARTED: f32 = 0.15;

/// Share of a patch on this side of a line that passes its middle at a
/// distance of `z` radii.
fn share(z: f32) -> f32 {
    let z = z.min(1.0);
    0.5 + (z * (1.0 - z * z).sqrt() * (33.0 + z * z * (8.0 * z * z - 26.0)) + 15.0 * z.asin()) / (15.0 * PI)
}

/// Light a beam brings to the surface it ends on.
#[derive(Copy, Clone)]
pub struct Splat {
    /// What it lies on.
    item: u32,
    at: V3,
    /// Offsets from `at` dotted with these two are in standard deviations
    /// across the beam.
    g: [V3; 2],
    /// Offsets dotted with this stay within one near the surface landed on,
    /// and are positive on its lit side.
    n: V3,
    /// Direction of travel.
    d: V3,
    /// How far it came since it was last bent, and how much further its
    /// neighbours did, one deviation along each of `g`.
    leg: f32,
    longer: [f32; 2],
    /// How far it is from the lamp, `ALWAYS` if that is the sun, and what a
    /// centimetre more along `d` adds.
    way: f32,
    slows: f32,
    /// Flux in the middle through a unit area square to `d`.
    flux: V3,
    half: V3,
}

impl Splat {
    /// Append the footprints of a beam where it landed, blurred by `blur` cm:
    /// one, or one for each spectral band if its colours have parted. Of beams
    /// fainter than `faint` only some are kept, each standing for others like
    /// it.
    #[inline(never)]
    pub fn landed(landing: &Landing, blur: f32, faint: f32, out: &mut Vec<Splat>) {
        let whole = Splat::new(landing, blur, V3::ZERO, V3::ZERO);
        let share = (whole.flux.luma() / faint).min(1.0);
        if !{ landing.beam.lot }.stays(share) {
            return;
        }
        let inv = 1.0 / share;
        let hue = landing.beam.hues.dp[0];
        if hue.dot(whole.g[0]).hypot(hue.dot(whole.g[1])) <= PARTED {
            out.push(Splat { flux: whole.flux * inv, ..whole });
            return;
        }
        for (aside, wide, rgb) in SPECTRUM {
            let s = Splat::new(landing, blur, hue * aside, hue * wide);
            out.push(Splat { flux: s.flux * V3::new(rgb[0], rgb[1], rgb[2]) * inv, ..s });
        }
    }

    /// The footprint of a beam with its middle `aside` of where it landed, and
    /// wider by the deviation `wide`.
    #[inline(never)]
    fn new(landing: &Landing, blur: f32, aside: V3, wide: V3) -> Splat {
        let Landing { beam, n, item } = landing;
        let (a, b) = beam.d.basis();
        let across = |v: V3| (v.dot(a), v.dot(b));
        let (mut xx, mut xy, mut yy) = (blur * blur, 0.0, blur * blur);
        let mut half = V3::splat(blur * blur);
        for v in beam.near.dp.into_iter().chain([wide]) {
            let (x, y) = across(v);
            xx += x * x;
            xy += x * y;
            yy += y * y;
            half += v * v;
        }
        // Cholesky factor of the covariance; its inverse whitens offsets.
        let l11 = xx.sqrt();
        let l21 = xy / l11;
        let l22 = (yy - l21 * l21).max(blur * blur * 1e-2).sqrt();
        let half = half.map(|v| (v * REACH).sqrt());
        let thick = half.len() * 0.35 + 1e-3;
        let g = [a / l11, (b - a * (l21 / l11)) / l22];
        let longer = g.map(|g| beam.near.dp.iter().zip(beam.longer).map(|(v, l)| g.dot(*v) * l).sum());
        // Where neighbours would have to travel backwards there is no light:
        // all of it is on the other side of that line.
        let [u, v]: [f32; 2] = longer;
        let ahead = share(beam.leg / (u.hypot(v) * REACH.sqrt()).max(1e-30));
        Splat {
            item: *item,
            at: beam.o + aside,
            g,
            n: *n / thick,
            d: beam.d,
            leg: beam.leg,
            longer,
            way: beam.way,
            slows: beam.slows,
            flux: beam.power * (PEAK / (l11 * l22 * ahead)),
            half: half + n.map(f32::abs) * thick,
        }
    }

    fn bounds(&self) -> Aabb {
        Aabb::new(self.at - self.half, self.at + self.half)
    }
}

/// Eight patches tested together; spare lanes carry no light.
struct Splat8 {
    item: Ix8,
    at: V3x8,
    g: [V3x8; 2],
    n: V3x8,
    d: V3x8,
    leg: Fx8,
    longer: [Fx8; 2],
    way: Fx8,
    slows: Fx8,
    flux: V3x8,
}

/// Light around a point, as if it all came from one side. That light looks
/// the same on a matte surface as what is really there.
#[derive(Copy, Clone, Debug, Default)]
pub struct Found {
    /// How much crosses a unit area held square to its direction `d`.
    pub flux: V3,
    pub d: V3,
}

/// All patches of a frame, indexed for lookup.
#[derive(Default)]
pub struct Splats(Patches<Splat8>);

impl Splats {
    pub fn new(all: Vec<Splat>) -> Splats {
        Splats(Patches::new(all, |s| s.bounds(), |s| {
            let v = |f: fn(&Splat) -> V3| V3x8::from_lanes(|i| s.get(i).map_or(V3::ZERO, |s| f(s)));
            let f = |f: fn(&Splat) -> f32| Fx8::from_array(from_fn(|i| s.get(i).map_or(0.0, |s| f(s))));
            Splat8 {
                item: Ix8::from_array(from_fn(|i| s.get(i).map_or(-1, |s| s.item as i32))),
                at: v(|s| s.at),
                g: [v(|s| s.g[0]), v(|s| s.g[1])],
                n: v(|s| s.n),
                d: v(|s| s.d),
                leg: f(|s| s.leg),
                longer: [f(|s| s.longer[0]), f(|s| s.longer[1])],
                way: f(|s| s.way),
                slows: f(|s| s.slows),
                flux: v(|s| s.flux),
            }
        }))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// All light arriving on `item` around `p` through glass and off mirrors,
    /// blurred by a deviation of `blur`.
    pub fn around(&self, item: u32, p: V3, blur: f32) -> Found {
        let (mut flux, mut way, mut weight) = (V3::ZERO, V3::ZERO, 0.0);
        self.lighting(item, p, blur, |s, _, f| {
            let w = f.luma();
            let d = s.d * w;
            flux += V3::new(f.x.sum(), f.y.sum(), f.z.sum());
            way += V3::new(d.x.sum(), d.y.sum(), d.z.sum());
            weight += w.sum();
        });
        let len = way.len().max(1e-30);
        Found { flux: flux * (len / weight.max(1e-30)), d: way / len }
    }

    /// How old that light is: the share, by colours, of what has always been there,
    /// and `N` ways that stand for all the rest, each for as much as any other.
    /// `u` decides which those are.
    pub fn ages<const N: usize>(&self, item: u32, p: V3, blur: f32, u: f32) -> (V3, [f32; N]) {
        let mut all: Vec<(f32, f32)> = vec![];
        let (mut sun, mut sum) = (V3::ZERO, V3::ZERO);
        self.lighting(item, p, blur, |s, q, f| {
            let old = s.way.eq(Fx8::splat(ALWAYS));
            let each = |f: V3x8| V3::new(f.x.sum(), f.y.sum(), f.z.sum());
            sum += each(f);
            sun += each(V3x8::select(old, f, V3x8::zero()));
            // Light is as old all over a plane square to the way it goes.
            let (w, way) = (f.luma().to_array(), (s.way + q.dot(s.d) * s.slows).to_array());
            all.extend(way.into_iter().zip(w).filter(|(way, w)| *w > 0.0 && *way != ALWAYS));
        });
        let share = |sun: f32, all: f32| if all > 0.0 { sun / all } else { 0.0 };
        (V3::new(share(sun.x, sum.x), share(sun.y, sum.y), share(sun.z, sum.z)), picked(all, u))
    }
    /// The patches that light the surroundings of `p`, how far it is from the
    /// middle of each, and how much comes from there.
    #[inline(always)]
    fn lighting(&self, item: u32, p: V3, blur: f32, mut each: impl FnMut(&Splat8, V3x8, V3x8)) {
        let reach = blur * REACH.sqrt();
        let (one, c2) = (Fx8::one(), Fx8::splat(blur * blur));
        self.0.near(p, reach, |s| {
            let q = V3x8::splat(p) - s.at;
            // With G the inverse covariance of a patch, that of the blurred
            // patch is G (1 + c2 G)^-1; here within the plane of the two `g`.
            let (x, y) = (q.dot(s.g[0]), q.dot(s.g[1]));
            let (a, b, d) = (c2 * s.g[0].len2() + one, c2 * s.g[0].dot(s.g[1]), c2 * s.g[1].len2() + one);
            let det = a * d - b * b;
            // The neighbour that comes by here most likely.
            let (u, v) = ((x * d - y * b) / det, (y * a - x * b) / det);
            let e = x * u + y * v;
            let (height, slack) = (q.dot(s.n), s.n.len() * reach);
            let near = height.abs().lt(one + slack);
            // What is behind the surface that light ends on lies in shadow,
            // unless it is that surface itself, which may curve away.
            let open = height.gt(-slack) | s.item.eq(Ix8::splat(item as i32));
            // Light that an edge spreads wide does not reach what is behind
            // that edge.
            let ahead = (s.leg + u * s.longer[0] + v * s.longer[1]).gt(Fx8::zero());
            let on: Mx8 = e.lt(Fx8::splat(REACH)) & near & open & ahead;
            if !on.any() {
                return;
            }
            each(s, q, s.flux * on.select((one - e * (1.0 / REACH)).sq() / det.sqrt(), Fx8::zero()));
        });
    }
}

/// `N` of these ways, each of which has a weight, that stand for all of them.
fn picked<const N: usize>(all: Vec<(f32, f32)>, u: f32) -> [f32; N] {
    let sum: f32 = all.iter().map(|(_, w)| w).sum();
    let mut left = all.iter().scan(0.0, |s, (way, w)| {
        *s += w;
        Some((*way, *s))
    });
    let mut now = left.next().unwrap_or((0.0, 0.0));
    from_fn(|k| {
        let want = (k as f32 + u) / N as f32 * sum;
        while let Some(next) = (now.1 < want).then(|| left.next()).flatten() {
            now = next;
        }
        now.0
    })
}

#[cfg(test)]
mod tests {
    use super::super::beam::Beam;
    use super::*;
    use em_base::v3;

    /// The patch of `beam` on a floor, which is the first thing there is.
    fn on_floor(beam: Beam) -> Splat {
        Splat::new(&Landing { beam, n: V3::Y, item: 0 }, 1e-3, V3::ZERO, V3::ZERO)
    }

    /// A lattice of slanted beams lights a floor evenly, at the flux density
    /// they carry, however much it is blurred, and travels as they do.
    #[test]
    fn a_lattice_of_beams_is_even_light() {
        let d = v3(0.6, -0.8, 0.0);
        let (u, v) = (v3(0.8, 0.6, 0.0), V3::Z);
        let step = 0.1;
        let mut all = vec![];
        for i in -40..40 {
            for j in -40..40 {
                // Move each beam along its direction down to the floor.
                let o = u * (i as f32 * step) + v * (j as f32 * step);
                let mut b = Beam::new(o - d * 9.0, d, [u * (0.7 * step), v * (0.7 * step), V3::ZERO, V3::ZERO], [V3::ZERO; 4], V3::ONE);
                b.arrive(9.0 - o.y / d.y, v3(o.x - o.y / d.y * d.x, 0.0, o.z), V3::Y);
                all.push(on_floor(b));
            }
        }
        let s = Splats::new(all);
        for k in 0..50usize {
            let p = v3((k * 7 % 50) as f32 * 0.03 - 0.7, 0.0, k as f32 * 0.03 - 0.7);
            let f = s.around(0, p, [0.0, 0.2][k % 2]);
            assert!((f.flux.x * step * step - 1.0).abs() < 0.02, "{:?}", f.flux.x * step * step);
            assert!((f.d - d).len() < 1e-3, "{:?}", f.d);
        }
        assert!(s.around(0, v3(0.0, 0.4, 0.0), 0.0).flux == V3::ZERO, "light must stay on the floor");
        assert!(s.around(0, v3(9.0, 0.0, 0.0), 0.0).flux == V3::ZERO);
    }

    /// From an edge, where its neighbours start as well, a beam lights
    /// nothing behind that edge; from the flat foot of a glass just above the
    /// floor, where they start beside it, it does.
    #[test]
    fn no_light_behind_the_place_it_was_sent_on_from() {
        let d = v3(0.8, -0.6, 0.0);
        let lit = |leg: f32, dp: [V3; 4], dd: [V3; 4], back: f32| {
            let mut b = Beam::new(-d * leg, d, dp, dd, V3::ONE);
            b.arrive(leg, V3::ZERO, V3::Y);
            Splats::new(vec![on_floor(b)]).around(0, v3(-back, 0.0, 0.0), 0.0).flux.x > 0.0
        };
        let (none, wide) = ([V3::ZERO; 4], [v3(0.6, 0.8, 0.0) * 2.0, V3::Z * 2.0, V3::ZERO, V3::ZERO]);
        assert!(lit(2.0, none, wide, 1.0) && !lit(2.0, none, wide, 3.0));
        assert!(lit(0.01, [V3::X * 2.0, V3::Z * 2.0, V3::ZERO, V3::ZERO], none, 3.0));
    }

    /// A wide patch lights what stands on the floor and the floor where it
    /// bends down, but not a thing below it.
    #[test]
    fn no_light_through_the_surface_it_ends_on() {
        let mut b = Beam::new(V3::Y * 5.0, -V3::Y, [V3::X, V3::Z, V3::ZERO, V3::ZERO], [V3::ZERO; 4], V3::ONE);
        b.arrive(5.0, V3::ZERO, V3::Y);
        let s = Splats::new(vec![on_floor(b)]);
        let lit = |item: u32, y: f32| s.around(item, v3(0.0, y, 0.0), 0.0).flux.x > 0.0;
        assert!(lit(0, -0.3) && lit(1, 0.3) && !lit(1, -0.3));
    }
}
