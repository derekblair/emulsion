//! Thin dispatch enum unifying the layered surface model and the hair/fur BSDF.

use crate::bsdf::{self, Eval, Outline, Sample, Surface};
use crate::hair::{HairBsdf, HairSurface};
use em_base::{Fx8, Mx8, V3x8};

/// Scattering model at a surface hit: either the layered surface model or the
/// cylindrical Chiang+Yan hair and animal-fur model.
#[derive(Copy, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Bsdf {
    Surface(bsdf::Bsdf),
    Hair(HairBsdf),
}

impl Bsdf {
    #[inline]
    pub fn new(s: &Surface, n: V3x8, t: V3x8, wo: V3x8, eta: Fx8) -> Bsdf {
        Bsdf::Surface(bsdf::Bsdf::new(s, n, t, wo, eta))
    }

    #[inline]
    pub fn hair(s: &HairSurface, n: V3x8, t: V3x8, wo: V3x8, eta: Fx8) -> Bsdf {
        Bsdf::Hair(HairBsdf::new(s, n, t, wo, eta))
    }

    #[inline]
    pub fn matte(n: V3x8) -> Bsdf {
        Bsdf::Surface(bsdf::Bsdf::matte(n))
    }

    #[inline]
    pub fn as_surface(&self) -> Option<&bsdf::Bsdf> {
        match self {
            Bsdf::Surface(b) => Some(b),
            Bsdf::Hair(_) => None,
        }
    }

    #[inline]
    pub fn select(m: Mx8, a: &Bsdf, b: &Bsdf) -> Bsdf {
        match (a, b) {
            (Bsdf::Surface(a), Bsdf::Surface(b)) => Bsdf::Surface(bsdf::Bsdf::select(m, a, b)),
            _ => *a,
        }
    }

    #[inline]
    pub fn body(&self) -> V3x8 {
        match self {
            Bsdf::Surface(b) => b.body(),
            Bsdf::Hair(h) => h.body(),
        }
    }

    #[inline]
    pub fn albedo(&self) -> (V3x8, V3x8) {
        match self {
            Bsdf::Surface(b) => b.albedo(),
            Bsdf::Hair(h) => h.albedo(),
        }
    }

    #[inline]
    pub fn pass(&self) -> V3x8 {
        match self {
            Bsdf::Surface(b) => b.pass(),
            Bsdf::Hair(h) => h.body(),
        }
    }

    #[inline]
    pub fn split_body(&mut self, share: Fx8) {
        if let Bsdf::Surface(b) = self {
            b.split_body(share);
        }
    }

    #[inline]
    pub fn skip_body(&mut self, known: Mx8) {
        match self {
            Bsdf::Surface(b) => b.skip_body(known),
            Bsdf::Hair(h) => h.skip_body(known),
        }
    }

    #[inline]
    pub fn strip(&mut self, known: Mx8) {
        if let Bsdf::Surface(b) = self {
            b.strip(known);
        }
    }

    #[inline]
    pub fn is_rough(&self, width: f32) -> Mx8 {
        match self {
            Bsdf::Surface(b) => b.is_rough(width),
            Bsdf::Hair(h) => h.is_rough(width),
        }
    }

    #[inline]
    pub fn softened(&self, width: Fx8) -> Bsdf {
        match self {
            Bsdf::Surface(b) => Bsdf::Surface(b.softened(width)),
            Bsdf::Hair(h) => Bsdf::Hair(h.softened(width)),
        }
    }

    #[inline]
    pub fn eval_softened(&self, width: Fx8, wi: V3x8) -> Eval {
        match self {
            Bsdf::Surface(b) => b.softened(width).eval(wi),
            Bsdf::Hair(h) => h.softened(width).eval(wi),
        }
    }

    #[inline]
    pub fn p_body(&self) -> Fx8 {
        match self {
            Bsdf::Surface(b) => b.p_body(),
            Bsdf::Hair(h) => h.p_body(),
        }
    }

    #[inline]
    pub fn is_pure_mirror(&self) -> Mx8 {
        match self {
            Bsdf::Surface(b) => b.is_pure_mirror(),
            Bsdf::Hair(_) => Mx8::splat(false),
        }
    }

    #[inline]
    pub fn is_see_through(&self) -> Mx8 {
        match self {
            Bsdf::Surface(b) => b.is_see_through(),
            Bsdf::Hair(_) => Mx8::splat(false),
        }
    }

    #[inline]
    pub fn normal(&self) -> V3x8 {
        match self {
            Bsdf::Surface(b) => b.normal(),
            Bsdf::Hair(h) => h.normal(),
        }
    }

    #[inline]
    pub fn diffuse(&self, wi: V3x8) -> V3x8 {
        match self {
            Bsdf::Surface(b) => b.diffuse(wi),
            Bsdf::Hair(h) => h.eval(wi).diffuse,
        }
    }

    #[inline]
    pub fn eval(&self, wi: V3x8) -> Eval {
        match self {
            Bsdf::Surface(b) => b.eval(wi),
            Bsdf::Hair(h) => h.eval(wi),
        }
    }

    #[inline]
    pub fn glint(&self, wi: V3x8, size: f32, tilt: [V3x8; 2]) -> V3x8 {
        match self {
            Bsdf::Surface(b) => b.glint(wi, size, tilt),
            Bsdf::Hair(_) => V3x8::zero(),
        }
    }

    #[inline]
    pub fn outline(&self) -> Outline {
        match self {
            Bsdf::Surface(b) => b.outline(),
            Bsdf::Hair(h) => h.outline(),
        }
    }

    #[inline]
    pub fn both_ways(&self) -> (Mx8, [Sample; 2]) {
        match self {
            Bsdf::Surface(b) => b.both_ways(),
            Bsdf::Hair(_) => {
                let empty = Sample {
                    wi: V3x8::zero(),
                    weight: V3x8::zero(),
                    body: V3x8::zero(),
                    pdf: Fx8::zero(),
                    width: Fx8::one(),
                    mirror: Mx8::splat(false),
                    crossed: Mx8::splat(false),
                    diffuse: Mx8::splat(false),
                    valid: Mx8::splat(false),
                };
                (Mx8::splat(false), [empty, empty])
            }
        }
    }

    #[inline]
    pub fn sample(&self, u: Fx8, v: Fx8, w: Fx8) -> Sample {
        match self {
            Bsdf::Surface(b) => b.sample(u, v, w),
            Bsdf::Hair(h) => h.sample(u, v, w),
        }
    }
}
