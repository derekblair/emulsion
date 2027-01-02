//! Bright spots: places that lamps light up, used as lamps themselves.
//!
//! A bulb close to a wall or the sun through a window lights a small place,
//! which then lights everything else. Paths from the camera find it only by
//! accident. So rays go out from the lamps beforehand, and every rough path
//! vertex asks one of the places where they landed for its light. Paths still
//! meet such places themselves; both ways are weighed by how likely each was
//! to come by the same light (bidirectional path tracing whose light paths
//! have one vertex), so neither has to be good everywhere.
//!
//! What a place sends to where it is asked from is worked out by the same model
//! of the surface that paths use when they meet it (`Skin`). Narrow highlights
//! are left to them: these are seen from few places, and who asks one does not
//! know whether it is the lamp of that place which is mirrored there.

use crate::bodies::{Crossing, Inside};
use crate::emission::Emission;
use crate::frame::Settings;
use crate::lights::{Facing, Looks};
use crate::matter::Sight;
use crate::media::{offset, offsets};
use crate::path::surface::{look_up, surface, Faces};
use crate::path::{soften, GROUP, WORTH};
use crate::prepare::Prepared;
use crate::veils;
use crate::walk::{walk, Body, Exit, HOME};
use em_base::hash::{combine, unit, Rng};
use em_base::simd::{columns8, fetch};
use em_base::{par, Fx8, Ix8, Mx8, V3x8, LANES, V3};
use em_field::Machine;
use em_geo::{Hit, Ray};
use em_scene::Slot;
use em_shade::bsdf::Bsdf;
use em_shade::Surface;
use std::array::from_fn;
use std::f32::consts::{FRAC_1_PI, PI};

/// Paths for every ray. All paths share the places, so there must be many
/// even where only a few of them shine.
const PATHS: usize = 32;
/// Points in the picture from which the places are judged, by eight looks each.
const POINTS: usize = 128;
/// GGX width from which on places tell of their gloss.
const WIDE: f32 = 0.15;
/// Noise, as variance relative to brightness squared, from which on asking is
/// worth its time. The films tried lie below .2 or above .3.
const UNEVEN: f32 = 0.25;
/// Shutter time at which rays are sent.
const MIDDLE: f32 = 0.5;

#[derive(Default)]
pub struct Spots {
    places: Vec<Place8>,
    /// Of every lane of every one of `places`.
    skins: Vec<Skin>,
    lamps: Vec<Option<Lamp>>,
}

struct Lamp {
    rays: Emission,
    /// How many of its rays there are for every `Place8`.
    sent: f32,
}

/// A lit place on a matte surface.
#[derive(Clone)]
struct Place {
    p: V3,
    n: V3,
    /// Light it sends out along its normal, times its area; roughly, to choose
    /// by.
    light: V3,
    /// How often it is asked, per area, relative to how likely its lamp would
    /// have been asked from there.
    rare: f32,
    skin: Skin,
}

/// What tells how bright a place looks from somewhere: its body, the relative
/// index of refraction, the shading normal, the direction to the lamp, and the
/// light that it gets on an area across that direction.
#[repr(align(32))]
#[derive(Clone, Default)]
struct Skin([[f32; 8]; 3]);

impl Skin {
    /// Light that has gone through the body comes from nowhere: `to` is zero.
    fn new(body: [f32; Surface::BODY], eta: f32, n: V3, to: V3, flux: V3) -> Skin {
        const _: () = assert!(Surface::BODY + 10 <= 24);
        let all = body.into_iter().chain([eta]).chain([n, to, flux].into_iter().flat_map(|v| v.to_array()));
        let mut s = Skin::default();
        s.0.as_flattened_mut().iter_mut().zip(all).for_each(|(s, v)| *s = v);
        s
    }

    /// Light that eight places send towards `wo`, times their area, if no
    /// highlight there is narrower than `blur`.
    fn sent(skins: [&Skin; LANES], wo: V3x8, blur: Fx8) -> V3x8 {
        let columns = [0, 1, 2].map(|k| columns8(skins.map(|s| &s.0[k])));
        let c: &[Fx8] = columns.as_flattened();
        let v = |k: usize| V3x8::new(c[Surface::BODY + k], c[Surface::BODY + k + 1], c[Surface::BODY + k + 2]);
        let (eta, n, to, flux) = (c[Surface::BODY], v(1), v(4), v(7));
        let surf = Surface { blur, ..Surface::of_bodies(from_fn(|k| c[k])) };
        let bsdf = Bsdf::new(&surf, n, V3x8::zero(), wo, eta);
        let (straight, e) = (to.len2().gt(Fx8::zero()), bsdf.eval(to));
        let gloss = V3x8::select(tells_gloss(&surf), e.glossy, V3x8::zero());
        flux * V3x8::select(straight, e.diffuse + gloss, bsdf.pass() * FRAC_1_PI)
    }
}

/// Eight places asked together; spare lanes are dark.
struct Place8 {
    p: V3x8,
    n: V3x8,
    light: V3x8,
    rare: Fx8,
}

/// A place as it answers one path vertex.
#[derive(Default)]
struct Answer {
    /// Way to the place, and which one it is.
    to: V3,
    which: usize,
    /// Share of the light sent this way that arrives, over the chance that the
    /// place was chosen.
    gain: f32,
    /// How bright the place looks.
    radiance: f32,
    /// How often paths come to the place, for a density of one per solid
    /// angle, relative to how often it is asked; more for what they are worth.
    met: f32,
}

/// Places that eight path vertices asked.
pub struct Answers {
    pub looks: Looks,
    radiance: Fx8,
    met: Fx8,
}

/// Share of the light that gets into the body of a surface and out again,
/// roughly: whatever the angle.
#[inline(always)]
fn into_body(s: &Surface) -> Fx8 {
    s.metal.inv() * s.clear.inv() * ((s.spec + s.coat) * 0.09).inv()
}

/// Share that its interface sends back, just as roughly.
#[inline(always)]
fn off_face(s: &Surface) -> V3x8 {
    s.color * s.metal + V3x8::gray(s.metal.inv() * (s.spec + s.coat) * 0.09)
}

/// Where lit places tell of the gloss of their surface too, so that paths which
/// meet them must share it: if it is wide. Clear bodies send light to both
/// sides, but places are asked from one.
#[inline(always)]
pub fn tells_gloss(s: &Surface) -> Mx8 {
    s.rough.sq().ge(Fx8::splat(WIDE)) & s.clear.le(Fx8::zero())
}

impl Answers {
    /// Share of the light that is counted here, if the vertices send out paths
    /// towards the places with density `pdf`.
    #[inline(always)]
    pub fn share(&self, pdf: Fx8) -> Fx8 {
        Fx8::one() / ((pdf * self.met).sq() + 1.0)
    }
}

impl Spots {
    /// None if paths find second-hand light well enough by themselves.
    pub fn new(r: &Prepared, set: &Settings) -> Spots {
        let aim = |l| Emission::new(l, r.lights.openings());
        let lamps: Vec<Option<Emission>> = r.lights.list().iter().map(aim).collect();
        let total: f32 = lamps.iter().flatten().map(|l| l.power).sum();
        if set.exact || total <= 0.0 {
            return Spots::default();
        }
        let rays = (set.paths() / PATHS).clamp(4096, 262_144);
        let send = |b: usize| Sender { r, lamps: &lamps, total, rays }.send(b * GROUP..rays.min((b + 1) * GROUP));
        let mut places = par::map(rays.div_ceil(GROUP), send).concat();
        // Neighbours in the list come from all over the lamps.
        places.sort_by(|a, b| b.light.luma().total_cmp(&a.light.luma()));
        places.truncate(places.iter().take_while(|p| p.light.luma() > 0.0).count());
        let n = places.len().div_ceil(8);
        let groups: Vec<Place8> = (0..n).map(|k| Place8::new(&from_fn(|i| places.get(k + i * n)), n)).collect();
        let skin = |k: usize| places.get(k / LANES + k % LANES * n).map_or(Skin::default(), |p| p.skin.clone());
        let skins = (0..n * LANES).map(skin).collect();
        let sent = |l: Emission| Lamp { sent: rays as f32 * l.power / total / n as f32, rays: l };
        let spots = Spots { places: groups, skins, lamps: lamps.into_iter().map(|l| l.map(sent)).collect() };
        if spots.is_empty() || spots.uneven(r, soften(set)) < UNEVEN { Spots::default() } else { spots }
    }

    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// How much noise paths would have from meeting the places by accident:
    /// the variance of what one path brings to a surface in the picture,
    /// relative to all light there. A third of the picture has more. No
    /// highlight they meet is narrower than `blur`.
    fn uneven(&self, r: &Prepared, blur: f32) -> f32 {
        let mut rng = Rng::new(0x57a1);
        let (mut sights, mut lit) = (vec![], vec![]);
        for (o, n) in r.view.surfaces(&r.matter, POINTS) {
            let mut u = || Fx8::from_array(from_fn(|_| rng.f()));
            let (at, side) = (V3x8::splat(o), V3x8::splat(n));
            let straight = r.lights.at(at, &Facing::matte(side)).sample(u(), (u(), u()));
            let second = self.ask(at, side, Mx8::splat(true), Fx8::splat(blur), (u(), u()));
            for (looks, radiance) in [(straight, Fx8::zero()), (second.looks, second.radiance)] {
                let share = looks.d.dot(side).max(Fx8::zero()) / looks.pdf / LANES as f32;
                let lux = looks.pdf.gt(Fx8::zero()).select(looks.radiance.luma() * share, Fx8::zero());
                for l in 0..LANES {
                    let seed = sights.len() as u32;
                    sights.push(Sight::to_light(o, looks.d.lane(l), looks.dist.lane(l), looks.goal(l), MIDDLE, seed));
                    lit.push((lux.lane(l), radiance.lane(l)));
                }
            }
        }
        r.dim(&mut Machine::default(), &mut sights.iter_mut().collect::<Vec<_>>());
        // By point: all light, second-hand light, and the mean of its square
        // over the paths that a matte surface sends out.
        let each = lit.chunks(2 * LANES).zip(sights.chunks(2 * LANES)).map(|(lit, sights)| {
            let (mut all, mut mean, mut square) = (0.0, 0.0, 0.0);
            for (k, (&(lux, radiance), s)) in lit.iter().zip(sights).enumerate() {
                let lux = lux * s.left.luma();
                all += lux;
                mean += if k < LANES { 0.0 } else { lux };
                square += lux * radiance * PI;
            }
            (all, mean, square)
        });
        let each: Vec<(f32, f32, f32)> = each.collect();
        let whole = each.iter().map(|e| e.0).sum::<f32>() / each.len().max(1) as f32;
        let noise = |&(all, mean, square): &(f32, f32, f32)| (square - mean * mean) / (all.powi(2) + (0.1 * whole).powi(2)).max(1e-12);
        let mut noise: Vec<f32> = each.iter().map(noise).collect();
        noise.sort_by(f32::total_cmp);
        noise.get(noise.len() * 7 / 10).copied().unwrap_or(0.0)
    }

    /// The places that `ask` will look at come from memory far away.
    #[inline(always)]
    pub fn ahead(&self, u: Fx8) {
        u.to_array().iter().for_each(|&u| fetch(&self.places[self.group(u)]));
    }

    #[inline(always)]
    fn group(&self, u: f32) -> usize {
        ((u * self.places.len() as f32) as usize).min(self.places.len() - 1)
    }

    /// Ask places for their light at `x`, where the normals are `n`; `u`
    /// decides which. No highlight seen there is narrower than `blur`.
    pub fn ask(&self, x: V3x8, n: V3x8, lanes: Mx8, blur: Fx8, (u, v): (Fx8, Fx8)) -> Answers {
        let (x, n, u, v, lanes) = (x.to_lanes(), n.to_lanes(), u.to_array(), v.to_array(), lanes.bits());
        let one = |l: usize| (lanes >> l & 1 == 1).then(|| self.one(x[l], n[l], (u[l], v[l]))).flatten().unwrap_or_default();
        let found: [Answer; LANES] = from_fn(one);
        let to = V3x8::from_lanes(|l| found[l].to);
        let dist = to.len();
        let d = to / dist.max(Fx8::splat(1e-6));
        let gain = Fx8::from_array(from_fn(|l| found[l].gain));
        let light = if gain.gt(Fx8::zero()).any() { Skin::sent(from_fn(|l| &self.skins[found[l].which]), -d, blur) * gain } else { V3x8::zero() };
        Answers {
            looks: Looks::at_places(d, dist, light),
            radiance: Fx8::from_array(from_fn(|l| found[l].radiance)),
            met: Fx8::from_array(from_fn(|l| found[l].met)),
        }
    }

    /// One of eight places.
    #[inline(always)]
    fn one(&self, x: V3, n: V3, (u, mut v): (f32, f32)) -> Option<Answer> {
        let (count, group) = (self.places.len(), self.group(u));
        let g = &self.places[group];
        let to = g.p - V3x8::splat(x);
        let near = to.len2().max(Fx8::splat(1e-4)).recip();
        let form = (-to.dot(g.n)).max(Fx8::zero()) * near * near.sqrt();
        let here = to.dot(V3x8::splat(n)).max(Fx8::zero()) * near.sqrt();
        // Those that would light `x` best if nothing were in between.
        let worth = (g.light.luma() * form * here).to_array();
        let sum: f32 = worth.iter().sum();
        if sum <= 0.0 {
            return None;
        }
        v *= sum;
        let mut k = 0;
        for (i, w) in worth.iter().enumerate().filter(|w| *w.1 > 0.0) {
            k = i;
            if v < *w {
                break;
            }
            v -= w;
        }
        let which = group * LANES + k;
        fetch(&self.skins[which]);
        let (to, form, rare) = (to.lane(k), form.lane(k), g.rare.lane(k));
        // Light per place times places per area.
        let radiance = g.light.lane(k).luma() * rare * count as f32;
        Some(Answer { to, which, gain: form * count as f32 * sum / worth[k], radiance, met: form * WORTH / rare })
    }

    /// Share of the light from `lamp` that is left to paths which look along
    /// `d` from lit places `p`, where that lamp would be sampled with density
    /// `pdf` if all was matte: `ask` does not know who asks.
    /// `found` is the density per area with which such paths have met `p`,
    /// over the cosine of `d` there; infinite if `ask` cannot stand in.
    pub fn left(&self, lamp: Ix8, p: V3x8, d: V3x8, pdf: Fx8, found: Fx8) -> Fx8 {
        let could = found.lt(Fx8::splat(f32::INFINITY)) & pdf.gt(Fx8::zero()) & lamp.gt(Ix8::splat(-1));
        if self.is_empty() || !could.any() {
            return Fx8::one();
        }
        let (lamp, p, d) = (lamp.to_array(), p.to_lanes(), d.to_lanes());
        let sent = |l: usize| self.lamps[lamp[l] as usize].as_ref().map_or(0.0, |s| s.sent * s.rays.density(p[l], d[l]));
        let other = Fx8::from_array(from_fn(|l| if could.has(l) { sent(l) } else { 0.0 })) / (pdf * found * WORTH);
        let asked = could & other.gt(Fx8::zero());
        asked.select(Fx8::one() / (other.sq() + 1.0), Fx8::one())
    }
}

struct Sender<'a> {
    r: &'a Prepared<'a>,
    lamps: &'a [Option<Emission>],
    /// Power of all lamps.
    total: f32,
    rays: usize,
}

/// Where a ray has met something, `far` from its lamp.
struct Landing {
    hit: Hit,
    key: u32,
    lamp: u32,
    d: V3,
    far: f32,
}

impl Sender<'_> {
    /// Send some of the rays and collect the places they light.
    fn send(&self, which: std::ops::Range<usize>) -> Vec<Place> {
        let mut machine = Machine::default();
        let mut met: Vec<(u32, Landing)> = which.flat_map(|i| self.ray(i as u32)).map(|l| (self.r.matter.material_at(&l.hit), l)).collect();
        met.sort_by_key(|m| (m.0, m.1.key));
        let mut out = vec![];
        for same in met.chunk_by(|a, b| a.0 == b.0).flat_map(|s| s.chunks(GROUP)) {
            out.extend(self.light(&mut machine, same));
        }
        out
    }

    /// Everything that ray `i` lights.
    fn ray(&self, i: u32) -> Vec<Landing> {
        let key = combine(0x5b07, i);
        let u = |k: u32| unit(combine(key, k));
        // Lamps and directions in turn, evenly spread together.
        let turn = |step: f64| (i as f64 * step).fract() as f32;
        let mut pick = turn(0.819_172_513_4) * self.total;
        let mut lamp = 0;
        for (k, l) in self.lamps.iter().enumerate().filter_map(|(k, l)| Some((k, l.as_ref()?))) {
            lamp = k;
            if pick < l.power {
                break;
            }
            pick -= l.power;
        }
        let Some(l) = &self.lamps[lamp] else { return vec![] };
        let (mut o, d) = l.ray([u(1), u(2), turn(0.671_043_606_7), turn(0.549_700_477_9)]);
        let start = o;
        let (mut out, mut veils) = (vec![], 0);
        while veils < veils::MOST {
            o += d * offset(o);
            let hit = self.r.matter.world.hit(Ray { o, d, tmin: 0.0, tmax: f32::INFINITY }, MIDDLE);
            if hit.item == Hit::NONE {
                break;
            }
            o += d * hit.t;
            let far = if self.r.lights.sun() == Some(lamp as u32) { f32::INFINITY } else { (o - start).len() };
            if self.r.scene.items[hit.item as usize].light.is_none() {
                out.push(Landing { hit, key, lamp: lamp as u32, d, far });
            }
            veils += self.r.matter.lets_by(hit.item) as usize;
            if self.r.matter.hides(hit.item, self.r.lights.goal(lamp as u32)) {
                break;
            }
        }
        out
    }

    /// Light that places of one material send on.
    fn light(&self, machine: &mut Machine, met: &[(u32, Landing)]) -> Vec<Place> {
        let matter = &self.r.matter;
        let m = &matter.materials[met[0].0 as usize];
        let seen = |part: &[(u32, Landing)]| {
            let at = |l: usize| &part[l.min(part.len() - 1)].1;
            Faces::new(matter, from_fn(|l| &at(l).hit), V3x8::from_lanes(|l| at(l).d), Fx8::splat(MIDDLE), Fx8::zero())
        };
        let mut faces: Vec<Faces> = met.chunks(LANES).map(seen).collect();
        let slots = look_up(matter, machine, m, &mut faces);
        let mut sights = vec![];
        let mut out = vec![];
        for (g, (f, part)) in faces.iter().zip(met.chunks(LANES)).enumerate() {
            let mut surf = surface(m, &slots, g);
            let u = |l: usize, k: u32| unit(combine(part[l.min(part.len() - 1)].1.key, k));
            if m.drives(Slot::Haze) {
                surf.pick_lobe(Fx8::from_array(from_fn(|l| u(l, 8))));
            }
            let eta = Crossing::new(matter, m, f.item, f.outside, [Inside::AIR; LANES]).eta;
            let (pass, back) = (into_body(&surf), V3x8::select(tells_gloss(&surf), off_face(&surf), V3x8::zero()));
            let bare = Surface { color: V3x8::zero(), ..surf };
            let solid = slots[Slot::Opacity as usize][g];
            let sss = slots[Slot::Sss as usize][g].to_array();
            let inside: [bool; LANES] = if m.hair.is_some() { [false; LANES] } else { from_fn(|l| u(l, 5) < sss[l]) };
            let (p, up) = (f.at.p, f.ng);
            let o = p + up * offsets(p);
            // Paths ask for the lamp from the same side.
            let both = Mx8::splat(m.lets_light_through()) & !Mx8::from_bits((0..LANES).fold(0, |b, l| b | (inside[l] as u32) << l));
            let lit = self.r.lights.at(o, &Facing::matte(V3x8::select(both, V3x8::zero(), up)));
            let (p, up, o) = (p.to_lanes(), up.to_lanes(), o.to_lanes());
            for (l, (_, from)) in part.iter().enumerate() {
                let (to, o, p, up) = (-from.d, o[l], p[l], up[l]);
                let (radiance, [_, pdf]) = lit.hit(l, from.lamp, to, from.far);
                let Some(Some(lamp)) = self.lamps.get(from.lamp as usize) else { continue };
                let density = lamp.density(o, to) * self.rays as f32 * lamp.power / self.total;
                if density <= 0.0 || pdf <= 0.0 {
                    continue;
                }
                let gets = radiance * (solid.lane(l) / density);
                let (light, gloss) = (gets * (pass.lane(l) * FRAC_1_PI), gets * back.lane(l) * FRAC_1_PI);
                let (color, through, n) = (surf.color.lane(l), surf.through.lane(l), f.n.lane(l));
                let skin = |surf: &Surface, n: V3, to: V3, gets: V3| Skin::new(surf.body(l), eta.lane(l), n, to, gets);
                let rare = density * to.dot(up) / pdf;
                // Seen from the side of `up`, which has this share in what comes.
                let here = |surf: &Surface, up: V3, n: V3, share: f32, light: V3| {
                    let across = gets / (to.dot(up).abs().max(0.02) * share);
                    Place { p: p + up * offset(p), n: up, light, rare, skin: skin(surf, n, to, across) }
                };
                let places = if inside[l] {
                    let body = Body::new(color, m.sss_radius);
                    let (exit, _) = walk(&matter.world, f.item[l], MIDDLE, (p, up), &body, light, HOME, &mut Rng::new(combine(from.key, 6)));
                    // What comes out farther away is known to `Glow`.
                    let exit = exit.filter(|e| !self.r.glow.is_far(f.item[l], (e.p - p).len()));
                    let out = |e: Exit| Place { p: e.p + e.n * offset(e.p), n: e.n, light: light * e.weight, rare, skin: skin(&surf, e.n, V3::ZERO, gets * e.weight) };
                    [exit.map(out), Some(here(&bare, up, n, 1.0, gloss))]
                } else if u(l, 7) < through {
                    [Some(here(&surf, -up, -n, through, light * color)), None]
                } else {
                    [Some(here(&surf, up, n, 1.0 - through, light * color + gloss)), None]
                };
                for place in places.into_iter().flatten().filter(|p| p.light.max_comp() > 0.0) {
                    sights.push(Sight::to_light(o, to, from.far, self.r.lights.goal(from.lamp), MIDDLE, from.key));
                    out.push(place);
                }
            }
        }
        self.r.dim(machine, &mut sights.iter_mut().collect::<Vec<_>>());
        out.iter_mut().zip(&sights).for_each(|(p, s)| p.dim(s.left));
        out
    }
}

impl Place {
    fn dim(&mut self, left: V3) {
        self.light = self.light * left;
        let gets = &mut self.skin.0.as_flattened_mut()[Surface::BODY + 7..][..3];
        gets.iter_mut().zip(left.to_array()).for_each(|(g, l)| *g *= l);
    }
}

impl Place8 {
    /// One of `n` groups.
    fn new(p: &[Option<&Place>; 8], n: usize) -> Place8 {
        let v = |f: fn(&Place) -> V3| V3x8::from_lanes(|i| p[i].map_or(V3::ZERO, f));
        let rare = Fx8::from_array(from_fn(|i| p[i].map_or(0.0, |p| p.rare / n as f32)));
        Place8 { p: v(|p| p.p), n: v(|p| p.n), light: v(|p| p.light), rare }
    }
}
