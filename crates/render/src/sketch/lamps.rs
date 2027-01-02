//! Light that comes to places straight from lamps, and from windows, which are as
//! good as lamps.
//!
//! How brightly a lamp would light a place if nothing were in the way is worked
//! out without any chance. Looks at single points of lamps only tell which share
//! of that gets through. So surfaces far from any shadow have no grain at all.

use super::meet::Meeting;
use super::places::{Pair, ROUGH};
use super::windows::Window;
use super::MIDDLE;
use crate::lights::{Facing, Looks, Sees};
use crate::matter::Sight;
use crate::media::offsets;
use crate::prepare::Prepared;
use em_base::{Fx8, Mx8, V3x8, LANES, V3};
use em_field::Machine;
use em_scene::LightShape;
use std::f32::consts::FRAC_1_PI;

/// If there are more lamps than this, each place asks one of them.
const FEW: usize = 64;
/// From so many times its size away, one point stands for all of a lamp.
const FAR: f32 = 4.0;
/// Long ones are taken apart into so many at the most.
const PARTS: f32 = 8.0;

/// All lamps of the scene but for the sun, and its windows.
pub struct Lamps {
    /// Those that every place asks, and then the windows.
    each: Vec<Lamp>,
    /// How many of them are lamps.
    first: usize,
    /// There are others, of which it asks one.
    pub many: bool,
    /// Windows, and their numbers from here on.
    windows: Vec<Window>,
    begin: u32,
}

/// Those that are asked together.
#[derive(Copy, Clone)]
pub enum Which {
    Lamps,
    Windows,
    Both,
}

/// A lamp, or a part of one.
struct Lamp {
    /// Its number in the list of lights, or a window's.
    index: u32,
    /// Where the part begins in the unit square of the whole, and how wide and high it is.
    /// The first of them tells what gloss shows of all.
    from: (f32, f32),
    by: (f32, f32),
    middle: V3,
    /// Squared distance from which on it counts as far.
    far2: f32,
    /// The point that stands for it from there, and those that do from nearby, as
    /// `Lights::at_one` takes them.
    one: [(f32, f32); 1],
    four: [(f32, f32); 4],
}

/// What a few lamps send to eight surfaces if nothing is in the way.
pub struct Shine {
    pub all: Pair,
    /// One of them for each, as `at_each` takes it, and the light that the surface sends on from it: if it
    /// was picked by a number, only its colour, of luminance 1.
    pub lamp: [u32; LANES],
    pub sent: V3x8,
}

impl Lamps {
    pub fn new(r: &Prepared, windows: Vec<Window>) -> Lamps {
        // Four points that give the right mean of all that changes evenly.
        let near = 0.5 - 0.5 / 3f32.sqrt();
        let four = [(near, near), (1.0 - near, near), (near, 1.0 - near), (1.0 - near, 1.0 - near)];
        // Parts that are about as wide as they are high.
        let panel = |index: u32, c: V3, u: V3, v: V3| {
            let count = |a: V3, b: V3| (a.len() / b.len()).round().clamp(1.0, PARTS);
            let (nx, ny) = (count(u, v), count(v, u));
            (0..(nx * ny) as usize).map(move |k| {
                let (by, from) = ((1.0 / nx, 1.0 / ny), ((k % nx as usize) as f32 / nx, (k / nx as usize) as f32 / ny));
                let middle = c + u * (2.0 * from.0 + by.0 - 1.0) + v * (2.0 * from.1 + by.1 - 1.0);
                let size2 = (u * by.0).len2() + (v * by.1).len2();
                Lamp { index, from, by, middle, far2: size2 * FAR * FAR, one: [(0.5, 0.5)], four }
            })
        };
        let mut each: Vec<Lamp> = vec![];
        let list = r.lights.list();
        let lamps = list.iter().filter(|l| !matches!(l.shape, LightShape::Sun { .. })).count();
        let many = lamps > FEW;
        for (index, l) in (0..).zip(list).filter(|_| !many) {
            match l.shape {
                LightShape::Rect { c, u, v } => each.extend(panel(index, c, u, v)),
                LightShape::Disc { c, r, .. } | LightShape::Sphere { c, r } => {
                    let four = [0.125, 0.375, 0.625, 0.875].map(|v| (0.5, v));
                    each.push(Lamp { index, from: (0.0, 0.0), by: (1.0, 1.0), middle: c, far2: (r * FAR).powi(2), one: [(0.0, 0.0)], four });
                }
                LightShape::Sun { .. } => (),
            }
        }
        let (first, begin) = (each.len(), list.len() as u32);
        for (index, o) in (begin..).zip(r.lights.openings()) {
            let [c, u, v] = o.axes();
            each.extend(panel(index, c, u, v));
        }
        Lamps { each, first, many, windows, begin }
    }

    fn of(&self, which: Which) -> &[Lamp] {
        match which {
            Which::Lamps => &self.each[..self.first],
            Which::Windows => &self.each[self.first..],
            Which::Both => &self.each,
        }
    }


    /// Are there any that every place asks?
    pub fn any(&self, which: Which) -> bool {
        !self.of(which).is_empty()
    }

    /// Looks at the points `at` of one of them.
    #[inline(always)]
    fn at_one(&self, r: &Prepared, i: u32, p: V3x8, at: (Fx8, Fx8)) -> Looks {
        match i.checked_sub(self.begin) {
            Some(k) => self.windows[k as usize].at(r, p, at),
            None => r.lights.at_one(i, p, at),
        }
    }

    /// The same at the point of it that is seen nearest to `d`, or rather in its middle if
    /// the `lobe` around `d` is a wide one.
    #[inline(always)]
    fn near(&self, r: &Prepared, i: u32, p: V3x8, d: V3x8, lobe: Fx8) -> Looks {
        match i.checked_sub(self.begin) {
            Some(k) => self.windows[k as usize].near(r, p, d, lobe),
            None => r.lights.near(i, p, d, lobe),
        }
    }

    /// Looks at another one from each place, `at` points of its unit square.
    pub fn at_each(&self, r: &Prepared, which: &[u32; LANES], p: V3x8, at: (Fx8, Fx8)) -> Looks {
        let of = which.map(|k| &self.each[k as usize]);
        let within = |at: Fx8, from: fn(&Lamp) -> (f32, f32)| at.mul_add(Fx8::from_array(of.map(|l| from(l).1)), Fx8::from_array(of.map(|l| from(l).0)));
        let at = (within(at.0, |l| (l.from.0, l.by.0)), within(at.1, |l| (l.from.1, l.by.1)));
        let which = &of.map(|l| l.index);
        let window = Mx8::from_bits((0..LANES).fold(0, |m, l| m | ((which[l] >= self.begin) as u32) << l));
        if !window.any() {
            return r.lights.at_each(which, p, at);
        }
        let mut out = if window.all() { Looks::none() } else { r.lights.at_each(&which.map(|i| if i < self.begin { i } else { 0 }), p, at) };
        let mut left = window;
        while let Some(l) = left.each().next() {
            let same = Mx8::from_bits((0..LANES).fold(0, |m, k| m | ((which[k] == which[l]) as u32) << k));
            out = Looks::select(same, &self.windows[(which[l] - self.begin) as usize].at(r, p, at), &out);
            left &= !same;
        }
        out
    }

    /// Looks at one from each place, at the point of it that is seen nearest to `d`.
    pub fn near_each(&self, r: &Prepared, which: &[u32; LANES], p: V3x8, d: V3x8) -> Looks {
        let which = which.map(|k| self.each[k as usize].index);
        let nearest = |i: u32| self.near(r, i, p, d, Fx8::zero());
        let mut out = nearest(which[0]);
        let mut left = Mx8::from_bits((0..LANES).fold(0, |m, l| m | ((which[l] != which[0]) as u32) << l));
        while let Some(l) = left.each().next() {
            let same = Mx8::from_bits((0..LANES).fold(0, |m, k| m | ((which[k] == which[l]) as u32) << k));
            out = Looks::select(same, &nearest(which[l]), &out);
            left &= !same;
        }
        out
    }

    /// What a few of them send there. One is picked by the number `pick`, those more
    /// often that send more, or else the one that sends most.
    pub fn shine(&self, r: &Prepared, m: &Meeting, albedo: &Pair, which: Which, pick: Option<Fx8>) -> Shine {
        let each = self.of(which);
        let (zero, p, n, side) = (Fx8::zero(), m.faces.at.p, m.faces.n, m.side());
        let o = m.bsdf.outline();
        let both = m.m.lets_light_through();
        let matte = albedo.body.max_comp().gt(zero).any();
        // Rough bodies send light back rather than on: against it they are darker.
        let own = m.bsdf.albedo().0.luma();
        let some = own.gt(Fx8::splat(1e-3));
        let body = |d: V3x8| {
            let even = d.dot(n).max(zero) * FRAC_1_PI;
            let sent = if some.any() { some.select(m.bsdf.diffuse(d).luma() / own.max(Fx8::splat(1e-3)), even) } else { even };
            V3x8::gray(if both { sent } else { d.dot(side).gt(zero).select(sent, zero) })
        };
        // Clear gloss is looked into instead.
        let dull = m.lanes & o.width.ge(Fx8::splat(ROUGH)) & albedo.gloss.max_comp().gt(Fx8::splat(0.004));
        let gloss = albedo.gloss.max(V3x8::gray(Fx8::splat(1e-3)));
        // Its lobes, what each counts, and the solid angle that it about fills.
        let main = if dull.any() {
            gloss.luma() / m.bsdf.eval(o.mirrors).glossy.luma().max(Fx8::splat(1e-6))
        } else {
            zero
        };
        let skirt = m.skirt.as_ref().filter(|_| dull.any()).map(|(of, share)| {
            (of, *share, gloss.luma() / of.eval(o.mirrors).glossy.luma().max(Fx8::splat(1e-6)))
        });
        let (mut all, mut sum) = (Pair { body: V3x8::zero(), gloss: V3x8::zero() }, zero);
        let mut mine = vec![(V3x8::zero(), zero); each.len()];
        for (l, mine) in each.iter().zip(&mut mine) {
            let near = (V3x8::splat(l.middle) - p).len2().lt(Fx8::splat(l.far2)) & m.lanes;
            let points = if near.any() { &l.four[..] } else { &l.one[..] };
            let mut light = V3x8::zero();
            for (u, v) in points.iter().filter(|_| matte) {
                let a = self.at_one(r, l.index, p, (Fx8::splat(l.from.0 + l.by.0 * u), Fx8::splat(l.from.1 + l.by.1 * v)));
                let some = a.pdf.gt(zero);
                if some.any() {
                    light += body(a.d) * a.radiance * some.select(a.pdf.recip(), zero);
                }
            }
            let light = light * (l.by.0 * l.by.1 / points.len() as f32);
            all.body += light;
            let mut sent = light * albedo.body;
            if l.from == (0.0, 0.0) && dull.any() {
                let a = self.near(r, l.index, p, o.mirrors, main);
                let some = dull & a.pdf.gt(zero);
                if some.any() {
                    let fills = some.select(a.pdf.recip(), zero);
                    let mut sees = (m.bsdf.eval(a.d).glossy / gloss * fills.min(main)).min(V3x8::one());
                    if let Some((of, share, lobe)) = skirt {
                        let sk = (of.eval(a.d).glossy / gloss * fills.min(lobe)).min(V3x8::one());
                        sees = V3x8::mix(sees, sk, share);
                    }
                    let light = a.radiance * sees;
                    all.gloss += light;
                    sent += light * albedo.gloss;
                }
            }
            *mine = (sent, sent.luma());
            sum += mine.1;
        }
        let aim = pick.map_or(mine.iter().fold(zero, |m, a| m.max(a.1)), |p| p * sum);
        let begins = if let Which::Windows = which { self.first as u32 } else { 0 };
        let (mut lamp, mut sent, mut before, mut open) = ([begins; LANES], V3x8::zero(), zero, Mx8::splat(true));
        for (i, (light, bright)) in (begins..).zip(&mine) {
            let to = before + *bright;
            let here = open & bright.gt(zero) & if pick.is_some() { to.gt(aim) } else { bright.ge(aim) };
            here.each().for_each(|k| lamp[k] = i);
            let of = if pick.is_some() { bright.max(Fx8::splat(1e-20)) } else { Fx8::one() };
            sent = V3x8::select(here, *light / of, sent);
            (before, open) = (to, open & !here);
        }
        Shine { all, lamp, sent }
    }
}

/// Looks at lights that wait for their shadows.
#[derive(Default)]
pub struct Shadows {
    sights: Vec<Sight>,
    /// Which ray asks, and two colours on their way there.
    asked: Vec<(u32, [V3; 2])>,
}

impl Shadows {
    /// Send `light` along the looks `found`, in `lanes`.
    pub fn ask(&mut self, m: &Meeting, lanes: Mx8, found: &Looks, light: [V3x8; 2]) {
        let lanes = lanes & found.pdf.gt(Fx8::zero()) & (light[0] + light[1]).max_comp().gt(Fx8::zero());
        if !lanes.any() {
            return;
        }
        let (p, out) = (m.faces.at.p, m.faces.ng);
        let o = (p + out * offsets(p).copysign(found.d.dot(out))).to_lanes();
        let (d, dist) = (found.d.to_lanes(), found.dist.to_array());
        let light = light.map(|c| c.to_lanes());
        for l in lanes.each() {
            self.sights.push(Sight::to_light(o[l], d[l], dist[l], found.goal(l), MIDDLE, m.idx[l]));
            self.asked.push((m.idx[l], light.map(|c| c[l])));
        }
    }

    /// Hand out the light that was on its way, and which share of it gets through.
    pub fn resolve(&mut self, r: &Prepared, machine: &mut Machine, mut each: impl FnMut(u32, [V3; 2], V3)) {
        r.dim(machine, &mut self.sights.iter_mut().collect::<Vec<_>>());
        for (s, (i, light)) in self.sights.iter().zip(&self.asked).filter(|(s, _)| !s.is_dark()) {
            each(*i, *light, s.left);
        }
        (self.sights.clear(), self.asked.clear());
    }
}

/// Every surface looks at one lamp among many, by three numbers: which, and where
/// on it. The sun is left out.
pub fn at_any(r: &Prepared, m: &Meeting, [pick, u, v]: [Fx8; 3]) -> Looks {
    let o = m.bsdf.outline();
    let facing = Facing { side: m.side(), body: o.body, gloss: o.gloss, mirrors: o.mirrors, width2: o.width.sq(), sees: [Sees::ALL; LANES] };
    r.lights.lamps_at(m.faces.at.p, &facing).sunless(Mx8::splat(true)).sample(pick, (u, v))
}

/// The same at the sun.
pub fn at_sun(r: &Prepared, m: &Meeting, at: (Fx8, Fx8)) -> Looks {
    r.lights.lamps_at(m.faces.at.p, &Facing::matte(m.side())).at_sun(at)
}

/// What surfaces make of the light that they have found, if nothing is in its
/// way.
pub fn shone(m: &Meeting, found: &Looks, albedo: &Pair) -> Pair {
    let e = m.bsdf.eval(found.d);
    let some = found.pdf.gt(Fx8::zero());
    let light = found.radiance * some.select(found.pdf.recip(), Fx8::zero());
    let whole = |sent: V3x8, of: V3x8| sent * light / of.max(V3x8::gray(Fx8::splat(1e-3)));
    Pair { body: whole(e.diffuse, albedo.body), gloss: whole(e.glossy, albedo.gloss) }
}

/// Look at the sun from surfaces, and what they make of its light. In water each
/// stands for an area so many pixels wide: of ripples a point glints fully or, mostly,
/// not at all.
pub fn sunlit(r: &Prepared, m: &Meeting, at: (Fx8, Fx8), albedo: &Pair, pixels: f32) -> (Looks, Pair) {
    let look = at_sun(r, m, at);
    let mut sent = shone(m, &look, albedo);
    if let (true, Some((dir, size)), Some(surf)) = (m.m.ripples.is_some(), r.lights.sun_disc(), m.bsdf.as_surface()) {
        let image = surf.glint_water(V3x8::splat(dir), size, m.area(pixels).map(|side| m.faces.turning(side)));
        let light = look.radiance * look.pdf.gt(Fx8::zero()).select(look.pdf.recip(), Fx8::zero());
        sent.gloss = image * light / albedo.gloss.max(V3x8::gray(Fx8::splat(1e-3)));
    }
    (look, sent)
}

/// The sun counts as so many times as wide as it is, and as much darker: what mirrors it in
/// waves and in drops is met by few rays.
const WIDER: f32 = 3.0;

/// Light of the sun that rays along `d` find where nothing is in their way.
pub fn sun_seen(r: &Prepared, d: V3) -> V3 {
    let sun = r.lights.sun().map(|i| &r.lights.list()[i as usize]);
    sun.map_or(V3::ZERO, |sun| match sun.shape {
        LightShape::Sun { dir, angle } if dir.dot(d) > (angle * WIDER).cos() => sun.emit * (1.0 / (WIDER * WIDER)),
        _ => V3::ZERO,
    })
}

/// What the lamp that a ray has met there sends along it. Those that the camera sees far out
/// of focus, `straight` on, are drawn as discs.
pub fn seen(r: &Prepared, item: u32, o: V3, d: V3, t: f32, straight: bool) -> V3 {
    let lamp = r.scene.items[item as usize].light.filter(|_| !(straight && r.bokeh.darkens(item)));
    lamp.map_or(V3::ZERO, |i| r.lights.radiance(i, o, d, t))
}
