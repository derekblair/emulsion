//! From hits to surface properties: geometry at the hit, nested clear bodies,
//! and the material program, up to `GROUP` points at a time.

use super::scatter::Arrival;
use super::{Paths, Tracer, LANES};
use crate::bodies::Crossing;
use crate::matter::Matter;
use em_base::{Fx8, Mx8, V3x8};
use em_field::{Input, Machine, CHUNK};
use em_geo::ripples::RippleAt;
use em_geo::{Contact, Hit};
use em_scene::{Material, Slot, SLOTS};
use em_shade::{Bsdf, HairSurface, Surface};
use std::array::from_fn;
use std::cell::OnceCell;

/// Outputs of a material program for a group of points.
pub(crate) type Slots = [[Fx8; CHUNK]; SLOTS];

/// Eight hits on surfaces of one material, each seen from the side its ray
/// came from.
#[derive(Clone)]
pub(crate) struct Faces {
    pub item: [u32; LANES],
    pub tri: [u32; LANES],
    /// The surface as the object has it, facing outwards.
    pub at: Contact,
    /// The ray arrived from outside the object.
    pub outside: Mx8,
    /// Geometric and shading normals, facing the viewer.
    pub ng: V3x8,
    pub n: V3x8,
    /// How far the latter changes across what a sample stands for, in two ways:
    /// not at all where nobody asks.
    pub tilt: [V3x8; 2],
    /// Analytic object-space ripple curvature `[hxx, hxz, hzz]`, if any.
    pub curv: [Fx8; 3],
    /// Radius of the ray's footprint, in the world and in the object.
    pub foot: Fx8,
    pub foot_o: Fx8,
    id: Fx8,
    facing: Fx8,
    /// Shutter time in [0, 1] for each lane.
    s: Fx8,
    /// The way the rays came.
    d: V3x8,
}

impl Faces {
    /// Where rays with directions `d` and shutter times `s` hit, with
    /// footprints of the radius `foot`.
    #[inline(always)]
    pub fn new(matter: &Matter, hits: [&Hit; LANES], d: V3x8, s: Fx8, foot: Fx8) -> Faces {
        let at = matter.world.contact(hits, s);
        let outside = at.ng.dot(d).lt(Fx8::zero());
        let item = hits.map(|h| h.item);
        let item_id = Fx8::from_array(item.map(|i| matter.ids[i as usize]));
        let id = if at.strand_bits != 0 { at.is_strand().select(at.strand_id(), item_id) } else { item_id };
        Faces {
            item,
            tri: hits.map(|h| h.tri),
            outside,
            ng: V3x8::select(outside, at.ng, -at.ng),
            n: V3x8::select(outside, at.n, -at.n),
            tilt: [V3x8::zero(); 2],
            curv: [Fx8::zero(); 3],
            foot,
            foot_o: foot / at.scale,
            id,
            facing: at.n.dot(d).abs(),
            s,
            d,
            at,
        }
    }

    /// The same surface seen at cosine `facing` to its shading normal.
    pub(crate) fn with_facing(&self, facing: Fx8) -> Faces {
        Faces { facing, ..self.clone() }
    }

    /// The same surface a small `step` further in the world, still without its
    /// relief.
    pub fn moved(&self, step: V3x8) -> Faces {
        let at = self.at.moved(step);
        Faces { n: V3x8::select(self.outside, at.n, -at.n), at, ..self.clone() }
    }

    /// How far the normal changes over a small `step` in the world: that of the
    /// mesh, and that of analytic ripples by their own curvature, so that short
    /// ones need not be looked up again and are never met at chance phases.
    pub(crate) fn turning(&self, step: V3x8) -> V3x8 {
        let there = self.moved(step);
        let way = there.at.po - self.at.po;
        let bent = -V3x8::new(
            self.curv[0] * way.x + self.curv[1] * way.z,
            Fx8::zero(),
            self.curv[1] * way.x + self.curv[2] * way.z,
        );
        let len = bent.len();
        let ripple = V3x8::select(len.gt(Fx8::splat(1e-7)), self.at.normal(bent) * len, V3x8::zero());
        let ripple = V3x8::select(self.outside, ripple, -ripple);
        let smooth = V3x8::select(self.outside, self.at.n, -self.at.n);
        (there.n - smooth) + (ripple - self.n * ripple.dot(self.n))
    }

    /// Turn the shading normals towards `no`, given in object space. A side
    /// of the relief that looks away from the viewer is hidden behind another
    /// that leans as far his way, so that one is what he sees.
    fn bend(&mut self, no: V3x8) {
        let n = self.at.normal(no);
        let n = V3x8::select(self.outside, n, -n);
        self.n = n - self.d * (n.dot(self.d).max(Fx8::zero()) * 2.0);
    }
}

impl Tracer<'_> {
    /// Shade the hits of paths `idx`, which all have material `mat`.
    pub(super) fn shade(&mut self, p: &mut Paths, hits: &[Hit], mat: u32, idx: &[u32], wave: u32) {
        let matter = &self.r.matter;
        let m = &matter.materials[mat as usize];
        let (mut faces, mut arrivals) = (Vec::with_capacity(CHUNK), Vec::with_capacity(CHUNK));
        for idx in idx.chunks(LANES) {
            let here = Mx8::first(idx.len());
            let idx: [u32; LANES] = from_fn(|l| idx[l.min(idx.len() - 1)]);
            let hits = idx.map(|i| &hits[i as usize]);
            let t = Fx8::from_array(hits.map(|h| h.t));
            let foot = Fx8::load_at(&p.spread, &idx).mul_add(t, Fx8::load_at(&p.foot, &idx));
            let f = Faces::new(matter, hits, V3x8::load_at(&p.d, &idx), Fx8::load_at(&p.s, &idx), foot);
            let over = Crossing::new(matter, m, f.item, f.outside, idx.map(|i| p.inside[i as usize]));
            // Where nothing is optically, paths just carry on.
            let past = here & !over.real;
            if past.any() {
                over.store(&mut p.inside, &idx, past);
                p.pass_through(&idx, past, &f);
            }
            arrivals.push(Arrival { idx, active: here & over.real, over });
            faces.push(f);
        }
        if !arrivals.iter().any(|a| a.active.any()) {
            return;
        }
        let slots = look_up(matter, &mut self.machine, m, &mut faces);
        self.tilt(p, m, &arrivals, &slots, &mut faces);
        for (g, (f, a)) in faces.iter().zip(&arrivals).enumerate().filter(|(_, (_, a))| a.active.any()) {
            self.scatter(p, m, f, a, &slots, g, wave);
        }
    }
}

/// Run a material's program on up to `GROUP` points on it, and bend their
/// normals by its relief and any attached gravity-capillary ripples.
pub(crate) fn look_up(matter: &Matter, machine: &mut Machine, m: &Material, faces: &mut [Faces]) -> Slots {
    let mut slots: Slots = from_fn(|k| [Fx8::splat(Slot::DEFAULTS[k]); CHUNK]);
    let slopes: [[OnceCell<V3x8>; CHUNK]; 2] = Default::default();
    // Worked out on demand: only patterns that follow the surface coordinates
    // ask for them.
    let slope = |c: usize, g: usize| *slopes[c][g].get_or_init(|| faces[g].at.slope(c));
    m.program.run(
        machine,
        faces.len(),
        |i, g| {
            let f = &faces[g];
            match i {
                Input::X => f.at.po.x,
                Input::Y => f.at.po.y,
                Input::Z => f.at.po.z,
                Input::Nx => f.at.no.x,
                Input::Ny => f.at.no.y,
                Input::Nz => f.at.no.z,
                Input::U => f.at.u,
                Input::V => f.at.v,
                Input::Ux => slope(0, g).x,
                Input::Uy => slope(0, g).y,
                Input::Uz => slope(0, g).z,
                Input::Vx => slope(1, g).x,
                Input::Vy => slope(1, g).y,
                Input::Vz => slope(1, g).z,
                Input::Wx => f.at.p.x,
                Input::Wy => f.at.p.y,
                Input::Wz => f.at.p.z,
                Input::Id => f.id,
                Input::Foot => f.foot_o,
                Input::Time => if m.ripples.is_some() {
                    (f.s - 0.5).mul_add(Fx8::splat(matter.exposure), Fx8::splat(matter.time))
                } else {
                    Fx8::splat(matter.time)
                },
                Input::Facing => f.facing,
                Input::Up => f.at.n.y,
                Input::Curve => f.at.curvature(),
            }
        },
        |k, g, v| {
            let (least, most) = m.slots[k].range();
            slots[m.slots[k] as usize][g] = v.clamp(least, most);
        },
    );
    if !matter.waters.is_empty() && !m.drives(Slot::Clear) && !m.emits() {
        crate::wet::apply(matter, m, faces, &mut slots);
    }
    let has_relief = m.drives(Slot::ReliefX);
    if let Some(ripples) = &m.ripples {
        let zero = Fx8::zero();
        let one = Fx8::one();
        for (g, f) in faces.iter_mut().enumerate() {
            let hlen = (f.d.x * f.d.x + f.d.z * f.d.z).sqrt().max(Fx8::splat(1e-4));
            let (vx, vz) = (f.d.x / hlen, f.d.z / hlen);
            // Smooth perspective foreshortening along the horizontal sea plane.
            let view_sin = f.d.y.abs().max(Fx8::splat(0.06));
            let foot_par = f.foot_o / view_sin;
            let at = RippleAt {
                p: f.at.po,
                n: f.at.no,
                uv: [f.at.u, f.at.v],
                gap: f.at.spacing(),
                foot: [f.foot_o, foot_par],
                view: [vx, vz],
            };
            let t_s = (f.s - 0.5).mul_add(Fx8::splat(matter.exposure), Fx8::splat(matter.time));
            let out = ripples.eval8(&at, t_s);
            let mut grad = out.grad;
            if has_relief {
                grad += V3x8::new(slots[Slot::ReliefX as usize][g], slots[Slot::ReliefY as usize][g], slots[Slot::ReliefZ as usize][g]);
            }
            let n = f.at.no;
            f.bend((n - (grad - n * grad.dot(n))).norm());
            f.curv = out.curv;
            // Map anisotropic sub-pixel slope variance into BSDF roughness + aniso
            // aligned across/along the view so grazing reflections stretch naturally
            // along the view axis instead of smearing horizontally into matte bands.
            let base_v = slots[Slot::Rough as usize][g].sq().sq();
            let a_perp = (base_v + out.lost_perp * 2.0).sqrt();
            let a_par = (base_v + out.lost_par * 2.0).sqrt();
            let lo = a_perp.min(a_par);
            let hi = a_perp.max(a_par);
            slots[Slot::Rough as usize][g] = (lo * hi).sqrt().sqrt().min(one);
            slots[Slot::Aniso as usize][g] = ((one - lo / hi.max(Fx8::splat(1e-8))) * (1.0 / 0.97)).saturate();
            let t_obj = V3x8::select(a_perp.le(a_par), V3x8::new(-vz, zero, vx), V3x8::new(vx, zero, vz));
            f.at.t = f.at.normal(t_obj);
        }
        return slots;
    }
    if has_relief {
        for (g, f) in faces.iter_mut().enumerate() {
            let grad = V3x8::new(slots[Slot::ReliefX as usize][g], slots[Slot::ReliefY as usize][g], slots[Slot::ReliefZ as usize][g]);
            let n = f.at.no;
            f.bend((n - (grad - n * grad.dot(n))).norm());
        }
    }
    slots
}

/// Widest lobes in which the sun is told apart from all other light. In wider
/// ones it is as soft as that is.
pub(crate) const SMOOTH: f32 = 0.3;

/// Light comes to it from one side only, and nothing shines through (except open
/// water, whose thin crests scatter backlit sunlight while keeping sharp
/// front-surface sun glints).
pub(crate) fn is_opaque(m: &Material) -> bool {
    !m.thin && !m.drives(Slot::Clear) && m.hair.is_none() && (!m.drives(Slot::Through) || m.ripples.is_some())
}

/// Where the image of the sun is light of its own, `Part::Shine`, and no gloss.
pub(crate) fn shines(m: &Material, bsdf: &Bsdf) -> Mx8 {
    Mx8::splat(is_opaque(m)) & !bsdf.is_rough(SMOOTH) & !bsdf.is_pure_mirror()
}

/// Inputs of the surface model for group `g` of a look-up.
pub(crate) fn surface(m: &Material, slots: &Slots, g: usize) -> Surface {
    let slot = |s: Slot| slots[s as usize][g];
    Surface {
        color: V3x8::new(slot(Slot::ColorR), slot(Slot::ColorG), slot(Slot::ColorB)),
        rough: slot(Slot::Rough),
        body_rough: slot(Slot::Rough),
        haze: slot(Slot::Haze),
        metal: slot(Slot::Metal),
        rim: V3x8::splat(m.rim),
        spec: slot(Slot::Spec),
        aniso: slot(Slot::Aniso),
        coat: slot(Slot::Coat),
        coat_rough: slot(Slot::CoatRough),
        blur: Fx8::zero(),
        sheen: slot(Slot::Sheen),
        clear: slot(Slot::Clear),
        through: slot(Slot::Through),
        film: slot(Slot::Film),
        thin: Mx8::splat(m.thin),
    }
}

/// Build a cylindrical hair/fur BSDF for group `g`.
#[inline]
pub(crate) fn hair_bsdf(m: &Material, slots: &Slots, g: usize, blur: Fx8, f: &Faces, wo: V3x8, eta: Fx8) -> Bsdf {
    let slot = |s: Slot| slots[s as usize][g];
    let h = m.hair.unwrap_or_default();
    let medulla = if m.drives(Slot::Medulla) { slot(Slot::Medulla) } else { Fx8::splat(h.medulla) };
    let rough = if m.drives(Slot::Rough) { slot(Slot::Rough) } else { Fx8::splat(0.28) };
    let hs = HairSurface {
        color: V3x8::new(slot(Slot::ColorR), slot(Slot::ColorG), slot(Slot::ColorB)),
        rough,
        azimuth: Fx8::splat(h.azimuth),
        shift: Fx8::splat(h.shift),
        medulla,
        blur,
    };
    Bsdf::hair(&hs, f.n, f.at.t, wo, eta)
}
