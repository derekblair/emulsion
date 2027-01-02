//! A narrow beam of light: a ray with a power that knows how its neighbours
//! run, two across the patch of aperture it came through and two across the
//! light. So it knows its own footprint: small and bright where light
//! converges, wide and faint where it spreads, softened by the size of the
//! light.

use crate::bodies::Inside;
use crate::neighbours::{Bend, Curve, Hues, Neighbours};
use em_base::{hash, V3};

#[derive(Copy, Clone)]
pub struct Beam {
    pub o: V3,
    pub d: V3,
    pub near: Neighbours<V3>,
    /// How its colours part.
    pub hues: Hues<V3>,
    /// Flux carried, lumen.
    pub power: V3,
    /// Shutter time in [0, 1].
    pub s: f32,
    pub inside: Inside,
    /// Names the beam in random decisions.
    pub key: u32,
    /// Decides whether it goes on where there are more faint beams than it takes.
    pub lot: Lot,
    /// The tile of the window it came through.
    pub tile: u32,
    /// Reflections and refractions so far.
    pub bends: u32,
    /// Way since the last of them, and by how much that of the neighbours is
    /// longer, who were bent and arrive somewhere else.
    pub leg: f32,
    pub longer: [f32; 4],
    /// How far it is from the lamp, cm in air, or `ALWAYS` if that is the sun: what
    /// light goes through counts by how much it slows light. And by how much that is where the beam is.
    pub way: f32,
    pub slows: f32,
}

/// Draws those who stay from many neighbours so that they lie evenly apart, and
/// each can stand in for the same piece around it. Drawn blindly they would lie in
/// heaps with holes between, other ones in every frame.
#[derive(Clone, Copy, Default)]
pub struct Lot {
    at: f32,
    way: u32,
}

impl Lot {
    /// The lot of the beam through cell `x`, `y` of a lattice with the name `key`.
    pub fn new(x: u32, y: u32, key: u32) -> Lot {
        // Steps of the plastic number, which fill a square evenly for every share.
        let at = x.wrapping_mul(0xc13f_a9a9).wrapping_add(y.wrapping_mul(0x91e1_0da5));
        Lot { at: (at >> 8) as f32 / (1 << 24) as f32, way: key }
    }

    /// The beam takes one of several ways, like its neighbours.
    pub fn turn(&mut self, way: u32) {
        self.way = hash::combine(self.way, way);
    }

    /// Is it among the `share` that stays?
    pub fn stays(&mut self, share: f32) -> bool {
        if share >= 1.0 {
            return true;
        }
        let u = (self.at + hash::unit(self.way)).fract();
        self.at = u / share.max(1e-30);
        u < share
    }
}

impl Beam {
    /// A beam that sets out from `o`.
    pub fn new(o: V3, d: V3, dp: [V3; 4], dd: [V3; 4], power: V3) -> Beam {
        let inside = Inside::AIR;
        let hues = Hues { dp: [V3::ZERO], dd: [V3::ZERO] };
        Beam { o, d, near: Neighbours { dp, dd }, hues, power, s: 0.0, inside, key: 0, lot: Lot::default(), tile: 0, bends: 0, leg: 0.0, longer: [0.0; 4], way: 0.0, slows: 1.0 }
    }

    /// Travel `t` without meeting anything that matters.
    pub fn pass(&mut self, t: f32) {
        self.o += self.d * t;
        self.leg += t;
        self.way += t * self.slows;
        self.near.pass(t);
        self.hues.pass(t);
    }

    /// Travel to a surface point `p` at distance `t`; origins of neighbouring
    /// rays move along the surface with geometric normal `ng`.
    pub fn arrive(&mut self, t: f32, p: V3, ng: V3) {
        let cos = self.d.dot(ng);
        let cos = cos.abs().max(0.02).copysign(cos);
        self.near.pass(t);
        self.hues.pass(t);
        self.hues.land(self.d, ng, -1.0 / cos);
        let longer = self.near.land(self.d, ng, -1.0 / cos);
        self.longer.iter_mut().zip(longer).for_each(|(l, more)| *l += more);
        self.leg += t;
        self.way += t * self.slows;
        self.o = p;
    }

    /// Go on as `bend` says.
    fn turned(self, c: &Curve<V3>, bend: Bend<f32>, parts: f32) -> Beam {
        let (near, hues) = (self.near.turn(self.d, c, &bend), self.hues.part(self.d, c, &bend, parts));
        Beam { d: bend.apply(self.d, c.n).norm(), near, hues, bends: self.bends + 1, leg: 0.0, longer: [0.0; 4], ..self }
    }

    /// Continue in the mirror direction about the normal of `c`.
    pub fn reflect(self, c: &Curve<V3>) -> Beam {
        self.turned(c, Bend::mirror(self.d.dot(c.n)), 0.0)
    }

    /// Continue refracted; `eta` is the far index over the near one, and `parts`
    /// the part of itself by which it is greater for blue light than for red.
    /// `None` beyond the critical angle.
    pub fn refract(self, c: &Curve<V3>, eta: f32, parts: f32) -> Option<Beam> {
        let (near, cos) = (1.0 / eta, self.d.dot(c.n));
        let deep = 1.0 - near * near * (1.0 - cos * cos);
        (deep > 1e-6).then(|| self.turned(c, Bend::lens(near, cos, -deep.sqrt()), parts))
    }

    /// Distance to the neighbouring beams relative to what blurs them anyway:
    /// the size of the light, and `blur`.
    pub fn gap(&self, blur: f32) -> f32 {
        let across = |v: V3| v - self.d * v.dot(self.d);
        let [a, b, s, t] = self.near.dp.map(across);
        let one = |q: V3| {
            let u = q.norm();
            q.len() / (blur * blur + s.dot(u).powi(2) + t.dot(u).powi(2)).sqrt()
        };
        one(a).max(one(b))
    }

    /// Stand in for `1 / keep` beams like this one.
    pub fn stand_in(&mut self, keep: f32) {
        self.power = self.power / keep;
        for k in 0..2 {
            self.near.dp[k] = self.near.dp[k] / keep.sqrt();
            self.near.dd[k] = self.near.dd[k] / keep.sqrt();
            self.longer[k] /= keep.sqrt();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::v3;

    /// Of a lattice of beams one in forty stays, in two draws: nowhere a hole.
    #[test]
    fn those_who_stay_lie_evenly_apart() {
        let n = 120i32;
        let stays = |x: i32, y: i32| {
            let mut lot = Lot::new(x as u32, y as u32, 7);
            lot.turn(2);
            let first = lot.stays(0.125);
            lot.turn(3);
            first && lot.stays(0.2)
        };
        let all: Vec<(i32, i32)> = (0..n * n).map(|i| (i % n, i / n)).filter(|&(x, y)| stays(x, y)).collect();
        assert!((all.len() as f32 / (n * n) as f32 * 40.0 - 1.0).abs() < 0.1, "{} stay", all.len());
        let hole = (10..n - 10).flat_map(|y| (10..n - 10).map(move |x| (x, y))).map(|(x, y)| all.iter().map(|a| (a.0 - x).pow(2) + (a.1 - y).pow(2)).min().unwrap());
        // Blindly drawn, the widest hole is more than twice as wide.
        let widest = (hole.max().unwrap() as f32).sqrt();
        assert!(widest < 1.3 * 40f32.sqrt(), "a hole of {widest} cells");
    }

    /// Refract into a glass ball, reflect once inside, refract out, and land
    /// on a plane. Returns the landing point.
    fn through_ball(o: V3, d: V3, index: f32, mut beam: Option<&mut Beam>) -> V3 {
        const PARTS: f32 = 1.0;
        let r = 2.0;
        let (mut o, mut d) = (o, d);
        for step in 0..3 {
            let b = o.dot(d);
            let q = (b * b - o.len2() + r * r).max(0.0).sqrt();
            let t = if step == 0 { -b - q } else { -b + q };
            let p = o + d * t;
            let out = p / r;
            let n = if step == 0 { out } else { -out };
            let (a, c) = n.basis();
            let sign = if step == 0 { 1.0 } else { -1.0 };
            let curve = Curve { n, ways: [a, c], slopes: [a * (sign / r), c * (sign / r)] };
            let (eta, parts) = if step == 0 { (index, PARTS) } else { (1.0 / index, -PARTS) };
            let bend = |b: &Beam| if step == 1 { b.reflect(&curve) } else { b.refract(&curve, eta, parts).unwrap() };
            if let Some(b) = beam.as_deref_mut() {
                b.arrive(t, p, out);
                *b = bend(b);
            }
            let ray = Beam { o: p, d, ..plain() };
            (o, d) = (p, bend(&ray).d);
        }
        let t = (-9.0 - o.y) / d.y;
        if let Some(b) = beam {
            b.arrive(t, o + d * t, V3::Y);
        }
        o + d * t
    }

    fn plain() -> Beam {
        Beam::new(V3::ZERO, V3::Y, [V3::ZERO; 4], [V3::ZERO; 4], V3::ONE)
    }

    #[test]
    fn differentials_match_neighbouring_rays() {
        let (o, d) = (v3(0.7, -8.0, 0.4), v3(0.05, 1.0, -0.08).norm());
        let (a, b) = d.basis();
        let h = 1e-2;
        let mut beam = Beam::new(o, d, [a, b, V3::ZERO, V3::ZERO], [V3::ZERO, V3::ZERO, a, b], V3::ONE);
        through_ball(o, d, 1.5, Some(&mut beam));
        let both = |f: &dyn Fn(f32) -> V3| (f(h) - f(-h)) / (2.0 * h);
        let want = [
            both(&|h| through_ball(o + a * h, d, 1.5, None)),
            both(&|h| through_ball(o + b * h, d, 1.5, None)),
            both(&|h| through_ball(o, (d + a * h).norm(), 1.5, None)),
            both(&|h| through_ball(o, (d + b * h).norm(), 1.5, None)),
            // And how light lands for which the glass has another index.
            both(&|h| through_ball(o, d, 1.5 * (1.0 + h), None)),
        ];
        for (k, (got, want)) in beam.near.dp.iter().chain(&beam.hues.dp).zip(want).enumerate() {
            let e = (*got - want).len() / want.len();
            assert!(e < 0.02, "differential {k}: {got:?} instead of {want:?}");
        }
    }
}
