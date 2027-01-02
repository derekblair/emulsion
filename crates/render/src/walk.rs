//! Light below a surface: random walks through scattering bodies.
//!
//! Left to chance most walks into a dark body die inside. These are drawn
//! back to the surface they entered by, along the path light takes through a
//! deep slab (Krivanek and d'Eon 2014, after Dwivedi), in most of their
//! steps; the others go by chance, for bodies that are no slab. Every step is
//! weighed as if any colour and either way could have led there.

use crate::media::offset;
use em_base::hash::Rng;
use em_base::{v3, V3};
use em_geo::{Ray, World};
use std::f32::consts::TAU;

/// Share of steps that are drawn back to the surface: where every way out is
/// welcome, and where light is to cross the body. Of walks drawn back few do,
/// and those weigh so much that they leave stains.
pub const HOME: f32 = 0.6;
pub const ACROSS: f32 = 0.0;
/// Longest walk. What is still inside a very bright body after so many steps
/// lies deep: this power of the body's colour comes out, taken to be where it
/// went in.
const LONGEST: u32 = 256;
const DEEP: i32 = 10;

/// What the inside of a body does to light, by colour.
pub struct Body {
    /// Share of light that comes back out of a deep one.
    color: V3,
    /// Scatterings per cm, counting those that absorb.
    extinct: V3,
    /// Share of light that survives one.
    albedo: V3,
    /// Length over which light fades towards a slab's surface, in free paths,
    /// and the norm of the directions that go with it.
    reach: f32,
    norm: f32,
}

/// Where light entering a scattering body comes out again.
pub struct Exit {
    pub p: V3,
    /// Outward normal at the exit point.
    pub n: V3,
    pub weight: V3,
    /// How far it has come inside.
    pub way: f32,
}

impl Body {
    pub fn color(&self) -> V3 {
        self.color
    }

    /// Distance over which light inside falls to a third, for the colour that
    /// gets farthest, cm.
    pub fn fades(&self) -> f32 {
        let free = |e: f32, a: f32| 1.0 / (e * (3.0 * (1.0 - a)).sqrt().clamp(1e-3, 1.0));
        let (e, a) = (self.extinct, self.albedo);
        free(e.x, a.x).max(free(e.y, a.y)).max(free(e.z, a.z))
    }

    /// A body that shows the diffuse reflectance `color` (inverted after van
    /// de Hulst) and spreads light over about `radius` cm.
    pub fn new(color: V3, radius: V3) -> Body {
        let albedo = color.map(|c| {
            let c = c.clamp(0.0, 0.999);
            let s = 4.097_12 + 4.208_63 * c - (9.592_17 + 41.680_8 * c + 17.712_6 * c * c).sqrt();
            1.0 - s * s
        });
        let extinct = |c: f32, r: f32| 1.0 / (r.max(1e-4) * (1.9 - c + 3.5 * (c - 0.8) * (c - 0.8)));
        let a = albedo.max_comp().clamp(0.2, 0.9999);
        let reach = 1.0 / (1.0 - a.powf(2.442_94 - 0.021_581_3 * a + 0.578_637 / a)).sqrt();
        Body {
            color,
            extinct: v3(extinct(color.x, radius.x), extinct(color.y, radius.y), extinct(color.z, radius.z)),
            albedo,
            reach,
            norm: ((reach + 1.0) / (reach - 1.0)).ln(),
        }
    }
}

/// Walk below the surface of `item`, from `p` with outward normal `n` until
/// out again. `carried` says how much each colour matters to the picture, and
/// `drawn` is the share of steps drawn back. Also tells the number of steps.
#[allow(clippy::too_many_arguments)]
pub fn walk(world: &World, item: u32, s: f32, (p, n): (V3, V3), body: &Body, carried: V3, drawn: f32, rng: &mut Rng) -> (Option<Exit>, u32) {
    if world.items[item as usize].shape.strands.is_some() {
        return (None, 0);
    }
    let carried = carried.max(V3::splat(carried.max_comp() * 1e-3));
    let mut beta = V3::ONE;
    let mut o = p - n * offset(p);
    let mut d = cosine_about(-n, rng);
    // How much likelier than by chance guidance would have picked `d`.
    let mut favour = 1.0;
    let mut guided = rng.f() < drawn;
    let (a, b) = n.basis();
    let mut way = 0.0;
    for step in 1..=LONGEST {
        let w = beta * carried;
        let w = w / (w.x + w.y + w.z).max(1e-20);
        let u = rng.f();
        let e = if u < w.x { body.extinct.x } else if u < w.x + w.y { body.extinct.y } else { body.extinct.z };
        // Free paths towards the surface are stretched, away from it squeezed.
        let stretch = 1.0 - d.dot(n) / body.reach;
        let t = -(1.0 - rng.f()).ln() / (e * if guided { stretch } else { 1.0 });
        let hit = world.hit_item(Ray { o, d, tmin: 0.0, tmax: t }, s, item);
        let out = hit.t.is_finite();
        let t = t.min(hit.t);
        way += t;
        let through = body.extinct.map(|e| (-e * t).exp());
        let steered = body.extinct.map(|e| (-e * stretch * t).exp()) * favour;
        let (gain, chance, steered) = if out {
            (through, through, steered)
        } else {
            let scattered = body.extinct * through;
            (scattered * body.albedo, scattered, body.extinct * steered * stretch)
        };
        beta = beta * gain / w.dot(chance * (1.0 - drawn) + steered * drawn).max(1e-20);
        if out {
            let it = &world.items[item as usize];
            let inv = it.inv_at(s);
            let ng = inv.normal_by_inverse(it.shape.mesh.face_normal(hit.tri as usize, s)).norm();
            let ng = if ng.dot(d) < 0.0 { -ng } else { ng };
            return (Some(Exit { p: o + d * t, n: ng, weight: beta, way }), step);
        }
        o += d * t;
        if step > 4 {
            let q = (beta.max_comp() * 2.0).min(1.0);
            if rng.f() >= q {
                return (None, step);
            }
            beta = beta / q;
        }
        guided = rng.f() < drawn;
        let cos = if guided { body.reach - (body.reach + 1.0) * (-rng.f() * body.norm).exp() } else { 1.0 - 2.0 * rng.f() };
        favour = 2.0 / ((body.reach - cos) * body.norm);
        let (sin, cos_about) = (TAU * rng.f()).sin_cos();
        let r = (1.0 - cos * cos).max(0.0).sqrt();
        d = a * (r * cos_about) + b * (r * sin) + n * cos;
    }
    (Some(Exit { p, n, weight: beta * body.color.map(|c| em_base::power(c, DEEP)), way }), LONGEST)
}

fn cosine_about(n: V3, rng: &mut Rng) -> V3 {
    let (z, turn) = (1.0 - 2.0 * rng.f(), TAU * rng.f());
    let r = (1.0 - z * z).max(0.0).sqrt();
    (n + v3(r * turn.cos(), r * turn.sin(), z) * 0.9999).norm()
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::Xf;
    use em_geo::{shapes, Placed, Shape};
    use std::sync::Arc;

    /// A deep body shows the colour that was asked for, whatever that is.
    #[test]
    fn walks_return_the_wanted_share_of_light() {
        let slab = Arc::new(Shape::new(shapes::rounded_box(v3(400.0, 100.0, 400.0), 0.0, 1)));
        let world = World::new(vec![Placed::new(slab, Xf::ID, Xf::ID)]);
        let start = (v3(0.0, world.bounds().hi.y, 0.0), V3::Y);
        for (c, r) in [(v3(0.1, 0.3, 0.5), v3(0.1, 0.1, 0.1)), (v3(0.95, 0.8, 0.6), v3(0.3, 0.1, 0.05))] {
            let (body, mut rng, n) = (Body::new(c, r), Rng::new(3), 40_000);
            let sum = (0..n).filter_map(|_| walk(&world, 0, 0.0, start, &body, V3::ONE, HOME, &mut rng).0).fold(V3::ZERO, |s, e| s + e.weight);
            let off = sum / n as f32 - c;
            assert!(off.map(f32::abs).max_comp() < 0.015, "{c:?} came out as {:?}", sum / n as f32);
        }
    }

    /// Across three centimetres of wax the same light comes out either way,
    /// but walks left to chance are worth more: they share it evenly.
    #[test]
    fn walks_left_to_chance_carry_light_across() {
        let slab = Arc::new(Shape::new(shapes::rounded_box(v3(400.0, 3.0, 400.0), 0.0, 1)));
        let world = World::new(vec![Placed::new(slab, Xf::ID, Xf::ID)]);
        let (low, start) = (world.bounds().lo.y + 0.01, (v3(0.0, world.bounds().hi.y, 0.0), V3::Y));
        let body = Body::new(V3::splat(0.85), V3::splat(0.17));
        let crossed = |drawn: f32| {
            let mut rng = Rng::new(3);
            let exits = (0..60_000).filter_map(|_| walk(&world, 0, 0.0, start, &body, V3::ONE, drawn, &mut rng).0);
            let (sum, squares) = exits.filter(|e| e.p.y < low).fold((0.0, 0.0), |(s, q), e| (s + e.weight.x, q + e.weight.x.powi(2)));
            (sum, sum * sum / squares)
        };
        let (chance, drawn) = (crossed(ACROSS), crossed(HOME));
        assert!((chance.0 / drawn.0 - 1.0).abs() < 0.1, "{} {}", chance.0, drawn.0);
        assert!(chance.1 > 2.0 * drawn.1, "{} {}", chance.1, drawn.1);
    }
}
