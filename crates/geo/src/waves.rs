//! The surface of open water as a sum of waves, drawn at random from the
//! spectrum that a wind raises over a stretch of water.
//!
//! JONSWAP spectrum with Donelan and Banner's spreading, heights limited by
//! what the fetch allows; particles move in circles, which makes crests sharp
//! and troughs wide. Lengths are cm, times seconds, the wind in m/s.

use em_base::hash::Rng;
use em_base::{par, Fx8, V3, V3x8};
use std::f32::consts::TAU;

const G: f32 = 9.81;
/// Surface tension over density, m³/s².
const SKIN: f32 = 7.2e-5;
/// Waves in the sum, and the shortest of them in metres.
const COUNT: usize = 576;
const SHORTEST: f32 = 0.05;
/// Waves shorter than this do not break, metres.
const BREAKING: f32 = 0.6;
/// Moments in the past at which a crest may have left foam, seconds.
const LAGS: [f32; 6] = [0.0, 0.35, 0.8, 1.5, 2.6, 4.2];
/// How far particles follow their circles sideways. All the way, the sum of
/// so many waves folds over at some crests.
const CHOP: f32 = 0.85;
/// Wind that ruffles all of the water, m/s, and the one from which on it does so
/// nearly alike everywhere. Less leaves calm lanes between the patches it
/// strikes.
const RUFFLES: f32 = 2.0;
const EVENLY: f32 = 4.0;
/// Winds, m/s, below which there are no ripples and from which on they are as
/// steep as longer waves: friction has to overcome the skin that the water of
/// every coast carries, and that breaks up at 7 m/s (after Elfouhaily et al.
/// 1997, and Cox and Munk for the skin). And lengths, metres, up to which waves
/// count as ripples and from which on they do not.
const RIPPLING: [f32; 2] = [2.3, 7.0];
const RIPPLES: [f32; 2] = [0.12, 0.6];
/// Wind of the days before, m/s, whose waves still run.
const BEFORE: f32 = 10.0;
/// Seconds in which foam fades to a third.
const FOAM_LIFE: f32 = 2.0;

/// What raised the waves.
#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    /// Speed 10 m above the water, and the horizontal unit vector it blows to.
    pub wind: f32,
    pub dir: V3,
    /// Open water upwind, km.
    pub fetch: f32,
    /// Height of old waves arriving from elsewhere, metres.
    pub swell: f32,
}

/// One wave: `a cos(k·x - w t + phase)`.
#[derive(Copy, Clone)]
struct Wave {
    /// Wave vector, rad/cm, and its unit direction.
    kx: f32,
    kz: f32,
    ux: f32,
    uz: f32,
    /// Amplitude, cm.
    a: f32,
    w: f32,
    phase: f32,
    length: f32,
}

/// Water at some points: where its particles are, and how that changes.
pub struct Surface {
    pub p: Vec<V3>,
    pub n: Vec<V3>,
    /// Way of each particle until the end of the exposure.
    pub motion: Vec<V3>,
    /// Change in each surface normal until the end of the exposure.
    pub normal_motion: Vec<V3>,
    /// Share covered by foam, 0 to 1, and how ruffled the water is by the wind
    /// there, 1 on the average.
    pub skin: Vec<[f32; 2]>,
}

pub struct Waves {
    /// Longest first.
    waves: Vec<Wave>,
    /// Slow swells of the wind that ruffle the water here and there, how much
    /// more or less than the mean they may, and what is left between them.
    gusts: Vec<Wave>,
    patchy: f32,
    calm: f32,
    /// Mean square slope that an octave of short waves adds, were ripples as
    /// steep as the others, and how steep they are compared with that.
    octave: f32,
    ripples: f32,
    /// How rare a crest must be to break, in standard deviations.
    rare: f32,
}

/// Angular frequency of waves with `k` rad/m on deep water.
fn frequency(k: f32) -> f32 {
    (G * k + SKIN * k * k * k).sqrt()
}

/// Wave number, rad/m, for an angular frequency.
fn number(w: f32) -> f32 {
    let mut k = w * w / G;
    for _ in 0..12 {
        k = w * w / (G + SKIN * k * k);
    }
    k
}

/// Share of the sea covered by whitecaps (Callaghan 2008).
fn whitecaps(wind: f32) -> f32 {
    if wind < 3.7 {
        0.0
    } else if wind < 10.2 {
        3.18e-5 * (wind - 3.7).powi(3)
    } else {
        4.82e-6 * (wind + 1.98).powi(3)
    }
}

/// How many standard deviations a normal variable exceeds with probability
/// `p` (Abramowitz and Stegun 26.2.23).
fn deviations(p: f32) -> f32 {
    let t = (-2.0 * p.clamp(1e-6, 0.5).ln()).sqrt();
    t - (2.515_517 + 0.802_853 * t + 0.010_328 * t * t) / (1.0 + 1.432_788 * t + 0.189_269 * t * t + 0.001_308 * t * t * t)
}

/// Raise the short waves until all slopes together have the mean square
/// `slope`. The spectrum fits heights, which the long waves make up; measured
/// slopes (Cox and Munk 1954) are up to three times what its tail contains.
/// Every octave gets the same share: were it more for the shortest, the water
/// would look like cloth.
fn steepen(waves: &mut [Wave], peak: f32, slope: f32) {
    let raised = |w: &Wave, k: f32| w.a * (1.0 + (k - 1.0) * ((w.w / (1.5 * peak)).ln()).clamp(0.0, 1.0));
    let sum = |k: f32| waves.iter().map(|w| (raised(w, k) * TAU / w.length).powi(2) * 0.5).sum::<f32>();
    let (mut lo, mut hi) = (1.0, 8.0);
    for _ in 0..24 {
        let k = 0.5 * (lo + hi);
        *if sum(k) < slope { &mut lo } else { &mut hi } = k;
    }
    waves.iter_mut().for_each(|w| w.a = raised(w, lo));
}

/// How much of its height a wave of some length, metres, has when ripples are
/// only so steep.
fn lowered(length: f32, ripples: f32) -> f32 {
    let short = ((RIPPLES[1] / length).ln() / (RIPPLES[1] / RIPPLES[0]).ln()).clamp(0.0, 1.0);
    1.0 + (ripples - 1.0) * short
}

impl Waves {
    pub fn new(at: &Weather, seed: u32) -> Waves {
        let u = at.wind.max(0.3);
        // Waves stop growing where they outrun the wind.
        let grown = |u: f32| (at.fetch * 1000.0).min(1737.0 * u * u);
        let highest = |u: f32| (22.0 * (G * G / (u * grown(u))).powf(1.0 / 3.0)).max(0.855 * G / u);
        let (fetch, peak) = (grown(u), highest(u));
        let mut r = Rng::new(seed);
        let turn = at.dir.z.atan2(at.dir.x);
        let make = |w: f32, a: f32, way: f32, r: &mut Rng| {
            let k = number(w);
            let (uz, ux) = way.sin_cos();
            Wave { kx: ux * k * 0.01, kz: uz * k * 0.01, ux, uz, a, w, phase: r.f() * TAU, length: TAU / k * 100.0 }
        };
        let calm = (u / RUFFLES).min(1.0);
        let sea_shape = ((u - 1.5) / 1.5).clamp(0.0, 1.0);
        let energy = |w: f32| {
            let s = if w <= peak { 0.07 + 0.02 * sea_shape } else { 0.09 + 0.03 * sea_shape };
            let bump = (-(w - peak).powi(2) / (2.0 * (s * peak).powi(2))).exp();
            let gam = 3.3 - 1.3 * sea_shape;
            let knee = 2.0 * sea_shape * peak;
            w.powi(-4) / (w + knee) * (-(1.25 - 0.10 * sea_shape) * (peak / w).powi(4)).exp() * gam.powf(bump)
        };
        let (lo, hi) = (((0.70 - 0.18 * sea_shape) * peak).ln(), frequency(TAU / SHORTEST).ln());
        let step = (hi - lo) / COUNT as f32;
        let mut waves: Vec<Wave> = (0..COUNT)
            .map(|i| {
                let w = (lo + (i as f32 + r.f()) * step).exp();
                // Rayleigh distributed heights, as real records show.
                let a = (2.0 * energy(w) * w * step * (-(1.0 - r.f()).ln()).min(4.0)).sqrt();
                let q = w / peak;
                let b = if q < 0.95 {
                    2.61 * q.powf(1.3)
                } else if q < 1.6 {
                    2.28 * q.powf(-1.3)
                } else {
                    10f32.powf(-0.4 + 0.8393 * (-0.567 * (q * q).ln()).exp())
                };
                let spread = ((2.0 * r.f() - 1.0) * (b * std::f32::consts::PI).tanh()).atanh() / b;
                make(w, a, turn + spread, &mut r)
            })
            .collect();
        // The formula fixes the shape; the height follows from growth laws.
        // They were fitted to winds that ruffle all of the water: light airs
        // do so only here and there, and a lake becomes a mirror.
        let tall = (0.0016 * u * (fetch / G).sqrt()).min(0.22 * u * u / G) * calm;
        let now = 4.0 * waves.iter().map(|w| w.a * w.a * 0.5).sum::<f32>().sqrt();
        waves.iter_mut().for_each(|w| w.a *= tall / now * 100.0);
        steepen(&mut waves, peak, 0.85 * (0.003 + 0.005_12 * u) * calm * calm);
        let near = waves.iter().filter(|w| w.length > 6.0 && w.length < 96.0);
        let octave = near.map(|w| (w.a * TAU / w.length).powi(2) * 0.5).sum::<f32>() / 4.0;
        // Glints on long waves are strokes along their crests. As many ripples
        // as in a fresh wind would break them up into dots.
        let ripples = ((u - RIPPLING[0]) / (RIPPLING[1] - RIPPLING[0])).clamp(0.0, 1.0);
        waves.iter_mut().for_each(|w| w.a *= lowered(w.length * 0.01, ripples));
        if at.swell > 0.0 {
            const N: usize = 24;
            let side = turn + 0.7;
            // Long on a sea, short on a pond.
            let long = TAU / number(highest(BEFORE));
            let mut weights = [0.0f32; N];
            let mut w_sum = 0.0f32;
            for w in &mut weights {
                *w = (-(1.0 - r.f()).max(1e-4).ln()).min(4.0);
                w_sum += *w;
            }
            for (i, &wt) in weights.iter().enumerate() {
                let length = long * 0.63 * 1.9f32.powf((i as f32 + r.f()) / N as f32);
                let a = at.swell * 100.0 / 4.0 * (2.0 * wt / w_sum).sqrt();
                let way = side + 0.22 * r.gauss();
                waves.push(make(frequency(TAU / length), a, way, &mut r));
            }
        }
        waves.retain(|w| w.a > 0.0);
        waves.sort_by(|a, b| b.length.total_cmp(&a.length));
        const GUSTS: usize = 18;
        let gusts = (0..GUSTS)
            .map(|_| {
                let length = 900.0 * 60f32.powf(r.f());
                let (uz, ux) = (turn + 0.9 * r.gauss()).sin_cos();
                let k = TAU / length;
                // They travel with the wind.
                let w = k * u * 100.0 * 0.8;
                Wave { kx: ux * k, kz: uz * k, ux, uz, a: 0.115, w, phase: r.f() * TAU, length }
            })
            .collect();
        let even = (u / EVENLY).min(1.0);
        // Whitecaps require waves tall enough to break, not tiny fetch-limited chop.
        let breaking = ((tall - 0.12) / 0.20).clamp(0.0, 1.0);
        Waves { waves, gusts, patchy: 2.6 - 2.1 * even, calm: 0.05 + 0.4 * even, octave, ripples, rare: deviations(whitecaps(u) * breaking) }
    }
}

/// One wave prepared for a frame, with all time-dependent values worked out once.
#[derive(Copy, Clone)]
struct WaveAt {
    kx: f32,
    kz: f32,
    phase: f32,
    a: f32,
    length: f32,
    neg_ux: f32,
    neg_uz: f32,
    neg_ux_kx: f32,
    neg_uz_kz: f32,
    neg_ux_kz: f32,
    sd: f32,
    cd: f32,
}

/// Extra constants for waves long enough to break, used only when whitecaps can form.
#[derive(Copy, Clone)]
struct BreakAt {
    k: f32,
    /// Sine and cosine of `w * lag` for every non-zero lag in `LAGS`.
    lags: [(f32, f32); LAGS.len() - 1],
}

/// One wind gust prepared for a frame.
#[derive(Copy, Clone)]
struct GustAt {
    kx: f32,
    kz: f32,
    phase: f32,
    a: f32,
}

/// All wave data prepared once per frame before visiting vertices.
struct Prepared {
    gusts: Vec<GustAt>,
    waves: Vec<WaveAt>,
    lengths: Vec<f32>,
    breaks: Vec<BreakAt>,
    /// Index of the first wave shorter than 300 cm (ruffled by gusts).
    long_end: usize,
    /// Index of the first wave not longer than `BREAKING` (cannot break).
    break_end: usize,
    patchy: f32,
    calm: f32,
    rare: f32,
    foam_decay: [f32; LAGS.len()],
}

/// Running sums across waves for eight vertices at once.
struct Sums {
    d: V3x8,
    later: V3x8,
    hx: Fx8,
    hz: Fx8,
    lhx: Fx8,
    lhz: Fx8,
    dxx: Fx8,
    dzz: Fx8,
    dxz: Fx8,
    steep: Fx8,
    past: [[Fx8; 3]; LAGS.len() - 1],
}

impl Sums {
    #[inline(always)]
    fn zero() -> Sums {
        let z = Fx8::zero();
        Sums {
            d: V3x8::zero(),
            later: V3x8::zero(),
            hx: z,
            hz: z,
            lhx: z,
            lhz: z,
            dxx: z,
            dzz: z,
            dxz: z,
            steep: z,
            past: [[z; 3]; LAGS.len() - 1],
        }
    }

    #[inline(always)]
    fn add<const RUFFLED: bool, const FULL: bool, const FOAM: bool>(
        &mut self,
        waves: &[WaveAt],
        breaks: &[BreakAt],
        x: Fx8,
        z: Fx8,
        half: Fx8,
        gust: Fx8,
    ) {
        let one = Fx8::one();
        for (idx, w) in waves.iter().enumerate() {
            let mut a = Fx8::splat(w.a);
            if RUFFLED {
                a = a * gust;
            }
            if !FULL {
                let shown = half.mul_sub(Fx8::splat(w.length), one).saturate();
                a = a * shown;
            }
            let phase = x.mul_add(Fx8::splat(w.kx), z.mul_add(Fx8::splat(w.kz), Fx8::splat(w.phase)));
            let (s, c) = phase.sin_cos();
            let (sa, ca) = (s * a, c * a);
            let (neg_ux, neg_uz) = (Fx8::splat(w.neg_ux), Fx8::splat(w.neg_uz));
            self.d.x = sa.mul_add(neg_ux, self.d.x);
            self.d.y = self.d.y + ca;
            self.d.z = sa.mul_add(neg_uz, self.d.z);
            let (sd, cd) = (Fx8::splat(w.sd), Fx8::splat(w.cd));
            // A moment later the phase is smaller by w dt.
            let sl = sa.mul_sub(cd, ca * sd);
            let cl = ca.mul_add(cd, sa * sd);
            self.later.x = sl.mul_add(neg_ux, self.later.x);
            self.later.y = self.later.y + cl;
            self.later.z = sl.mul_add(neg_uz, self.later.z);
            self.hx = sa.mul_add(Fx8::splat(-w.kx), self.hx);
            self.hz = sa.mul_add(Fx8::splat(-w.kz), self.hz);
            self.lhx = sl.mul_add(Fx8::splat(-w.kx), self.lhx);
            self.lhz = sl.mul_add(Fx8::splat(-w.kz), self.lhz);
            let (neg_ux_kx, neg_uz_kz, neg_ux_kz) = (Fx8::splat(w.neg_ux_kx), Fx8::splat(w.neg_uz_kz), Fx8::splat(w.neg_ux_kz));
            self.dxx = ca.mul_add(neg_ux_kx, self.dxx);
            self.dzz = ca.mul_add(neg_uz_kz, self.dzz);
            self.dxz = ca.mul_add(neg_ux_kz, self.dxz);
            if FOAM {
                let b = &breaks[idx];
                let ak = a * b.k;
                self.steep = ak.mul_add(ak, self.steep);
                for (q, &(sl, cl)) in self.past.iter_mut().zip(&b.lags) {
                    let was = ca.mul_sub(Fx8::splat(cl), sa * sl);
                    q[0] = was.mul_add(neg_ux_kx, q[0]);
                    q[1] = was.mul_add(neg_uz_kz, q[1]);
                    q[2] = was.mul_add(neg_ux_kz, q[2]);
                }
            }
        }
    }

    #[inline(always)]
    fn segment<const RUFFLED: bool, const FOAM: bool>(
        &mut self,
        p: &Prepared,
        lo: usize,
        hi: usize,
        full: usize,
        x: Fx8,
        z: Fx8,
        half: Fx8,
        gust: Fx8,
    ) {
        if lo >= hi {
            return;
        }
        let mid = full.clamp(lo, hi);
        if lo < mid {
            let b = if FOAM { &p.breaks[lo..mid] } else { &[] };
            self.add::<RUFFLED, true, FOAM>(&p.waves[lo..mid], b, x, z, half, gust);
        }
        if mid < hi {
            let b = if FOAM { &p.breaks[mid..hi] } else { &[] };
            self.add::<RUFFLED, false, FOAM>(&p.waves[mid..hi], b, x, z, half, gust);
        }
    }
}

/// Group nearby spacings together using the exponent and top mantissa bits so
/// every eight-lane batch shares a tight range of active waves.
#[inline(always)]
fn spacing_bin(gap: f32) -> usize {
    ((gap.max(0.0).to_bits() >> 21).saturating_sub(480)).min(255) as usize
}

impl Prepared {
    fn new(w: &Waves, t: f32, dt: f32) -> Prepared {
        let gusts = w.gusts.iter().map(|g| GustAt { kx: g.kx, kz: g.kz, phase: g.phase - g.w * t, a: g.a }).collect();
        let waves: Vec<WaveAt> = w
            .waves
            .iter()
            .map(|w| {
                let (ux, uz) = (w.ux * CHOP, w.uz * CHOP);
                let (sd, cd) = (w.w * dt).sin_cos();
                WaveAt {
                    kx: w.kx,
                    kz: w.kz,
                    phase: w.phase - w.w * t,
                    a: w.a,
                    length: w.length,
                    neg_ux: -ux,
                    neg_uz: -uz,
                    neg_ux_kx: -(ux * w.kx),
                    neg_uz_kz: -(uz * w.kz),
                    neg_ux_kz: -(ux * w.kz),
                    sd,
                    cd,
                }
            })
            .collect();
        let lengths: Vec<f32> = waves.iter().map(|w| w.length).collect();
        let long_end = lengths.partition_point(|&l| l >= 300.0);
        let break_end = lengths.partition_point(|&l| l > BREAKING * 100.0);
        let breaks = if w.rare < 4.0 {
            w.waves[..break_end]
                .iter()
                .map(|w| BreakAt {
                    k: TAU / w.length * CHOP,
                    lags: std::array::from_fn(|m| (w.w * LAGS[m + 1]).sin_cos()),
                })
                .collect()
        } else {
            vec![]
        };
        Prepared {
            gusts,
            waves,
            lengths,
            breaks,
            long_end,
            break_end,
            patchy: w.patchy,
            calm: w.calm,
            rare: w.rare,
            foam_decay: LAGS.map(|lag| (-lag / FOAM_LIFE).exp()),
        }
    }

    /// Displacement, normal, motion, normal motion, foam and gust of eight points.
    #[inline(always)]
    fn eight<const FOAM: bool>(&self, x: Fx8, z: Fx8, gap: Fx8, min_gap: f32, max_gap: f32) -> (V3x8, V3x8, V3x8, V3x8, Fx8, Fx8) {
        let mut gust = Fx8::zero();
        for g in &self.gusts {
            let phase = x.mul_add(Fx8::splat(g.kx), z.mul_add(Fx8::splat(g.kz), Fx8::splat(g.phase)));
            gust = phase.cos().mul_add(Fx8::splat(g.a), gust);
        }
        let gust = gust.mul_add(Fx8::splat(self.patchy), Fx8::one()).max(Fx8::splat(self.calm));
        // Nothing shorter than two samples can be shown.
        let end = self.lengths.partition_point(|&l| l >= 2.0 * min_gap);
        if end == 0 {
            return (V3x8::zero(), V3x8::splat(V3::Y), V3x8::zero(), V3x8::zero(), Fx8::zero(), gust);
        }
        let full = self.lengths[..end].partition_point(|&l| l >= 4.0 * max_gap);
        let half = Fx8::splat(0.5) / gap;
        let mut s = Sums::zero();
        let long_stop = end.min(self.long_end);
        let break_stop = end.min(self.break_end);
        s.segment::<false, FOAM>(self, 0, long_stop, full, x, z, half, gust);
        s.segment::<true, FOAM>(self, long_stop, break_stop, full, x, z, half, gust);
        // LAGS[0] is zero, so the breaking-wave derivatives at t match the first lag.
        let past0 = [s.dxx, s.dzz, s.dxz];
        s.segment::<true, false>(self, break_stop, end, full, x, z, half, gust);
        let tx = V3x8::new(Fx8::one() + s.dxx, s.hx, s.dxz);
        let tz = V3x8::new(s.dxz, s.hz, Fx8::one() + s.dzz);
        let n = tz.cross(tx).norm();
        let ltx = V3x8::new(Fx8::one() + s.dxx, s.lhx, s.dxz);
        let ltz = V3x8::new(s.dxz, s.lhz, Fx8::one() + s.dzz);
        let n_later = ltz.cross(ltx).norm();
        let mut foam = Fx8::zero();
        if FOAM {
            let inv_sigma = (s.steep * 0.5).sqrt().max(Fx8::splat(1e-4)).recip();
            let rare = Fx8::splat(-self.rare);
            let mut add_lag = |q: [Fx8; 3], decay: f32| {
                let j = (Fx8::one() + q[0]) * (Fx8::one() + q[1]) - q[2] * q[2];
                // Where the surface is squeezed most, crests topple.
                let over = (Fx8::one() - j).mul_add(inv_sigma, rare) * 1.6;
                foam = foam.max(over.saturate() * decay);
            };
            add_lag(past0, self.foam_decay[0]);
            for (q, &decay) in s.past.iter().zip(&self.foam_decay[1..]) {
                add_lag(*q, decay);
            }
        }
        (s.d, n, s.later - s.d, n_later - n, foam, gust)
    }
}

impl Waves {
    /// The surface at rest positions `x`, `spacing` apart, at time `t`, and
    /// what moves until `t + dt`.
    pub fn at(&self, x: &[V3], spacing: &[f32], t: f32, dt: f32) -> Surface {
        let xz: Vec<[f32; 2]> = x.iter().map(|p| [p.x, p.z]).collect();
        let mut all = Surface { p: vec![], n: vec![], motion: vec![], normal_motion: vec![], skin: vec![] };
        self.at_xz_into(&xz, spacing, t, dt, &mut all.p, &mut all.n, &mut all.motion, &mut all.normal_motion, &mut all.skin);
        all.p.iter_mut().zip(x).for_each(|(p, r)| p.y += r.y);
        all
    }

    /// Evaluate the sea over flat `(x, z)` rest points directly into reusable mesh buffers.
    #[allow(clippy::too_many_arguments)]
    pub fn at_xz_into(
        &self,
        xz: &[[f32; 2]],
        spacing: &[f32],
        t: f32,
        dt: f32,
        out_p: &mut Vec<V3>,
        out_n: &mut Vec<V3>,
        out_motion: &mut Vec<V3>,
        out_nmotion: &mut Vec<V3>,
        out_skin: &mut Vec<[f32; 2]>,
    ) {
        const BATCH: usize = 4096;
        let count = xz.len();
        let prep = Prepared::new(self, t, dt);
        out_p.resize(count, V3::ZERO);
        out_n.resize(count, V3::ZERO);
        out_motion.resize(count, V3::ZERO);
        out_nmotion.resize(count, V3::ZERO);
        out_skin.resize(count, [0.0; 2]);
        // Everything is written where it stays.
        let parts = out_p.chunks_mut(BATCH).zip(out_n.chunks_mut(BATCH)).zip(out_motion.chunks_mut(BATCH)).zip(out_nmotion.chunks_mut(BATCH)).zip(out_skin.chunks_mut(BATCH));
        let foam_on = prep.rare < 4.0;
        par::map_into(parts.collect(), |k, ((((p, n), motion), nmotion), skin)| {
            let first = k * BATCH;
            let len = p.len();
            let gaps = &spacing[first..first + len];
            let mut counts = [0u16; 256];
            for &g in gaps {
                counts[spacing_bin(g)] += 1;
            }
            let mut offsets = [0u16; 256];
            let mut total = 0u16;
            for b in 0..256 {
                offsets[b] = total;
                total += counts[b];
            }
            let mut order = [0u16; BATCH];
            for (j, &g) in gaps.iter().enumerate() {
                let b = spacing_bin(g);
                order[offsets[b] as usize] = j as u16;
                offsets[b] += 1;
            }
            for i in (0..len).step_by(8) {
                let idx = std::array::from_fn(|l| order[(i + l).min(len - 1)] as usize);
                let px = Fx8::from_array(idx.map(|j| xz[first + j][0]));
                let pz = Fx8::from_array(idx.map(|j| xz[first + j][1]));
                let g = idx.map(|j| gaps[j]);
                let (mut min_gap, mut max_gap) = (f32::INFINITY, 0.0f32);
                for &v in &g {
                    min_gap = min_gap.min(v);
                    max_gap = max_gap.max(v);
                }
                let gap = Fx8::from_array(g);
                let (at, normal, way, nway, foam, gust) = if foam_on {
                    prep.eight::<true>(px, pz, gap, min_gap, max_gap)
                } else {
                    prep.eight::<false>(px, pz, gap, min_gap, max_gap)
                };
                let (at, normal, way, nway) = (at.to_lanes(), normal.to_lanes(), way.to_lanes(), nway.to_lanes());
                let (foam, gust) = (foam.to_array(), gust.to_array());
                for l in 0..(len - i).min(8) {
                    let j = order[i + l] as usize;
                    let [rx, rz] = xz[first + j];
                    (p[j], n[j], motion[j], nmotion[j]) = (V3::new(rx, 0.0, rz) + at[l], normal[l], way[l], nway[l]);
                    skin[j] = [foam[l], gust[l]];
                }
            }
        });
    }

    /// Mean square slope that an octave of the waves below a metre adds, and
    /// how steep ripples are compared with it.
    pub fn slope_per_octave(&self) -> (f32, f32) {
        (self.octave, self.ripples)
    }

    /// Mean square slope carried by mesh waves whose length (cm) lies in `[lo, hi)`.
    pub fn mesh_slope_band(&self, lo: f32, hi: f32) -> f32 {
        self.waves.iter().filter(|w| w.length >= lo && w.length < hi).map(|w| (w.a * TAU / w.length).powi(2) * 0.5).sum()
    }

    /// Standard deviation of the height, cm.
    pub fn swing(&self) -> f32 {
        self.waves.iter().map(|w| w.a * w.a * 0.5).sum::<f32>().sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::v3;

    fn sea(wind: f32) -> Waves {
        Waves::new(&Weather { wind, dir: V3::X, fetch: 1e4, swell: 0.0 }, 5)
    }

    fn patch(side: f32, n: usize) -> Vec<V3> {
        let at = |i: usize| (i as f32 / n as f32 - 0.5) * side;
        (0..n * n).map(|i| v3(at(i % n), 0.0, at(i / n))).collect()
    }

    #[test]
    fn a_lake_becomes_a_mirror_when_the_wind_dies() {
        let slope = |wind: f32| {
            let w = Waves::new(&Weather { wind, dir: V3::X, fetch: 0.6, swell: 0.0 }, 5);
            // Patches of 4 m all over the lake: some lie calm in any wind.
            let x: Vec<V3> = patch(48_000.0, 5).into_iter().flat_map(|c| patch(400.0, 20).into_iter().map(move |p| p + c)).collect();
            let s = w.at(&x, &vec![4.0; x.len()], 3.0, 0.02);
            (s.n.iter().map(|n| (n.x * n.x + n.z * n.z) / (n.y * n.y)).sum::<f32>() / x.len() as f32).sqrt()
        };
        let [none, air, breeze] = [0.0, 0.7, 3.0].map(slope);
        assert!(none < 0.01 && (0.01..0.04).contains(&air) && breeze > 0.08, "{none} {air} {breeze}");
    }

    #[test]
    fn light_airs_leave_calm_lanes_and_a_breeze_does_not() {
        let share = |wind: f32| {
            let x = patch(60_000.0, 90);
            let skin = sea(wind).at(&x, &vec![600.0; x.len()], 3.0, 0.02).skin;
            let gust: Vec<f32> = skin.iter().map(|s| s[1]).collect();
            let mean = gust.iter().sum::<f32>() / gust.len() as f32;
            assert!((0.8..1.25).contains(&mean), "{mean} of the wind");
            gust.iter().filter(|g| **g < 0.35).count() as f32 / gust.len() as f32
        };
        let (airs, breeze) = (share(1.0), share(8.0));
        assert!(airs > 0.12 && breeze < 0.05, "{airs} {breeze} of the water lie calm");
    }

    /// Slopes of the shortest waves and of those about a metre, an octave each.
    #[test]
    fn ripples_come_with_the_wind() {
        let share = |wind: f32| {
            let w = sea(wind);
            let of = |from: f32| {
                let octave = w.waves.iter().filter(|w| w.length > from && w.length < 2.0 * from);
                octave.map(|w| (w.a * TAU / w.length).powi(2)).sum::<f32>()
            };
            (of(5.5) / of(80.0)).sqrt()
        };
        let [air, breeze, fresh] = [2.5, 4.0, 8.0].map(share);
        assert!(air < 0.2 && breeze > 1.5 * air && breeze < 0.6 && fresh > 0.7, "{air} {breeze} {fresh}");
    }

    #[test]
    fn old_waves_are_as_long_as_the_water_lets_them_grow() {
        // The longest of them, metres, on a lake and on the sea.
        let longest = |fetch: f32| {
            let w = Waves::new(&Weather { wind: 0.5, dir: V3::X, fetch, swell: 0.3 }, 5);
            w.waves[0].length * 0.01
        };
        let (lake, sea) = (longest(0.6), longest(300.0));
        assert!((1.5..4.0).contains(&lake) && (80.0..130.0).contains(&sea), "{lake} {sea}");
    }

    #[test]
    fn heights_and_slopes_follow_the_wind() {
        // At 8 m/s the growth law stops at 1.36 m from trough to crest.
        let w = sea(8.0);
        assert!((4.0 * w.swing() / 136.3 - 1.0).abs() < 0.04, "{}", 4.0 * w.swing());
        let x = patch(30_000.0, 160);
        let s = w.at(&x, &vec![30.0; x.len()], 3.0, 0.02);
        let mean = |f: &dyn Fn(usize) -> f32| (0..x.len()).map(f).sum::<f32>() / x.len() as f32;
        let var = mean(&|i| s.p[i].y.powi(2));
        assert!((var.sqrt() / w.swing() - 1.0).abs() < 0.12, "{}", var.sqrt());
        // Sharp crests and wide troughs.
        assert!(mean(&|i| s.p[i].y.powi(3)) > 0.0 || mean(&|i| (s.p[i].x - x[i].x) * s.n[i].x) < 0.0);
        // What the geometry shows down to 60 cm and some five octaves of
        // shorter waves add up to the measured slopes.
        let shown = mean(&|i| 1.0 / s.n[i].y.powi(2) - 1.0);
        let all = shown + 5.0 * w.slope_per_octave().0;
        assert!((all / (0.003 + 0.00512 * 8.0) - 1.0).abs() < 0.35, "{shown} {all}");
    }

    #[test]
    fn normals_and_motion_agree_with_positions() {
        let w = sea(6.0);
        let (e, dt) = (0.5, 1e-3);
        for c in patch(5000.0, 6) {
            let x = [c, c + V3::X * e, c + V3::Z * e];
            let s = w.at(&x, &[8.0; 3], 1.7, dt);
            let n = (s.p[2] - s.p[0]).cross(s.p[1] - s.p[0]).norm();
            assert!(n.dot(s.n[0]) > 0.9995, "{n:?} {:?}", s.n[0]);
            let next = w.at(&x, &[8.0; 3], 1.7 + dt, dt);
            assert!((s.p[0] + s.motion[0] - next.p[0]).len() < 2e-2);
        }
    }

    #[test]
    fn foam_is_as_rare_as_the_wind_says() {
        let cover = |wind: f32| {
            let x = patch(20_000.0, 200);
            let s = sea(wind).at(&x, &vec![40.0; x.len()], 9.0, 0.02);
            s.skin.iter().filter(|s| s[0] > 0.3).count() as f32 / x.len() as f32
        };
        let (calm, fresh, gale) = (cover(3.0), cover(9.0), cover(16.0));
        assert_eq!(calm, 0.0);
        assert!(fresh > 0.001 && fresh < 0.05 && gale > fresh && gale < 0.3, "{fresh} {gale}");
    }

    #[test]
    fn mixed_spacings_match_direct_sum() {
        for wind in [1.5, 9.0] {
            let w = Waves::new(&Weather { wind, dir: v3(0.6, 0.0, -0.8), fetch: 300.0, swell: 0.4 }, 7);
            let gaps = [1.0f32, 300_000.0, 4.5, 65.0, 180.0, 0.8, 1200.0, 45.0, 12.0, 5000.0, 2.5, 310.0, 20.0];
            let x: Vec<V3> = (0..gaps.len()).map(|i| v3(i as f32 * 137.0 - 400.0, 0.0, i as f32 * 89.0 - 200.0)).collect();
            let (t, dt) = (2.3, 1.0 / 48.0);
            let got = w.at(&x, &gaps, t, dt);
            for (i, (&pt, &gap)) in x.iter().zip(&gaps).enumerate() {
                let mut gust = 0.0f32;
                for g in &w.gusts {
                    gust += (pt.x * g.kx + pt.z * g.kz + g.phase - g.w * t).cos() * g.a;
                }
                let gust = (gust * w.patchy + 1.0).max(w.calm);
                let (mut d, mut later) = (V3::ZERO, V3::ZERO);
                let (mut hx, mut hz, mut dxx, mut dzz, mut dxz, mut steep) = (0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0);
                let mut past = [[0.0f32; 3]; LAGS.len()];
                for wv in &w.waves {
                    if wv.length < 2.0 * gap {
                        break;
                    }
                    let shown = (0.5 * wv.length / gap - 1.0).clamp(0.0, 1.0);
                    let ruffled = if wv.length < 300.0 { gust } else { 1.0 };
                    let a = shown * ruffled * wv.a;
                    let (s, c) = (pt.x * wv.kx + pt.z * wv.kz + wv.phase - wv.w * t).sin_cos();
                    let (sa, ca) = (s * a, c * a);
                    let (ux, uz) = (wv.ux * CHOP, wv.uz * CHOP);
                    d += v3(-(sa * ux), ca, -(sa * uz));
                    let (sd, cd) = (wv.w * dt).sin_cos();
                    let (sl, cl) = (sa * cd - ca * sd, ca * cd + sa * sd);
                    later += v3(-(sl * ux), cl, -(sl * uz));
                    hx -= sa * wv.kx;
                    hz -= sa * wv.kz;
                    dxx -= ca * (ux * wv.kx);
                    dzz -= ca * (uz * wv.kz);
                    dxz -= ca * (ux * wv.kz);
                    if wv.length > BREAKING * 100.0 {
                        let k = TAU / wv.length * CHOP;
                        steep += (a * k) * (a * k) * 0.5;
                        for (q, lag) in past.iter_mut().zip(LAGS) {
                            let (sl, cl) = (wv.w * lag).sin_cos();
                            let was = ca * cl - sa * sl;
                            q[0] -= was * (ux * wv.kx);
                            q[1] -= was * (uz * wv.kz);
                            q[2] -= was * (ux * wv.kz);
                        }
                    }
                }
                let n = v3(dxz, hz, 1.0 + dzz).cross(v3(1.0 + dxx, hx, dxz)).norm();
                let mut foam = 0.0f32;
                if w.rare < 4.0 {
                    let sigma = steep.sqrt().max(1e-4);
                    for (q, lag) in past.iter().zip(LAGS) {
                        let j = (1.0 + q[0]) * (1.0 + q[1]) - q[2] * q[2];
                        let over = ((1.0 - j) / sigma - w.rare) * 1.6;
                        foam = foam.max(over.clamp(0.0, 1.0) * (-lag / FOAM_LIFE).exp());
                    }
                }
                assert!((got.p[i] - (pt + d)).len() < 1e-3, "wind={wind} i={i} p {:?} vs {:?}", got.p[i], pt + d);
                assert!((got.n[i] - n).len() < 1e-4, "wind={wind} i={i} n {:?} vs {:?}", got.n[i], n);
                assert!((got.motion[i] - (later - d)).len() < 1e-3, "wind={wind} i={i} motion");
                assert!((got.skin[i][0] - foam).abs() < 1e-4, "wind={wind} i={i} foam {} vs {foam}", got.skin[i][0]);
                assert!((got.skin[i][1] - gust).abs() < 1e-4, "wind={wind} i={i} gust");
            }
        }
    }

    #[test]
    fn at_xz_into_reuses_buffers_and_matches_at() {
        let w = sea(9.0);
        let x = patch(400.0, 16);
        let xz: Vec<[f32; 2]> = x.iter().map(|p| [p.x, p.z]).collect();
        let gaps = vec![25.0f32; x.len()];
        let (mut p, mut n, mut motion, mut normal_motion, mut skin) = (vec![], vec![], vec![], vec![], vec![]);
        w.at_xz_into(&xz, &gaps, 1.0, 0.02, &mut p, &mut n, &mut motion, &mut normal_motion, &mut skin);
        let want1 = w.at(&x, &gaps, 1.0, 0.02);
        assert_eq!((&p, &n, &motion, &normal_motion, &skin), (&want1.p, &want1.n, &want1.motion, &want1.normal_motion, &want1.skin));
        let p_ptr = p.as_ptr();
        w.at_xz_into(&xz, &gaps, 2.5, 0.02, &mut p, &mut n, &mut motion, &mut normal_motion, &mut skin);
        assert_eq!(p.as_ptr(), p_ptr, "buffers must be reused in place");
        let want2 = w.at(&x, &gaps, 2.5, 0.02);
        assert_eq!((&p, &n, &motion, &normal_motion, &skin), (&want2.p, &want2.n, &want2.motion, &want2.normal_motion, &want2.skin));
    }
}
