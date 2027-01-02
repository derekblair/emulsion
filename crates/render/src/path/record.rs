//! From finished paths to pixels: means, variances and guides.
//!
//! Every tile of a picture adds its samples to the same buffers, in which it
//! has a stretch of its own, and in the end these are the picture: nothing is
//! there twice.

use super::{Paths, Spark};
use crate::frame::{Frame, Guides, Light, Lit, Part, Seen, Squares};
use crate::rush::Told;
use crate::strays::{self, Stray};
use em_base::{par, V3};
use std::array::from_fn;
use std::mem::take;

const LIT: usize = Part::LIT.len();

/// Buffers of a picture in a struct that owns them, and in one that has a
/// stretch of each. An empty one is not needed: it has nothing for anybody.
macro_rules! buffers {
    ($(#[$doc:meta])* $all:ident, $some:ident: $($(#[$told:meta])* $name:ident: $t:ty,)*) => {
        $(#[$doc])*
        #[derive(Default)]
        struct $all { $($(#[$told])* $name: Vec<$t>,)* }

        struct $some<'a> { $($name: &'a mut [$t],)* }

        impl $all {
            /// Stretches one after another, of these lengths.
            fn cut(&mut self, lengths: &[usize]) -> Vec<$some<'_>> {
                $(let mut $name = &mut self.$name[..];)*
                lengths.iter().map(|n| $some { $($name: stretch(&mut $name, *n),)* }).collect()
            }

            /// What puts each of them in rows.
            fn in_rows(&mut self, size: [usize; 2], tile: usize) -> Vec<Job<'_>> {
                vec![$({
                    let buffer = &mut self.$name;
                    Box::new(move || in_rows(buffer, size, tile)) as Job
                },)*]
            }
        }
    };
}

type Job<'a> = Box<dyn FnOnce() + Send + 'a>;

/// The first `n` of what is left, if there is any.
fn stretch<'a, T>(left: &mut &'a mut [T], n: usize) -> &'a mut [T] {
    let all = take(left);
    let (some, rest) = all.split_at_mut(n.min(all.len()));
    *left = rest;
    some
}

/// Put the pixels of a picture `w` by `h` in rows, that lie there tile after
/// tile. Those of a band of tiles fill the same place either way.
fn in_rows<T: Copy>(buffer: &mut [T], [w, _]: [usize; 2], tile: usize) {
    for band in buffer.chunks_mut(w * tile) {
        let tiles = band.to_vec();
        let (high, mut rest) = (band.len() / w, &tiles[..]);
        for x in (0..w).step_by(tile) {
            let wide = tile.min(w - x);
            let (one, others) = rest.split_at(wide * high);
            one.chunks_exact(wide).enumerate().for_each(|(y, row)| band[y * w + x..][..wide].copy_from_slice(row));
            rest = others;
        }
    }
}

buffers! {
    /// Samples of one kind of light, added up; in the end their mean.
    Sums, SomeSums:
    light: V3,
    /// The two that brought most.
    first: V3,
    second: V3,
    count: u32,
    /// What the samples of a pixel count for together.
    weight: f32,
    /// The sum of their squares over channels; in the end the variance of the
    /// mean.
    squares: f32,
    /// Of light from surfaces the reflectance that it met, and the sum of their
    /// products over channels.
    met: V3,
    both: f32,
}

buffers! {
    /// What is seen at the first surface, and what it takes to see it.
    Shown, SomeShown:
    body: V3,
    gloss: V3,
    normal: V3,
    depth: f32,
    /// Second moments of these four; in the end the variances of their means.
    bodies: f32,
    glosses: f32,
    normals: f32,
    depths: f32,
    blur: f32,
    /// First surface hit, as in `Frame`.
    item: u32,
    pos: V3,
    work: f32,
    glance: f32,
    /// Where things that rush by are taken, what samples tell of them.
    told: Told,
    /// Light that has been found but is not in the sums, as it cannot be shared
    /// out over a disc.
    strays: Stray,
    common: Common,
}

impl Sums {
    /// Of `n` pixels, with what the light has met if it comes from surfaces,
    /// and brightest-sample tracking for outlier filtering when `peaks` is true.
    fn new(n: usize, lit: bool, peaks: bool) -> Sums {
        let (v, m, p) = (|| vec![V3::ZERO; n], if lit { n } else { 0 }, if peaks { n } else { 0 });
        Sums { light: v(), first: vec![V3::ZERO; p], second: vec![V3::ZERO; p], count: vec![0; n], weight: vec![0.0; n], squares: vec![0.0; n], met: vec![V3::ZERO; m], both: vec![0.0; m] }
    }

    fn told(self) -> (Light, Vec<f32>, Vec<V3>) {
        (Light { count: self.count, mean: self.light, peak: [self.first, self.second] }, self.squares, self.met)
    }
}

impl SomeSums<'_> {
    fn add(&mut self, px: usize, light: V3, weight: f32) {
        self.count[px] += 1;
        self.weight[px] += weight;
        self.top_up(px, light);
    }

    /// Add light to a sample that is there already but had none.
    fn top_up(&mut self, px: usize, light: V3) {
        if light.is_finite() {
            self.light[px] += light;
            self.squares[px] += light.len2();
            self.keep_brightest(px, light);
        }
    }

    /// The same for some samples of a pixel.
    fn top_up_by(&mut self, px: usize, more: &Stray) {
        self.light[px] += more.light;
        self.squares[px] += more.squares;
        self.keep_brightest(px, more.brightest());
    }

    fn keep_brightest(&mut self, px: usize, mut c: V3) {
        if !self.first.is_empty() {
            for p in [&mut self.first[px], &mut self.second[px]] {
                if c.strength() > p.strength() {
                    std::mem::swap(&mut c, p);
                }
            }
        }
    }

    /// Means in place of the sums. Weights even out a pixel, so that an even
    /// field comes out without noise. The darkening by the barrel, lost here,
    /// is part of development.
    fn finish(&mut self) {
        for (px, w) in self.weight.iter().enumerate() {
            let (n, share) = (self.count[px] as f32, share(*w));
            self.squares[px] = spread(self.squares[px] * (n * share).powi(2), self.light[px].len2() * share.powi(2), n);
            for v in [&mut self.light[px]].into_iter().chain(self.first.get_mut(px)).chain(self.second.get_mut(px)).chain(self.met.get_mut(px)) {
                *v *= share;
            }
        }
    }
}

fn share(weight: f32) -> f32 {
    if weight > 0.0 { 1.0 / weight } else { 0.0 }
}

/// Unbiased variance of a mean of `n`, from the sum of the squares and the
/// square of the mean. One sample says nothing.
pub(super) fn spread(squares: f32, mean2: f32, n: f32) -> f32 {
    (squares / n - mean2).max(0.0) / (n - 1.0).max(1.0)
}

/// Which of the light that is found apart is no rarity in a pixel. It is light
/// like any other there.
#[derive(Clone, Copy, Default)]
pub struct Common {
    pub sparks: bool,
    pub strays: bool,
}

/// What a picture records beside light and what is there.
#[derive(Clone, Copy, Default)]
pub struct Extras {
    /// Things that rush by.
    pub told: bool,
    /// Bright light that only few paths come upon.
    pub finds: bool,
}

/// Running sums over the samples of a picture.
pub struct Records {
    size: [usize; 2],
    tile: usize,
    air: Sums,
    shine: Sums,
    /// In the order of `Part::LIT`.
    from: [Sums; LIT],
    shown: Shown,
    /// By tiles: light that has been found and can be shared out over a disc.
    sparks: Vec<Vec<Spark>>,
}

/// Those of one tile.
pub struct Record<'a> {
    w: usize,
    h: usize,
    air: SomeSums<'a>,
    shine: SomeSums<'a>,
    from: [SomeSums<'a>; LIT],
    shown: SomeShown<'a>,
    pub sparks: &'a mut Vec<Spark>,
}

/// What a picture has told beside itself.
pub struct Found {
    /// Means of what was told of things that rush by.
    pub told: Vec<Told>,
    /// What strays add to the means of the pixels.
    pub strays: Vec<Stray>,
    /// By tiles.
    pub sparks: Vec<Vec<Spark>>,
}

/// What the samples of some pixels say about them so far.
#[derive(Clone, Copy, Default)]
pub struct Probe {
    /// Mean luminance.
    pub light: f32,
    /// Variance of one sample, summed over channels: of what is seen directly,
    /// of the sun in smooth surfaces, and of all other light from surfaces.
    pub seen: f32,
    pub shine: f32,
    pub lit: f32,
    /// Variance of the reflectance that samples met, and how it goes along with
    /// their light, by kind.
    pub met: [f32; LIT],
    pub both: [f32; LIT],
    /// Mean work of a sample, and of one that only has a look.
    pub work: f32,
    pub glance: f32,
}

impl Records {
    /// Of a picture `w` by `h` in tiles, row by row, whose sides are `tile`
    /// pixels long where it does not end before.
    pub fn new([w, h]: [usize; 2], tile: usize, extras: Extras) -> Records {
        let n = w * h;
        let (v, f) = (|| vec![V3::ZERO; n], || vec![0.0; n]);
        let of = |asked: bool| if asked { n } else { 0 };
        let shown = Shown {
            body: v(),
            gloss: v(),
            normal: v(),
            depth: f(),
            bodies: f(),
            glosses: f(),
            normals: f(),
            depths: f(),
            blur: vec![f32::INFINITY; n],
            item: vec![u32::MAX; n],
            pos: v(),
            work: f(),
            glance: f(),
            told: vec![Told::default(); of(extras.told)],
            strays: vec![Stray::default(); of(extras.finds)],
            common: vec![Common::default(); of(extras.finds)],
        };
        let sparks = vec![vec![]; w.div_ceil(tile) * h.div_ceil(tile)];
        Records { size: [w, h], tile, air: Sums::new(n, false, true), shine: Sums::new(n, false, false), from: from_fn(|_| Sums::new(n, true, true)), shown, sparks }
    }

    /// Those of its tiles, which may be filled at the same time.
    pub fn tiles(&mut self) -> Vec<Record<'_>> {
        let ([w, h], tile) = (self.size, self.tile);
        let sides = |n: usize| (0..n).step_by(tile).map(move |at| tile.min(n - at));
        let sizes: Vec<[usize; 2]> = sides(h).flat_map(|h| sides(w).map(move |w| [w, h])).collect();
        let lengths: Vec<usize> = sizes.iter().map(|[w, h]| w * h).collect();
        let [body, gloss] = &mut self.from;
        let (air, shine, shown) = (self.air.cut(&lengths), self.shine.cut(&lengths), self.shown.cut(&lengths));
        let from = body.cut(&lengths).into_iter().zip(gloss.cut(&lengths)).map(|(b, g)| [b, g]);
        let all = air.into_iter().zip(shine).zip(from).zip(shown).zip(&mut self.sparks).zip(sizes);
        all.map(|(((((air, shine), from), shown), sparks), [w, h])| Record { w, h, air, shine, from, shown, sparks }).collect()
    }

    /// From now on nobody will ask for `probes`.
    pub fn forget(&mut self) {
        (self.shown.work, self.shown.glance) = (vec![], vec![]);
        self.from.iter_mut().for_each(|s| s.both = vec![]);
    }

    /// The picture that has come together, still without its items and camera.
    pub fn finish(mut self, squares: Squares) -> (Frame, Found) {
        self.forget();
        par::map_into(self.tiles(), |_, mut t| t.finish());
        let Records { size: [w, h], tile, mut air, mut shine, mut from, mut shown, sparks } = self;
        let of = [&mut air, &mut shine].into_iter().chain(&mut from);
        let sums = of.flat_map(|s| {
            s.weight = vec![];
            s.in_rows([w, h], tile)
        });
        let all: Vec<Job> = sums.chain(shown.in_rows([w, h], tile)).collect();
        par::map_into(all, |_, put| put());
        let seen = |(light, var, _): (Light, Vec<f32>, Vec<V3>)| Seen { light, var };
        let lit = from.map(|s| s.told()).map(|(light, var, met)| Lit { light, met, var });
        let Shown { body, gloss, normal, depth, bodies, glosses, normals, depths, blur, item, pos, told, strays, .. } = shown;
        let guides = Guides { body, gloss, normal, depth, var: [bodies, glosses, normals, depths], blur };
        let frame = Frame { w, h, squares, air: seen(air.told()), shine: seen(shine.told()), lit, guides, item, pos, ..Frame::default() };
        (frame, Found { told, strays, sparks })
    }
}

impl Record<'_> {
    /// Add a batch of finished paths of a picture `across` pixels wide, which
    /// bring light from the surfaces if `lit`.
    pub(super) fn add(&mut self, p: &Paths, across: usize, lit: bool) {
        for i in 0..p.own {
            let px = p.pixel[i] as usize;
            if let Some(told) = p.told.get(i) {
                self.tell(px, told, p.weight[i]);
                if told.met == 0.0 {
                    continue;
                }
            }
            if let (Some(work), Some(glance)) = (self.shown.work.get_mut(px), self.shown.glance.get_mut(px)) {
                *work += p.work[i];
                *glance += p.glance_work(i);
            }
            let common = self.shown.common.get(px).copied().unwrap_or_default();
            let spark = p.spark(i, across);
            let stray = if spark.is_some() { None } else { p.stray(i) };
            let (spark, stray) = (spark.filter(|_| !common.sparks), stray.filter(|_| !common.strays));
            let left = |part: Part| if spark.is_some() || stray.is_some() { V3::ZERO } else { p.light[part as usize][i] };
            self.air.add(px, left(Part::Air), p.weight[i]);
            self.shine.add(px, left(Part::Shine), p.weight[i]);
            self.sparks.extend(spark);
            stray.into_iter().for_each(|light| self.shown.strays[px].add(light));
            if lit {
                self.add_lit(p, i, px);
            }
            let s = &mut self.shown;
            let depth = p.depth[i].max(1e-3).log2();
            s.body[px] += p.body[i];
            s.gloss[px] += p.gloss[i];
            s.normal[px] += p.normal[i];
            s.depth[px] += depth;
            s.bodies[px] += p.body[i].len2();
            s.glosses[px] += p.gloss[i].len2();
            s.normals[px] += p.normal[i].len2();
            s.depths[px] += depth * depth;
            s.blur[px] = s.blur[px].min(p.sharpest(i));
            if p.index[i] == 0 {
                (s.item[px], s.pos[px]) = (p.item[i], p.pos[i]);
            }
        }
    }

    /// Add what path `i` brought from the surfaces to its pixel.
    fn add_lit(&mut self, p: &Paths, i: usize, px: usize) {
        for (k, met) in [p.body[i], p.gloss[i]].into_iter().enumerate() {
            let light = p.light[Part::LIT[k] as usize][i];
            let from = &mut self.from[k];
            from.add(px, light, p.weight[i]);
            from.met[px] += met;
            if let Some(both) = from.both.get_mut(px).filter(|_| light.is_finite()) {
                *both += light.dot(met);
            }
        }
    }

    /// From now on, and for what has been found before, `common` tells what is no
    /// rarity in a pixel: that is light like any other of the samples that found
    /// it.
    pub fn settle(&mut self, common: impl Fn(usize) -> Common) {
        self.shown.common.iter_mut().enumerate().for_each(|(px, c)| *c = common(px));
        for s in take(self.sparks) {
            let px = s.pixel as usize;
            if self.shown.common[px].sparks {
                self.air.top_up(px, s.light[0] * s.weight);
                self.shine.top_up(px, s.light[1] * s.weight);
            } else {
                self.sparks.push(s);
            }
        }
        for px in (0..self.shown.strays.len()).filter(|px| self.shown.common[*px].strays) {
            self.air.top_up_by(px, &take(&mut self.shown.strays[px]));
        }
    }

    /// How many samples of a pixel have found some stray light.
    pub fn stray_count(&self, px: usize) -> f32 {
        self.shown.strays[px].count
    }

    /// Add what one sample of a pixel tells of things that rush by.
    pub(super) fn tell(&mut self, px: usize, told: &Told, weight: f32) {
        self.shown.told[px].add(told, weight);
    }

    /// What has been told so far of things that rush by, by pixels.
    pub fn told(&self) -> Vec<Told> {
        self.shown.told.iter().map(Told::mean).collect()
    }

    /// How many samples a pixel has.
    pub fn count(&self, px: usize) -> u32 {
        self.air.count[px]
    }

    /// What is not in the sums, by pixels: all of the light, but of its noise what
    /// will be left when the pixels share it.
    fn apart(&self) -> Vec<Stray> {
        let mut all: Vec<Stray> = self.shown.strays.iter().map(|s| Stray { squares: s.squares / strays::ENOUGH, ..*s }).collect();
        for s in self.sparks.iter() {
            let light = s.brings();
            all[s.pixel as usize].join(&Stray { light, squares: light.len2() / s.over, count: 1.0 });
        }
        all
    }

    /// What the samples say so far, by squares of `side` pixels, if all of them
    /// have brought light.
    pub fn probes(&self, side: usize) -> Vec<Probe> {
        let (across, down) = (self.w.div_ceil(side), self.h.div_ceil(side));
        let near = |k: usize, n: usize| k * side..((k + 1) * side).min(n);
        let apart = self.apart();
        let probe = |i: usize| self.probe(&apart, near(i / across, self.h).flat_map(move |y| near(i % across, self.w).map(move |x| y * self.w + x)));
        (0..across * down).map(probe).collect()
    }

    fn probe(&self, apart: &[Stray], pixels: impl Iterator<Item = usize> + Clone) -> Probe {
        fn all<T: Copy + std::iter::Sum>(at: &(impl Iterator<Item = usize> + Clone), v: &[T]) -> T {
            at.clone().map(|i| v[i]).sum()
        }
        fn colour(at: &(impl Iterator<Item = usize> + Clone), v: &[V3]) -> V3 {
            at.clone().fold(V3::ZERO, |s, i| s + v[i])
        }
        let n = all(&pixels, self.air.count) as f32;
        if n == 0.0 {
            // The path of a square that the edge of the picture cuts may have
            // been outside.
            return Probe::default();
        }
        let weight = all(&pixels, self.air.weight);
        let (per, square) = (1.0 / weight, n / weight.powi(2));
        let often = n / (n - 1.0).max(1.0);
        // How two things go along, from the sum of their products and their sums.
        let along = |ab: f32, a: V3, b: V3| (ab * square - a.dot(b) * per * per) * often;
        let [air, shine] = [&self.air, &self.shine].map(|s| colour(&pixels, s.light));
        let from = self.from.each_ref().map(|s| colour(&pixels, s.light));
        let met = self.from.each_ref().map(|s| colour(&pixels, s.met));
        let mut found = Stray::default();
        pixels.clone().filter_map(|px| apart.get(px)).for_each(|s| found.join(s));
        let mets = [&self.shown.bodies, &self.shown.glosses];
        Probe {
            light: ((air + shine + from[0] + from[1] + found.light) * per).luma(),
            seen: along(all(&pixels, self.air.squares), air, air).max(0.0) + found.squares * square,
            shine: along(all(&pixels, self.shine.squares), shine, shine).max(0.0),
            lit: (0..LIT).map(|k| along(all(&pixels, self.from[k].squares), from[k], from[k]).max(0.0)).sum(),
            met: from_fn(|k| along(all(&pixels, mets[k]), met[k], met[k]).max(0.0)),
            both: from_fn(|k| along(all(&pixels, self.from[k].both), from[k], met[k])),
            work: all(&pixels, self.shown.work) / n,
            glance: all(&pixels, self.shown.glance) / n,
        }
    }

    /// Means and variances in place of the sums.
    fn finish(&mut self) {
        let s = &mut self.shown;
        for (px, (n, weight)) in self.air.count.iter().zip(self.air.weight.iter()).enumerate() {
            let (n, k) = (*n as f32, share(*weight));
            s.told.get_mut(px).into_iter().for_each(|t| *t = t.mean());
            s.strays.get_mut(px).into_iter().for_each(|t| *t = t.scaled(k));
            if n == 0.0 {
                continue;
            }
            s.body[px] *= k;
            s.gloss[px] *= k;
            s.normal[px] *= 1.0 / n;
            s.depth[px] /= n;
            s.bodies[px] = spread(s.bodies[px] * (n * k).powi(2), s.body[px].len2(), n);
            s.glosses[px] = spread(s.glosses[px] * (n * k).powi(2), s.gloss[px].len2(), n);
            s.normals[px] = spread(s.normals[px], s.normal[px].len2(), n);
            s.depths[px] = spread(s.depths[px], s.depth[px] * s.depth[px], n);
        }
        [&mut self.air, &mut self.shine].into_iter().chain(&mut self.from).for_each(SomeSums::finish);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shine_omits_unused_peak_buffers() {
        let all = Records::new([16, 16], 16, Extras::default());
        let (frame, _) = all.finish(Squares::new(16, 16, 1));
        assert!(frame.shine.light.peak[0].is_empty() && frame.shine.light.peak[1].is_empty());
        assert_eq!(frame.air.light.peak[0].len(), 256);
        assert_eq!(frame.lit[0].light.peak[0].len(), 256);
    }
}
