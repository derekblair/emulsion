//! What places learn from each other.
//!
//! A place is lit by few paths. So what it knows is noisy, and now and then a
//! lucky path makes it much too bright. But the places around it are mostly
//! lit as it is. So what one path has brought is taken down to what those
//! support, and then each place takes the mean over all around it that differ
//! by no more than noise explains; and again, with wider and wider steps.
//! Before that, what stands out above all around it gives to them what it has
//! more: places are finer than what is seen of them, so that no light falls on
//! one alone.
//! Shadows and pools of light keep their edges. But luck is part of the light:
//! what only one path in a thousand finds is real, and all of them would find
//! too little without it. So in the end every region gets as much light as its
//! paths have found. But of what a single path has brought it gets only so much
//! as does not show, and so does the whole picture of what is left of that: a
//! wall would flash up in the one frame that such a path has come to.

use crate::cells::Cells;
use crate::places::{Asked, Received};
use em_base::{par, V3};
use std::array::from_fn;
use std::collections::HashMap;

/// What a place has more than any around it is shared among them all as long
/// as it makes them brighter by no more than this share. More would show.
const SUBTLE: f32 = 0.1;
/// Rounds of taking means, each with steps twice as wide as the one before.
const ROUNDS: u32 = 3;
/// How far apart places may be that are lit alike, in standard deviations.
const ALIKE: f32 = 2.0;
/// The most that one path may bring: so many times what the other paths around
/// bring on average,
const LUCKY: f32 = 12.0;
/// or so many times what the brightest path of another place around does, and
/// of this many more.
const RARE: f32 = 6.0;
const WITNESSES: usize = 2;
/// Regions that keep their light are `2^REGION` places wide.
const REGION: i32 = 4;
/// Paths of a region that know as much about what was lost there as is known
/// from everywhere.
const SURE: f32 = 256.0;
/// How many times as bright a place may become by what it is owed.
const OWED: f32 = 1.5;
/// The most that a single path may add to the light of its region, and to that
/// of the whole picture.
const FLASH: [f32; 2] = [0.05, 0.01];

/// What is known of the light that body and interface of a place send on, and
/// the variance of it.
#[derive(Copy, Clone)]
struct Known {
    light: [V3; 2],
    var: [f32; 2],
}

/// The light that `places` send on, all in all, where paths have found `lit`.
pub fn pooled(places: &[&[Asked]], lit: &[Received]) -> Vec<[V3; 2]> {
    let number = Cells::<1>::new(places.len() * 4);
    places.iter().enumerate().for_each(|(i, a)| {
        number.get(a[0].cell, |_| [i as f32]);
    });
    // This place and those around it, and how much each has to say.
    let around = |i: usize, step: i32| -> Vec<(usize, f32)> {
        let others = places[i][0].cell.neighbours(step).filter_map(|(c, share)| Some((number.peek(c)?[0] as usize, share)));
        std::iter::once((i, 1.0)).chain(others).collect()
    };
    let calm = par::map(places.len(), |i| calm(lit, &around(i, 1)));
    let luck = par::map(places.len(), |i| luck(&calm, &around(i, 1)));
    let mut known = par::map(places.len(), |i| Known { light: shared(&luck, &around(i, 1)), ..calm[i] });
    for round in 0..ROUNDS {
        known = par::map(places.len(), |i| mean(&known, lit, &around(i, 1 << round)));
    }
    let (regions, all) = accounts(&known, &calm, lit, places);
    par::map(places.len(), |i| {
        let near = places[i][0].cell.between(REGION).filter_map(|(c, share)| Some((regions.get(&c.key())?, share)));
        let owed = near.fold(Account::default(), |sum, (a, share)| sum.and(a, share)).owed(&all);
        from_fn(|k| known[i].light[k] * owed[k])
    })
}

/// Light that the paths of a region have found and that its places know of.
#[derive(Copy, Clone, Default)]
struct Account {
    paths: f32,
    found: [V3; 2],
    known: [V3; 2],
}

impl Account {
    fn and(&self, a: &Account, share: f32) -> Account {
        let sum = |x: &[V3; 2], y: &[V3; 2]| from_fn(|k| x[k] + y[k] * share);
        Account { paths: self.paths + a.paths * share, found: sum(&self.found, &a.found), known: sum(&self.known, &a.known) }
    }

    /// How many times as bright as they are known its places should be. Few
    /// paths have not much to say against `all`.
    fn owed(&self, all: &Account) -> [V3; 2] {
        let ratio = |a: &Account, k: usize| (a.found[k] + V3::splat(1e-12)) / (a.known[k] + V3::splat(1e-12));
        let sure = self.paths / (self.paths + SURE);
        from_fn(|k| (ratio(self, k) * sure + ratio(all, k) * (1.0 - sure)).max(V3::ZERO).min(V3::splat(OWED)))
    }
}

/// The accounts of all regions by the keys of their cells, and of them all, when
/// places were `lit`, had this left once they were `calm`, and end up with what
/// is `known`.
fn accounts(known: &[Known], calm: &[Known], lit: &[Received], places: &[&[Asked]]) -> (HashMap<u64, Account>, Account) {
    let key = |i: usize| places[i][0].cell.wider(REGION).key();
    let (mut regions, mut all) = (HashMap::<u64, Account>::new(), Account::default());
    for i in 0..places.len() {
        let own = Account { paths: 1.0, found: calm[i].light, known: known[i].light };
        let region = regions.entry(key(i)).or_default();
        *region = region.and(&own, lit[i].paths);
        all = all.and(&own, lit[i].paths);
    }
    // What was taken from the brightest paths goes back to their regions first.
    let dimmed = |light: V3, most: f32| light * (most.max(0.0) / light.luma().abs().max(1e-20)).min(1.0);
    let mut left = [V3::ZERO; 2];
    for i in 0..places.len() {
        let region = regions.get_mut(&key(i)).expect("every place has added to one");
        for k in 0..2 {
            let taken = (lit[i].light[k] - calm[i].light[k]) * lit[i].paths;
            let back = dimmed(taken, region.known[k].luma() * FLASH[0]);
            region.found[k] += back;
            all.found[k] += back;
            left[k] += dimmed(taken - back, all.known[k].luma() * FLASH[1]);
        }
    }
    let more: [V3; 2] = from_fn(|k| (V3::ONE + left[k] / all.found[k].max(V3::splat(1e-12))).max(V3::ZERO));
    for a in regions.values_mut().chain([&mut all]) {
        a.found = from_fn(|k| (a.found[k] * more[k]).max(V3::ZERO));
    }
    (regions, all)
}

/// What the first of `places` knows, but for what a path has brought by luck.
fn calm(lit: &[Received], places: &[(usize, f32)]) -> Known {
    let near = || places.iter().map(|(j, _)| &lit[*j]);
    let own = &lit[places[0].0];
    let all: f32 = near().map(|l| l.paths).sum();
    let of = |k: usize| {
        let peak = |l: &Received| l.peak[k].luma() * l.paths;
        let mut peaks: Vec<f32> = near().map(peak).collect();
        peaks.sort_by(|a, b| b.total_cmp(a));
        let others = near().map(|l| (l.light[k] - l.peak[k]).luma() * l.paths).sum::<f32>() / all;
        let most = (others * LUCKY).max(peaks.get(WITNESSES).map_or(0.0, |p| p * RARE)).max(0.0);
        let light = (own.light[k] - own.peak[k] * (1.0 - most / peak(own).max(1e-20)).max(0.0)).max(V3::ZERO);
        // A single path varies much the same all around.
        let squares = |l: &Received| {
            let (peak, mean) = (peak(l), l.light[k].luma());
            let s = l.var[k] * l.paths - (peak - mean).powi(2) + (peak.min(most) - mean).powi(2);
            if s.is_finite() { s } else { 0.0 }
        };
        let each = near().map(squares).sum::<f32>().max(0.0) / (all - places.len() as f32).max(1.0);
        (light, each / own.paths)
    };
    let [(body, a), (gloss, b)] = [of(0), of(1)];
    Known { light: [body, gloss], var: [a, b] }
}

/// How far a place stands out from those around it.
#[derive(Copy, Clone)]
struct Luck {
    /// As much of its light as the brightest of them has.
    rest: [V3; 2],
    /// The rest of it, for each unit of light there is around.
    spare: [V3; 2],
}

/// How far the first of `places` stands out from the others.
fn luck(known: &[Known], places: &[(usize, f32)]) -> Luck {
    let of = |k: usize| {
        let own = known[places[0].0].light[k];
        let others = || places[1..].iter().map(|(j, _)| known[*j].light[k].luma());
        let Some(most) = others().reduce(f32::max) else { return (own, V3::ZERO) };
        let rest = own * (most.max(0.0) / own.luma().max(1e-20)).min(1.0);
        let spare = (own - rest) / (others().sum::<f32>() + rest.luma()).max(1e-20);
        (rest, spare * (SUBTLE / spare.luma().max(1e-20)).min(1.0))
    };
    let [(body, a), (gloss, b)] = [of(0), of(1)];
    Luck { rest: [body, gloss], spare: [a, b] }
}

/// The light of the first of `places` once each has shared its luck with those
/// around it, by how bright they are: light that falls on one place alone would
/// show as a spot, and yet some of it falls on them all.
fn shared(luck: &[Luck], places: &[(usize, f32)]) -> [V3; 2] {
    let own = luck[places[0].0].rest;
    from_fn(|k| own[k] + places.iter().fold(V3::ZERO, |sum, (j, _)| sum + luck[*j].spare[k]) * own[k].luma())
}

/// The mean over those of `places` that are lit as the first is.
fn mean(known: &[Known], lit: &[Received], places: &[(usize, f32)]) -> Known {
    let own = known[places[0].0];
    let of = |k: usize| {
        let (mut light, mut var, mut all) = (V3::ZERO, 0.0, 0.0);
        for &(j, share) in places {
            let (l, v) = (known[j].light[k], known[j].var[k]);
            // Noise alone would make them differ by so much.
            let more = (l - own.light[k]).luma().powi(2) - own.var[k] - own.var[k].min(v);
            let w = share * lit[j].paths * (-more.max(0.0) / ((own.var[k] + v) * ALIKE * ALIKE).max(1e-20)).exp();
            (light, var, all) = (light + l * w, var + v * w * w, all + w);
        }
        (light / all, var / (all * all))
    };
    let [(body, a), (gloss, b)] = [of(0), of(1)];
    Known { light: [body, gloss], var: [a, b] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cells::Cell;
    use em_base::{hash::Rng, v3};

    const N: usize = 48;

    /// A floor that lies in the shade on the left, and before a lamp in the
    /// corner.
    fn floor() -> (Vec<Vec<Asked>>, Vec<f32>) {
        let place = |i: usize| {
            let p = v3((i % N) as f32 + 0.5, 0.0, (i / N) as f32 + 0.5);
            let truth = if i % N < 3 && i / N < 3 { 100.0 } else if i % N < N / 2 { 1.0 } else { 4.0 };
            (vec![Asked { cell: Cell::around(p, V3::Y, 1.0, [0.5; 3]), p, n: V3::Y, d: -V3::Y, s: 0.0, foot: 0.0, inside: crate::bodies::Inside::AIR }], truth)
        };
        (0..N * N).map(place).unzip()
    }

    /// One path in 400 brings a hundred times as much as others do. All have
    /// found `truth` on average.
    fn found(truth: f32, r: &mut Rng) -> Received {
        const PATHS: usize = 8;
        let paths: [f32; PATHS] = from_fn(|_| truth * r.f() * 2.0 / 1.2475 * if r.f() < 0.0025 { 100.0 } else { 1.0 });
        let mean = paths.iter().sum::<f32>() / PATHS as f32;
        let var = paths.iter().map(|p| (p - mean).powi(2)).sum::<f32>() / PATHS as f32;
        let peak = paths.iter().fold(0.0f32, |a, b| a.max(*b)) / PATHS as f32;
        Received { light: [V3::splat(mean); 2], paths: PATHS as f32, peak: [V3::splat(peak); 2], var: [var; 2], body: 1.0 }
    }

    #[test]
    fn places_agree_on_their_light_and_keep_its_edges() {
        let (places, truth) = floor();
        let places: Vec<&[Asked]> = places.iter().map(|a| &a[..]).collect();
        let mut r = Rng::new(7);
        let lit: Vec<Received> = truth.iter().map(|t| found(*t, &mut r)).collect();
        let known = pooled(&places, &lit);
        // Relative errors by place, away from the lamp and before it.
        let error = |light: &dyn Fn(usize) -> f32, lamp: bool| {
            let of = || (0..N * N).filter(|i| (truth[*i] > 50.0) == lamp);
            (of().map(|i| (light(i) / truth[i] - 1.0).powi(2)).sum::<f32>() / of().count() as f32).sqrt()
        };
        let (before, after) = (error(&|i| lit[i].light[0].x, false), error(&|i| known[i][0].x, false));
        assert!(after < 0.15 && after < before * 0.1, "error {before} before, {after} after");
        // As much light as was found in all.
        let sum = |light: &dyn Fn(usize) -> f32| (0..N * N).map(light).sum::<f32>();
        let (found, kept) = (sum(&|i| lit[i].light[0].x), sum(&|i| known[i][0].x));
        assert!((kept / found - 1.0).abs() < 0.02, "{kept} of {found} is left");
        assert!(error(&|i| known[i][1].x, true) < 0.25, "the lamp lost its light");
        // No lucky place is left to show as a spot.
        let even = |i: &usize| (6..N).contains(&(i / N)) && (i % N).abs_diff(N / 2) > 3;
        let most = (0..N * N).filter(even).map(|i| known[i][0].x / truth[i]).fold(0.0, f32::max);
        assert!(most < 1.2, "a place with {most} times its light");
        // The last places on the darker side and the first on the brighter one.
        let column = |x: usize| (4..N).map(|y| known[y * N + x][0].x).sum::<f32>() / (N - 4) as f32;
        assert!(column(N / 2 - 1) < 1.2 && column(N / 2) > 3.6, "an edge from {} to {}", column(N / 2 - 1), column(N / 2));
    }

    /// Where no path is lucky next to nothing is owed, however much is elsewhere.
    #[test]
    fn regions_keep_their_own_light() {
        let (places, _) = floor();
        let places: Vec<&[Asked]> = places.iter().map(|a| &a[..]).collect();
        let mut r = Rng::new(7);
        let lit: Vec<Received> = (0..N * N)
            .map(|i| match i % N < N / 2 {
                true => found(1.0, &mut r),
                false => Received { light: [V3::splat(0.6 + 0.8 * r.f()); 2], paths: 8.0, peak: [V3::splat(0.2); 2], var: [0.3; 2], body: 1.0 },
            })
            .collect();
        let known = pooled(&places, &lit);
        let sum = |light: &dyn Fn(usize) -> f32| (0..N * N).filter(|i| i % N >= N * 3 / 4).map(light).sum::<f32>();
        let kept = sum(&|i| known[i][0].x) / sum(&|i| lit[i].light[0].x);
        assert!((kept - 1.0).abs() < 0.08, "the calm side has {kept} times its light");
    }

    /// A floor in the shade is as bright as ever when one path finds the sun.
    #[test]
    fn nothing_flashes_up() {
        let (places, _) = floor();
        let places: Vec<&[Asked]> = places.iter().map(|a| &a[..]).collect();
        let even = |sun: f32| -> f32 {
            let mut lit = vec![Received { light: [V3::ONE; 2], paths: 8.0, peak: [V3::splat(0.2); 2], var: [0.3; 2], body: 1.0 }; N * N];
            let one = &mut lit[N * N / 2 + N / 2];
            (one.light, one.peak, one.var) = ([V3::splat(1.0 + sun); 2], [V3::splat(0.2 + sun); 2], [0.3 + sun * sun * 7.0; 2]);
            pooled(&places, &lit).iter().map(|k| k[0].x).fold(0.0, f32::max)
        };
        let [calm, bright] = [0.0, 1e4].map(even);
        assert!((calm - 1.0).abs() < 0.01 && bright > 1.02 && bright < 1.1, "{calm} becomes {bright}");
    }

    /// One path in a hundred brings all the light there is. The few places that
    /// still know of some must not get all of it.
    #[test]
    fn the_luck_of_a_few_is_no_light_for_all() {
        let (places, _) = floor();
        let places: Vec<&[Asked]> = places.iter().map(|a| &a[..]).collect();
        let mut r = Rng::new(5);
        let lit: Vec<Received> = (0..N * N)
            .map(|_| {
                let light = if r.f() < 0.01 { 100.0 } else { 0.02 };
                Received { light: [V3::splat(light); 2], paths: 8.0, peak: [V3::splat(light * 0.9); 2], var: [light * light * 6.0; 2], body: 1.0 }
            })
            .collect();
        let bright = pooled(&places, &lit).iter().map(|k| k[0].x).fold(0.0, f32::max);
        assert!(bright < 3.0, "a place with {bright} times the light there is");
    }

    /// Two neighbouring places whose settled correction overshot below zero
    /// must neither blow up to `OWED` nor wipe out the rest of the picture.
    #[test]
    fn negative_places_do_not_spoil_the_picture() {
        let (mut places, _) = floor();
        for dx in [0.0f32, 1.0] {
            let p = v3(500.5 + dx, 0.0, 500.5);
            places.push(vec![Asked {
                cell: Cell::around(p, V3::Y, 1.0, [0.5; 3]),
                p,
                n: V3::Y,
                d: -V3::Y,
                s: 0.0,
                foot: 0.0,
                inside: crate::bodies::Inside::AIR,
            }]);
        }
        let refs: Vec<&[Asked]> = places.iter().map(|a| &a[..]).collect();
        for &(a, b) in &[(-0.14f32, -0.14f32), (-0.25, -0.25), (-0.09, -0.10)] {
            let mut lit = vec![Received { light: [V3::ONE; 2], paths: 16.0, peak: [V3::splat(0.2); 2], var: [0.3; 2], body: 1.0 }; N * N];
            // One bright path on the floor so `accounts` has non-zero `taken`.
            let lucky = &mut lit[N * N / 2];
            (lucky.light[1], lucky.peak[1], lucky.var[1]) = (V3::splat(20.0), V3::splat(19.0), 400.0);
            for neg in [a, b] {
                lit.push(Received {
                    light: [V3::ONE, V3::splat(neg)],
                    paths: 16.0,
                    peak: [V3::splat(0.2), V3::splat(0.05)],
                    var: [0.3, 4.0],
                    body: 1.0,
                });
            }
            let out = pooled(&refs, &lit);
            for (i, k) in out[..N * N].iter().enumerate() {
                assert!(k[1].is_finite() && k[1].x >= 0.0, "pair ({a}, {b}) spoiled place {i}: {:?}", k[1]);
                assert!((k[1].x - 1.0).abs() < 0.15, "pair ({a}, {b}) shifted place {i} to {:?}", k[1]);
            }
        }
    }
}
