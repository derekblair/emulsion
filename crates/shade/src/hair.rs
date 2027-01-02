//! Physically based scattering for human hair and animal fur.
//!
//! Implements the energy-conserving cylindrical model of Chiang et al. (2016)
//! (building on Marschner 2003 and d'Eon 2011) extended with the cellular
//! animal-hair medulla of Yan et al. (2015, 2017):
//! - Lobe 0 (R): cuticle-shifted dielectric reflection off the outer shaft.
//! - Lobe 1 (TT): forward transmission through the keratin cortex (backlit rim glow).
//! - Lobe 2 (TRT): internal reflection giving the warm coloured secondary sheen.
//! - Lobe 3 (Medulla + p >= 3): diffuse-like scattering inside the air-filled
//!   medulla core plus residual higher-order internal bounces.
//!
//! Evaluated eight lanes at a time in AVX2 with exact closed-form importance
//! sampling and guaranteed energy conservation across all parameters.

use crate::bsdf::{Eval, Outline, Sample};
use crate::fresnel;
use em_base::{sampler, Fx8, Mx8, V3x8, V3};
use std::f32::consts::{FRAC_1_PI, PI, TAU};

/// `sqrt(pi / 8)`, scaling azimuthal roughness to Chiang's logistic width.
const SQRT_PI_8: f32 = 0.626_657_07;
/// `1 / (2 * pi)`.
const INV_TAU: f32 = 0.5 * FRAC_1_PI;

/// Shading inputs for a hair or fur fibre, evaluated eight paths at a time.
#[derive(Copy, Clone, Debug)]
pub struct HairSurface {
    /// Linear base reflectance of the coat, mapped to cortex absorption.
    pub color: V3x8,
    /// Longitudinal roughness (cuticle scale spread), 0.06..1.0.
    pub rough: Fx8,
    /// Azimuthal roughness across the fibre cross-section, 0.12..1.0.
    pub azimuth: Fx8,
    /// Cuticle scale tilt in radians (typically ~3 deg = 0.052 rad).
    pub shift: Fx8,
    /// Medulla-to-fibre radius ratio (0 for human hair, 0.45..0.75 for animal fur).
    pub medulla: Fx8,
    /// Minimum roughness floor carried along bounced paths to suppress fireflies.
    pub blur: Fx8,
}

/// Prepared hair BSDF for eight outgoing directions.
#[derive(Copy, Clone)]
pub struct HairBsdf {
    /// Orthonormal hair frame: `u_t` along hair root->tip, `u_n` towards `wo`
    /// perpendicular to `u_t`, `u_b = u_t x u_n`.
    u_t: V3x8,
    u_n: V3x8,
    u_b: V3x8,
    /// Hit cylinder outward normal in world space (for denoiser guides).
    n: V3x8,
    /// Outgoing longitudinal angle sine/cosine, shifted for each of the 4 lobes.
    sin_to: [Fx8; 4],
    cos_to: [Fx8; 4],
    /// Longitudinal variance `v_p` for R, TT, TRT, and Medulla/residual.
    v: [Fx8; 4],
    /// Azimuthal deflection angle `Phi_p` for R, TT, TRT (wrapped to [-pi, pi]).
    phi_p: [Fx8; 3],
    /// Azimuthal logistic width `s` and its normalisation `tanh(pi / (2s))`.
    s_az: Fx8,
    norm_az: Fx8,
    /// Forward bias of medulla azimuthal scattering in [-0.4, 0.4].
    med_g: Fx8,
    /// Spectral attenuation `A_p` of each lobe (strictly summing to <= 1).
    a: [V3x8; 4],
    /// Sampling probability of each lobe.
    prob: [Fx8; 4],
    /// Longitudinal roughness summary for `Outline` and path spread.
    width: Fx8,
    /// Whether the diffuse/body part (TRT + medulla) has been settled elsewhere.
    skip_body: Mx8,
}

impl HairBsdf {
    /// Build a hair BSDF from cylinder normal `n`, tangent `t` (root->tip),
    /// unit direction to viewer `wo`, and keratin refractive index `eta`.
    #[inline]
    pub fn new(s: &HairSurface, n: V3x8, t: V3x8, wo: V3x8, eta: Fx8) -> HairBsdf {
        let (zero, one) = (Fx8::zero(), Fx8::one());
        let u_t = t.norm();
        let sin_to0 = wo.dot(u_t).clamp(-0.999, 0.999);
        let cos_to0 = cos_from_sin(sin_to0);
        let wo_perp = wo - u_t * sin_to0;
        let (t0, _) = u_t.basis();
        let u_n = V3x8::select(wo_perp.len2().gt(Fx8::splat(1e-8)), wo_perp.norm(), t0);
        let u_b = u_t.cross(u_n);

        // Recover signed cylinder offset h in [-1, 1] from the hit normal.
        let n_un = n.dot(u_n);
        let n_ub = n.dot(u_b);
        let n_len = (n_un * n_un + n_ub * n_ub).max(Fx8::splat(1e-8)).sqrt();
        let h = (n_ub / n_len).clamp(-0.995, 0.995);

        let bm = s.rough.clamp(0.06, 1.0);
        let bn = s.azimuth.clamp(0.12, 1.0);
        let eta = eta.clamp(1.05, 2.5);
        let kappa = s.medulla.clamp(0.0, 0.85);

        // Cortex absorption sigma_a calibrated from linear coat reflectance `color`
        // for physical multi-bounce fur coats (~2-4 bounces over skin):
        // sigma_a = -0.34 * ln(C), giving chord transmittance T ~ C^0.61 so white
        // fur stays luminous while tabby, ginger and black keep true saturation.
        let sigma = v3_ln_clamped(s.color) * Fx8::splat(-0.34);

        // Cuticle scale shifts: R towards root (+2a), TT (-a), TRT (-4a), Medulla (0).
        let a = s.shift.clamp(-0.25, 0.25);
        let shifts = [a * 2.0, -a, a * -4.0, zero];
        let mut sin_to = [sin_to0; 4];
        let mut cos_to = [cos_to0; 4];
        for p in 0..3 {
            (sin_to[p], cos_to[p]) = shift_angle(sin_to0, cos_to0, shifts[p]);
        }

        // Longitudinal variances (Chiang 2016 Eq. 7) with bounce-blur floor.
        let bm2 = bm * bm;
        let bm4 = bm2 * bm2;
        let bm8 = bm4 * bm4;
        let bm20 = bm8 * bm8 * bm4;
        let v_floor = s.blur.sq();
        let v0 = (bm * 0.726 + bm2 * 0.812 + bm20 * 3.7).sq().max(v_floor).max(Fx8::splat(0.004));
        let v1 = (v0 * 0.25).max(v_floor).max(Fx8::splat(0.002));
        let v2 = (v0 * 4.0).max(v_floor).max(Fx8::splat(0.01));
        let v3 = (v2 + 0.35).min(Fx8::splat(2.0));
        let v = [v0, v1, v2, v3];

        // Azimuthal trimmed logistic width (Chiang 2016 Eq. 12).
        let bn2 = bn * bn;
        let bn4 = bn2 * bn2;
        let bn8 = bn4 * bn4;
        let bn22 = bn8 * bn8 * bn4 * bn2;
        let s_az = ((bn * 0.265 + bn2 * 1.194 + bn22 * 5.372) * SQRT_PI_8).clamp(0.04, 4.0);
        let e_pi = fx_exp(-Fx8::splat(PI) / s_az);
        let norm_az = ((one - e_pi) / (one + e_pi)).max(Fx8::splat(1e-6));

        // Refracted angles inside the cylinder (Bravais modified index).
        let gamma_o = fx_asin(h);
        let cos_go = cos_from_sin(h);
        let eta_p = (eta * eta - sin_to0 * sin_to0).max(Fx8::splat(1.0001)).sqrt() / cos_to0;
        let h_t = (h / eta_p).clamp(-0.995, 0.995);
        let gamma_t = fx_asin(h_t);
        let cos_gt = cos_from_sin(h_t);
        let cos_tt = (one - (sin_to0 / eta).sq()).max(Fx8::splat(0.04)).sqrt();

        // Central azimuthal scattering angles Phi_p = 2*p*gamma_t - 2*gamma_o + p*pi.
        let phi_p = [
            wrap_pi(gamma_o * -2.0),
            wrap_pi(gamma_t * 2.0 - gamma_o * 2.0 + PI),
            wrap_pi(gamma_t * 4.0 - gamma_o * 2.0),
        ];

        // Fresnel entry reflectance and cortex/medulla partitioning (Yan 2015/2017).
        let f0 = fresnel::dielectric(cos_to0 * cos_go, eta);
        let inv_f0 = f0.inv();
        let inv_f0_sq = inv_f0 * inv_f0;

        let has_med = kappa.gt(Fx8::splat(0.01));
        let w_m = has_med.select(
            one - h_t.abs().smoothstep((kappa - 0.08).max(zero), kappa + 0.08),
            zero,
        );
        let w_c = w_m.inv();

        // Cortex-only lobes: R, TT, TRT, plus infinite internal residual (p >= 3).
        let t_chord = v3_exp(sigma * (cos_gt * -2.0 / cos_tt));
        let a0 = V3x8::gray(f0);
        let a1 = t_chord * (w_c * inv_f0_sq);
        let a2 = t_chord * t_chord * (w_c * inv_f0_sq * f0);
        let a_res = v3_div_safe((t_chord * t_chord * t_chord) * (w_c * inv_f0_sq * f0 * f0), V3x8::one() - t_chord * f0);

        // Medulla-scattered lobe: traverses the outer cortex shell and scatters
        // through the porous keratin cellular core (adding a tortuous internal
        // path `1.55 * kappa / cos_tt` so pigmented animal fur keeps rich colour
        // saturation while unpigmented white fur stays luminous and translucent).
        let ell_shell = (((one - h_t * h_t).max(zero).sqrt() - (kappa * kappa - h_t * h_t).max(zero).sqrt()).max(zero) * 2.0) / cos_tt;
        let ell_m = ell_shell + kappa * 1.55 / cos_tt;
        let t_med = v3_exp(sigma * (-ell_m));
        // Air-filled pale medulla scatters strongly (~86%); dark melanised fur absorbs more.
        let rho_m = Fx8::splat(0.18) + s.color.luma().clamp(0.0, 1.0).sqrt() * 0.68;
        let tr = t_med * rho_m;
        let a_med = v3_div_safe(tr * (w_m * inv_f0_sq), V3x8::one() - tr * f0);
        let a3 = a_res + a_med;

        let a_arr = [a0, a1, a2, a3];
        let med_g = has_med.select(Fx8::splat(0.22), zero);
        let prob = lobe_probs(&a_arr, Mx8::splat(false));

        HairBsdf {
            u_t,
            u_n,
            u_b,
            n,
            sin_to,
            cos_to,
            v,
            phi_p,
            s_az,
            norm_az,
            med_g,
            a: a_arr,
            prob,
            width: bm.max(s.blur),
            skip_body: Mx8::splat(false),
        }
    }

    pub fn normal(&self) -> V3x8 {
        self.n
    }

    /// Directional albedo split into body (TRT + medulla) and gloss (R + TT).
    pub fn albedo(&self) -> (V3x8, V3x8) {
        (self.a[2] + self.a[3], self.a[0] + self.a[1])
    }

    pub fn body(&self) -> V3x8 {
        self.a[2] + self.a[3]
    }

    pub fn p_body(&self) -> Fx8 {
        self.skip_body.select(Fx8::zero(), self.prob[2] + self.prob[3])
    }

    pub fn skip_body(&mut self, known: Mx8) {
        self.skip_body |= known;
        self.prob = lobe_probs(&self.a, self.skip_body);
    }

    pub fn is_rough(&self, width: f32) -> Mx8 {
        self.width.ge(Fx8::splat(width))
    }

    #[inline]
    pub fn softened(&self, width: Fx8) -> HairBsdf {
        let floor = width.sq();
        let mut h = *self;
        for k in 0..4 {
            h.v[k] = h.v[k].max(floor);
        }
        h.width = h.width.max(width);
        h
    }

    #[inline]
    pub fn outline(&self) -> Outline {
        let (body, gloss) = self.albedo();
        // Primary specular cone direction mirrored around the fibre normal plane.
        let mirrors = (self.u_n - self.u_t * self.sin_to[0]).norm();
        Outline {
            body: body.luma(),
            gloss: gloss.luma(),
            mirrors,
            width: self.width,
        }
    }

    /// Evaluate the hair BSDF * cos(theta) kernel and solid-angle sampling PDF
    /// for incoming direction `wi`.
    #[inline]
    pub fn eval(&self, wi: V3x8) -> Eval {
        let sin_ti = wi.dot(self.u_t).clamp(-0.999, 0.999);
        let cos_ti = cos_from_sin(sin_ti);
        let phi = wi.dot(self.u_b).atan2(wi.dot(self.u_n));

        let m = [0, 1, 2, 3].map(|k| mp(sin_ti, cos_ti, self.sin_to[k], self.cos_to[k], self.v[k]));
        let n = [0, 1, 2].map(|k| trimmed_logistic(wrap_pi(phi - self.phi_p[k]), self.s_az, self.norm_az));
        let n3 = (Fx8::one() - self.med_g * fx_sincos(phi).1) * INV_TAU;

        let f0 = m[0] * n[0];
        let f1 = m[1] * n[1];
        let f2 = m[2] * n[2];
        let f3 = m[3] * n3;

        let glossy = self.a[0] * f0 + self.a[1] * f1;
        let diffuse = self.a[2] * f2 + self.a[3] * f3;
        // Sampling PDF uses uniform azimuth for lobe 3 so inverse-CDF is trivial.
        let pdf = self.prob[0] * f0 + self.prob[1] * f1 + self.prob[2] * f2 + self.prob[3] * (m[3] * INV_TAU);
        Eval { diffuse, glossy, pdf }
    }

    /// Importance-sample an outgoing ray direction across the full sphere.
    #[inline]
    pub fn sample(&self, u: Fx8, v: Fx8, w: Fx8) -> Sample {
        let zero = Fx8::zero();
        // Pick one of the four lobes using `u`, keeping the rescaled remainder `u_rem`
        // as an independent third uniform variable for longitudinal sampling.
        let (is0, u1) = sampler::split(u, self.prob[0]);
        let rem0 = (Fx8::one() - self.prob[0]).max(Fx8::splat(1e-8));
        let (is1_raw, u2) = sampler::split(u1, (self.prob[1] / rem0).clamp(0.0, 1.0));
        let is1 = is1_raw & !is0;
        let rem1 = (self.prob[2] + self.prob[3]).max(Fx8::splat(1e-8));
        let (is2_raw, u3) = sampler::split(u2, (self.prob[2] / rem1).clamp(0.0, 1.0));
        let is2 = is2_raw & !(is0 | is1);
        let is3 = !(is0 | is1 | is2);
        let u_rem = is0.select(u1, is1.select(u2, u3));

        // Selected lobe's longitudinal parameters.
        let sin_to_p = pick4(is0, is1, is2, self.sin_to);
        let cos_to_p = pick4(is0, is1, is2, self.cos_to);
        let vp = pick4(is0, is1, is2, self.v);

        // Exact d'Eon / Chiang longitudinal sampling from M_p.
        let u_long = v.clamp(1e-6, 1.0 - 1e-6);
        let e2v = fx_exp(-Fx8::splat(2.0) / vp);
        let cos_th = (Fx8::one() + vp * fx_ln((u_long + u_long.inv() * e2v).max(Fx8::splat(1e-12)))).clamp(-1.0, 1.0);
        let sin_th = (Fx8::one() - cos_th * cos_th).max(zero).sqrt();
        let (_, cos_ang) = fx_sincos(u_rem * TAU);
        let sin_ti = (-cos_th * sin_to_p + sin_th * cos_ang * cos_to_p).clamp(-0.999, 0.999);
        let cos_ti = cos_from_sin(sin_ti);

        // Exact azimuthal sampling: trimmed logistic for R/TT/TRT, uniform for medulla.
        let dphi = sample_trimmed_logistic(w, self.s_az, self.norm_az);
        let phi_center = is0.select(self.phi_p[0], is1.select(self.phi_p[1], self.phi_p[2]));
        let phi_med = (w * 2.0 - 1.0) * PI;
        let phi = is3.select(phi_med, wrap_pi(phi_center + dphi));
        let (sp, cp) = fx_sincos(phi);

        let wi = (self.u_t * sin_ti + (self.u_n * cp + self.u_b * sp) * cos_ti).norm();
        let e = self.eval(wi);
        let own = V3x8::select(!self.skip_body, e.diffuse, V3x8::zero());
        let f = own + e.glossy;
        let weight = f / e.pdf.max(Fx8::splat(1e-12));
        let ok = e.pdf.gt(Fx8::splat(1e-10)) & weight.max_comp().is_finite();
        let diffuse = is2 | is3;
        Sample {
            wi,
            weight,
            body: own / f.max(V3x8::splat(V3::splat(1e-12))),
            pdf: e.pdf,
            width: diffuse.select(Fx8::one(), self.width),
            mirror: Mx8::splat(false),
            crossed: wi.dot(self.n).lt(zero),
            diffuse,
            valid: ok,
        }
    }
}

#[inline(always)] fn fx_exp(x: Fx8) -> Fx8 { x.exp() }
#[inline(always)] fn fx_ln(x: Fx8) -> Fx8 { x.ln() }
#[inline(always)] fn fx_asin(x: Fx8) -> Fx8 { x.asin() }
#[inline(always)] fn fx_sincos(x: Fx8) -> (Fx8, Fx8) { x.sin_cos() }
#[inline(always)] fn cos_from_sin(s: Fx8) -> Fx8 { (Fx8::one() - s * s).max(Fx8::splat(1e-6)).sqrt() }
#[inline(always)] fn v3_div_safe(num: V3x8, den: V3x8) -> V3x8 { num / den.max(V3x8::splat(V3::splat(1e-4))) }
#[inline(always)] fn pick4(m0: Mx8, m1: Mx8, m2: Mx8, v: [Fx8; 4]) -> Fx8 { m0.select(v[0], m1.select(v[1], m2.select(v[2], v[3]))) }
#[inline(always)] fn v3_exp(v: V3x8) -> V3x8 { V3x8::new(fx_exp(v.x), fx_exp(v.y), fx_exp(v.z)) }

#[inline(always)]
fn shift_angle(sin0: Fx8, cos0: Fx8, shift: Fx8) -> (Fx8, Fx8) {
    let (sa, ca) = fx_sincos(shift);
    let sp = (sin0 * ca + cos0 * sa).clamp(-0.999, 0.999);
    (sp, cos_from_sin(sp))
}

#[inline(always)]
fn v3_ln_clamped(v: V3x8) -> V3x8 {
    V3x8::new(fx_ln(v.x.clamp(1e-4, 0.999)), fx_ln(v.y.clamp(1e-4, 0.999)), fx_ln(v.z.clamp(1e-4, 0.999)))
}

#[inline(always)]
fn lobe_probs(a: &[V3x8; 4], skip_body: Mx8) -> [Fx8; 4] {
    let zero = Fx8::zero();
    let w0 = a[0].luma().max(Fx8::splat(1e-5));
    let w1 = a[1].luma();
    let w2 = skip_body.select(zero, a[2].luma());
    let w3 = skip_body.select(zero, a[3].luma());
    let sum = (w0 + w1 + w2 + w3).max(Fx8::splat(1e-8));
    let inv = sum.recip();
    [w0 * inv, w1 * inv, w2 * inv, w3 * inv]
}

/// Wrap an angle into `[-pi, pi]`.
#[inline(always)]
fn wrap_pi(a: Fx8) -> Fx8 {
    let k = (a * INV_TAU + 0.5).floor();
    a - k * TAU
}

/// Normalised longitudinal scattering `M_p(theta_i, theta_o; v)` using
/// log-shifted scaled Bessel `I_0` so tiny variances never overflow.
#[inline(always)]
fn mp(sin_ti: Fx8, cos_ti: Fx8, sin_to: Fx8, cos_to: Fx8, v: Fx8) -> Fx8 {
    let inv_v = v.recip();
    let a = cos_ti * cos_to * inv_v;
    // cos(theta_i + theta_o) - 1 <= 0 everywhere: exponent never overflows.
    let cos_sum = cos_ti * cos_to - sin_ti * sin_to;
    let ex = fx_exp(((cos_sum - 1.0) * inv_v).max(Fx8::splat(-80.0)));
    let i0s = bessel_i0_scaled(a);
    let denom = (v * (Fx8::one() - fx_exp(-Fx8::splat(2.0) * inv_v))).max(Fx8::splat(1e-8));
    ex * i0s / denom
}

/// Exponentially scaled modified Bessel function `exp(-x) * I_0(x)` for `x >= 0`
/// (Abramowitz & Stegun 9.8.1 and 9.8.2, relative error < 2e-7).
fn bessel_i0_scaled(x: Fx8) -> Fx8 {
    let x = x.max(Fx8::zero());
    let small = x.le(Fx8::splat(3.75));
    // Polynomial for x <= 3.75, multiplied by exp(-x).
    let t = (x * (1.0 / 3.75)).min(Fx8::one());
    let t2 = t * t;
    let i0_lo = Fx8::splat(1.0)
        + t2 * (Fx8::splat(3.515_622_9)
            + t2 * (Fx8::splat(3.089_942_4)
                + t2 * (Fx8::splat(1.206_749_2)
                    + t2 * (Fx8::splat(0.265_973_2)
                        + t2 * (Fx8::splat(0.036_076_8) + t2 * Fx8::splat(0.004_581_3))))));
    let lo = i0_lo * fx_exp(-x);

    // Asymptotic expansion for x > 3.75 (already scaled by exp(-x)).
    let x_hi = x.max(Fx8::splat(3.75));
    let y = Fx8::splat(3.75) / x_hi;
    let poly_hi = Fx8::splat(0.398_942_3)
        + y * (Fx8::splat(0.013_285_92)
            + y * (Fx8::splat(0.002_253_19)
                + y * (Fx8::splat(-0.001_575_65)
                    + y * (Fx8::splat(0.009_162_81)
                        + y * (Fx8::splat(-0.020_577_06)
                            + y * (Fx8::splat(0.026_355_37)
                                + y * (Fx8::splat(-0.016_476_33) + y * Fx8::splat(0.003_923_77))))))));
    let hi = poly_hi / x_hi.sqrt();
    small.select(lo, hi)
}

/// Trimmed logistic density on `[-pi, pi]`, normalised to integrate to 1.
#[inline(always)]
fn trimmed_logistic(phi: Fx8, s: Fx8, norm: Fx8) -> Fx8 {
    let e = fx_exp((-phi.abs() / s).max(Fx8::splat(-60.0)));
    let d = (Fx8::one() + e).sq() * s * norm;
    e / d.max(Fx8::splat(1e-12))
}

/// Exact inverse-CDF sample from the trimmed logistic on `[-pi, pi]`.
fn sample_trimmed_logistic(u: Fx8, s: Fx8, norm: Fx8) -> Fx8 {
    // CDF(-pi) = (1 - norm) / 2, CDF(pi) - CDF(-pi) = norm.
    let p = (Fx8::splat(0.5) * (Fx8::one() - norm) + u.clamp(1e-6, 1.0 - 1e-6) * norm).clamp(1e-6, 1.0 - 1e-6);
    (-s * fx_ln((p.recip() - 1.0).max(Fx8::splat(1e-8)))).clamp(-PI, PI)
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::hash::Rng;

    /// Hair BSDF is strictly energy-conserving and `sample` integrates to the
    /// exact directional albedo predicted by `albedo()`.
    #[test]
    fn hair_bsdf_conserves_energy_and_matches_sampling() {
        for &(color, rough, medulla) in &[
            (V3::new(0.85, 0.80, 0.72), 0.25f32, 0.65f32),
            (V3::new(0.45, 0.28, 0.14), 0.30, 0.45),
            (V3::new(0.05, 0.04, 0.03), 0.20, 0.0),
        ] {
            let hs = HairSurface {
                color: V3x8::splat(color),
                rough: Fx8::splat(rough),
                azimuth: Fx8::splat(0.32),
                shift: Fx8::splat(0.052),
                medulla: Fx8::splat(medulla),
                blur: Fx8::zero(),
            };
            let wo = V3::new(0.3, 0.5, 0.8).norm();
            let n = V3::new(0.2, 0.0, 0.98).norm();
            let bsdf = HairBsdf::new(&hs, V3x8::splat(n), V3x8::splat(V3::Y), V3x8::splat(wo), Fx8::splat(1.55));
            let (bd, gl) = bsdf.albedo();
            let expected = bd.lane(0) + gl.lane(0);
            assert!(expected.max_comp() <= 1.001, "albedo > 1: {expected:?}");
            let mut rng = Rng::new(77);
            let mut sum = V3::ZERO;
            const N: usize = 8192;
            for _ in 0..N {
                let s = bsdf.sample(Fx8::splat(rng.f()), Fx8::splat(rng.f()), Fx8::splat(rng.f()));
                assert!(s.valid.has(0));
                sum += s.weight.lane(0);
            }
            let got = sum / N as f32;
            assert!((got - expected).len() < 0.03, "got {got:?}, expected {expected:?}");
        }
    }
}
