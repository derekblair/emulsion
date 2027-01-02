//! Scenery built for one camera: land and water to the horizon, plants, stones
//! or leaves sown over the land, and what falls through the air.
//!
//! The statements only record what is wanted. Once the camera of the shot is
//! known, `raise` turns the records into geometry, fine where the lens comes
//! close and coarse where it never does. What the camera does during the
//! whole shot decides that once, so detail never pops.

mod fall;
mod horizon;
mod land;
mod sea;
mod sow;
mod stir;
mod thing;
mod wind;

pub use fall::{Falling, Flock};
pub use land::Land;
pub use sea::{Sea, Swell};
pub use sow::{Crop, Sown};
pub(crate) use sow::{COARSE, CROWD};
pub use stir::stir;
use thing::Thing;
pub use wind::Wind;

use crate::ast::{Cmd, Span};
use crate::build::{Builder, Names};
use crate::error::Result;
use crate::group::Group;
use crate::place::Place;
use em_base::{hash, v3, V3};
use em_scene::Haze;
use horizon::Horizon;
use std::rc::Rc;

/// Statements handled here.
pub const VISTA: &[&str] = &["land", "sea", "sow", "fall"];

/// Half the side of land and water, cm.
const REACH: f32 = 4_000_000.0;

#[derive(Clone)]
pub enum Wish {
    Land(Rc<Land>),
    Sea(Rc<Sea>),
    Sown(Rc<Sown>),
    Falling(Rc<Falling>),
}

/// A wish and where its origin stands.
#[derive(Clone)]
pub struct Vista {
    pub wish: Wish,
    pub at: V3,
    pub id: u64,
    /// The line of the author that it goes back to, if it stands in the
    /// library, and what that line makes.
    pub by: Option<(Rc<str>, Span)>,
}

impl Vista {
    /// Height of what things stand or float on, if this is any of that.
    pub fn top(&self, x: f32, z: f32) -> Option<f32> {
        match &self.wish {
            Wish::Land(l) => Some(l.at(x - self.at.x, z - self.at.z) + self.at.y),
            Wish::Sea(_) => Some(self.at.y),
            Wish::Sown(_) | Wish::Falling(_) => None,
        }
    }
}

/// What is wrong with `more` where there `is` some already? Land and sea go on
/// to the horizon, and two of a kind would lie in each other all the way.
pub(crate) fn crowd(is: &[Vista], more: &[Vista]) -> Option<String> {
    let kinds: [(&str, fn(&Wish) -> bool); 2] = [("land", |w| matches!(w, Wish::Land(_))), ("sea", |w| matches!(w, Wish::Sea(_)))];
    kinds.into_iter().find_map(|(what, one)| {
        let [old, new] = [is, more].map(|v| v.iter().filter(|v| one(&v.wish)).count());
        (new > 0 && old + new > 1).then(|| format!("a {what} goes on to the horizon, so a shot has one: with this it has {}", old + new))
    })
}

/// Where things can grow: the land, as far as no water covers it.
struct Soil<'a> {
    land: Option<(&'a Land, V3)>,
    water: Option<V3>,
    end: Horizon,
}

impl Soil<'_> {
    fn of<'a>(all: &'a [Vista], view: &Viewpoint) -> Soil<'a> {
        let (mut land, mut water) = (None, None::<V3>);
        for v in all {
            match &v.wish {
                Wish::Land(l) if land.is_none() => land = Some((&**l, v.at)),
                Wish::Sea(_) if water.is_none_or(|w| w.y < v.at.y) => water = Some(v.at),
                _ => {}
            }
        }
        let at = water.or(land.map(|l| l.1)).unwrap_or(V3::ZERO);
        Soil { land, water, end: Horizon::new(view, at) }
    }

    /// Height at the centre of a patch of half size `r`, and its slopes.
    fn lie(&self, x: f32, z: f32, r: f32) -> (f32, f32, f32) {
        self.lies(&[(x, z, r)])[0]
    }

    /// Heights at the centres of many `(x, z, r)` patches, and their slopes.
    fn lies(&self, queries: &[(f32, f32, f32)]) -> Vec<(f32, f32, f32)> {
        let Some((l, o)) = &self.land else { return vec![(0.0, 0.0, 0.0); queries.len()] };
        let shifted: Vec<(f32, f32, f32)> = queries.iter().map(|&(x, z, r)| (x - o.x, z - o.z, r)).collect();
        l.lies(&shifted)
            .into_iter()
            .zip(queries)
            .map(|((y, a, b), &(x, z, _))| (y + o.y + self.end.rise(v3(x, 0.0, z)), a, b))
            .collect()
    }

    /// How deep under water `p` lies, or less than nothing.
    fn depth(&self, p: V3) -> f32 {
        self.water.map_or(f32::NEG_INFINITY, |w| w.y + self.end.rise(p) - p.y)
    }

    /// Lowest and highest places on many patches `(x, z, half)` in one batch.
    fn spans(&self, queries: &[(f32, f32, f32)]) -> Vec<(f32, f32)> {
        let mut looks = Vec::with_capacity(queries.len() * 9);
        for &(x, z, r) in queries {
            for i in 0..9 {
                looks.push(v3(x + r * (i % 3) as f32 - r, 0.0, z + r * (i / 3) as f32 - r));
            }
        }
        self.on(&looks)
            .chunks_exact(9)
            .map(|pts| pts.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p.y), hi.max(p.y))))
            .collect()
    }

    /// `p` lifted onto the land.
    fn on(&self, p: &[V3]) -> Vec<V3> {
        let Some((l, o)) = &self.land else { return p.to_vec() };
        let level: Vec<V3> = p.iter().map(|q| v3(q.x - o.x, 0.0, q.z - o.z)).collect();
        l.over(&level).iter().zip(p).map(|(h, q)| v3(q.x, h + o.y + self.end.rise(*q), q.z)).collect()
    }
}

/// What scenery depends on besides itself.
pub struct Conditions<'a> {
    pub view: &'a Viewpoint,
    pub wind: Wind,
    /// Seconds for which the shutter opens now. Water, which has to be worked
    /// out for each exposure, is there only then.
    pub exposure: Option<f32>,
    /// Things in the way.
    pub names: &'a Names,
}

/// The camera at one moment of a shot.
pub struct Pose {
    pub eye: V3,
    pub dir: V3,
    /// Focal length in mm, stop, and distance of what is sharp, cm.
    pub focal: f32,
    pub fstop: f32,
    pub focus: f32,
}

/// Everything the camera does during a shot, as far as detail depends on it.
pub struct Viewpoint {
    /// Lens positions, unit directions, half the angle across the corners,
    /// and its precomputed cosine and sine.
    poses: Vec<(V3, V3, f32, f32, f32)>,
    /// Deduplicated poses with precomputed `cos_h * cos_h` for `sees()`.
    unique_poses: Vec<(V3, V3, f32, f32, f32, f32)>,
    /// Deduplicated lens positions for `nearest()`.
    unique_eyes: Vec<V3>,
    /// Width of the pupil and distance of what is sharp at each of them, cm.
    lens: Vec<(f32, f32)>,
    /// Smallest angle a pixel covers in a picture `PIXELS` wide.
    pub pixel: f32,
    /// What counts as that for the nets of land and water: a picture of shapes does with coarser ones.
    pub net: f32,
    /// Share of the light that haze takes per cm.
    haze: f32,
}

/// Width of the picture that detail is made for. Finer geometry would only
/// be averaged away again.
const PIXELS: f32 = 1000.0;
/// What is smaller than this share of the disc into which the lens blurs every
/// point of it does not show.
const LOST: f32 = 0.2;
/// Share of the light from behind haze that nobody misses.
const HIDDEN: f32 = 0.005;
/// Nobody films through what the lens would blur over more than this share of
/// the picture's width.
const BLOT: f32 = 0.025;

impl Viewpoint {
    /// Nothing below the angle `least` is wanted of land and water.
    pub fn new(poses: impl Iterator<Item = Pose>, aspect: f32, haze: Option<&Haze>, least: f32) -> Viewpoint {
        let (mut all, mut unique_poses, mut unique_eyes, mut lens, mut pixel) = (vec![], vec![], vec![], vec![], f32::INFINITY);
        for p in poses {
            let tan = 18.0 / p.focal;
            // Handheld cameras stray a little from their path.
            let half = (tan * (1.0 + 1.0 / (aspect * aspect)).sqrt()).atan() * 1.06 + 0.02;
            let (sin_h, cos_h) = half.sin_cos();
            let dir = p.dir.norm();
            all.push((p.eye, dir, half, cos_h, sin_h));
            if !unique_poses.iter().any(|&(e, d, h, _, _, _)| e == p.eye && d == dir && h == half) {
                unique_poses.push((p.eye, dir, half, cos_h, sin_h, cos_h * cos_h));
            }
            if !unique_eyes.contains(&p.eye) {
                unique_eyes.push(p.eye);
            }
            lens.push((0.1 * p.focal / p.fstop, p.focus));
            pixel = pixel.min(2.0 * tan / PIXELS);
        }
        let haze = haze.map_or(0.0, |h| (h.scatter + h.absorb).luma());
        Viewpoint { poses: all, unique_poses, unique_eyes, lens, pixel, net: pixel.max(least), haze }
    }

    /// How many triangles even water may have that has at most `most` in a film: as many for each pixel.
    pub fn share(&self, most: usize) -> usize {
        (most as f32 * (self.pixel / self.net).powi(2)) as usize
    }

    /// How far it sees: haze hides what is beyond.
    pub fn reach(&self) -> f32 {
        if self.haze > 0.0 { -HIDDEN.ln() / self.haze } else { f32::INFINITY }
    }

    /// Distance from which on parts of this size do not show: they are smaller
    /// than a pixel, or lie so far behind what is sharp that they blur away.
    pub fn loses(&self, size: f32) -> f32 {
        let blurred = |&(pupil, focus): &(f32, f32)| focus * (1.0 + size / (LOST * pupil));
        self.lens.iter().map(blurred).fold(0.0, f32::max).min(self.pales(size / self.pixel))
    }

    /// Smallest blur disc diameter in world space at `p` behind focus across all poses, cm.
    #[inline(always)]
    pub fn far_blur(&self, p: V3) -> f32 {
        if self.poses.is_empty() {
            return 0.0;
        }
        self.poses
            .iter()
            .zip(&self.lens)
            .map(|(q, &(pupil, focus))| pupil * ((p - q.0).len() - focus).max(0.0) / focus.max(1e-3))
            .fold(f32::INFINITY, f32::min)
    }

    /// Haze takes contrast as distance takes size: what clear air would show up
    /// to `far` is lost where both together have taken as much.
    fn pales(&self, far: f32) -> f32 {
        let all = self.haze * far;
        if all < 1e-3 {
            return far;
        }
        // Newton's way to the w with w exp(w) = all.
        let mut w = all.ln_1p();
        for _ in 0..4 {
            w -= (w - all * (-w).exp()) / (1.0 + w);
        }
        w / self.haze
    }

    /// Around each place of the lens, how near is too near for what stands as
    /// high as the lens: it would be a blot across the picture.
    pub fn elbow_room(&self) -> impl Iterator<Item = (V3, f32)> + '_ {
        let blot = BLOT * PIXELS * self.pixel;
        self.eyes().zip(&self.lens).map(move |(e, &(pupil, focus))| (e, 1.0 / (blot / pupil + 1.0 / focus)))
    }

    /// From `p` to the nearest the lens ever comes.
    #[inline(always)]
    pub fn nearest(&self, p: V3) -> V3 {
        let mut best = self.unique_eyes[0] - p;
        let mut best_d2 = best.len2();
        for &eye in &self.unique_eyes[1..] {
            let v = eye - p;
            let d2 = v.len2();
            if d2 < best_d2 {
                best_d2 = d2;
                best = v;
            }
        }
        best
    }

    pub fn distance(&self, p: V3) -> f32 {
        self.nearest(p).len()
    }

    /// All places of the lens.
    pub fn eyes(&self) -> impl Iterator<Item = V3> + '_ {
        self.poses.iter().map(|q| q.0)
    }

    /// Where the camera is on the whole.
    pub fn middle(&self) -> V3 {
        self.poses.iter().fold(V3::ZERO, |s, q| s + q.0) / self.poses.len() as f32
    }

    /// Distance from `p` to the nearest lens if `p` itself is visible, else `None`.
    #[inline(always)]
    pub fn seen_distance(&self, p: V3) -> Option<f32> {
        if self.unique_poses.len() == 1 && self.unique_eyes.len() == 1 {
            let (eye, dir, half, cos_h, _, cos2) = self.unique_poses[0];
            let v = p - eye;
            let d2 = v.len2();
            if d2 == 0.0 || half >= std::f32::consts::PI {
                return Some(d2.sqrt());
            }
            let lhs = v.dot(dir);
            let rhs2 = cos2 * d2;
            let hit = if cos_h >= 0.0 {
                lhs > 0.0 && lhs * lhs > rhs2
            } else {
                lhs >= 0.0 || lhs * lhs < rhs2
            };
            return hit.then(|| d2.sqrt());
        }
        self.sees(p, 0.0).then(|| self.nearest(p).len())
    }

    /// Can anything within `r` of `p` ever be in the picture?
    #[inline(always)]
    pub fn sees(&self, p: V3, r: f32) -> bool {
        let r2 = r * r;
        for &(eye, dir, half, cos_h, sin_h, cos2) in &self.unique_poses {
            let v = p - eye;
            let d2 = v.len2();
            if d2 <= r2 || half >= std::f32::consts::PI {
                return true;
            }
            if half > std::f32::consts::FRAC_PI_2 && r2 >= d2 * (1.0 - cos2) {
                return true;
            }
            let lhs = v.dot(dir) + sin_h * r;
            let rhs2 = cos2 * (d2 - r2);
            let hit = if cos_h >= 0.0 {
                lhs > 0.0 && lhs * lhs > rhs2
            } else {
                lhs >= 0.0 || lhs * lhs < rhs2
            };
            if hit {
                return true;
            }
        }
        false
    }

    fn key(&self) -> u64 {
        let nums = |q: &(V3, V3, f32, f32, f32)| [q.0.x, q.0.y, q.0.z, q.1.x, q.1.y, q.1.z, q.2];
        let lens = self.lens.iter().flat_map(|l| [l.0, l.1]).chain([self.haze]);
        self.poses.iter().flat_map(nums).chain(lens).chain([self.net]).fold(self.pixel.to_bits() as u64, |k, v| hash::combine64(k, v.to_bits() as u64))
    }
}

impl Builder<'_> {
    /// Record a statement.
    pub(crate) fn vista(&mut self, c: &Cmd, at: Span, names: &Names) -> Result<(Group, Place)> {
        let (wish, place) = match c.head.as_str() {
            "land" => self.land(&c.args, at, names).map(|(l, p)| (Wish::Land(Rc::new(l)), p)),
            "sea" => self.sea(&c.args, at, names).map(|(s, p)| (Wish::Sea(Rc::new(s)), p)),
            "fall" => self.fall(c, at, names).map(|(f, p)| (Wish::Falling(Rc::new(f)), p)),
            _ => self.sow(c, at, names).map(|(s, p)| (Wish::Sown(Rc::new(s)), p)),
        }?;
        let v = Vista { wish, at: V3::ZERO, id: self.env.seed, by: self.author.clone() };
        Ok((Group { vistas: vec![v], set: true, ..Group::default() }, place))
    }

    /// Turn all wishes of `g` into pieces.
    pub(crate) fn grow(&mut self, g: &mut Group, now: &Conditions) -> Result<()> {
        let vistas = std::mem::take(&mut g.vistas);
        if !vistas.is_empty() && self.cache.grain.waits() {
            return Ok(());
        }
        let soil = Soil::of(&vistas, now.view);
        let mut feet: Vec<land::Footprint> = vec![];
        let soft = soil.land.is_some_and(|(l, _)| l.soft().is_some());
        // Collect grounded stones and trunks already placed on soft ground so
        // loose sand and snow can settle or drift around their bases.
        if soft {
            for p in &g.pieces {
                let b = p.shape.bounds().transformed(&p.xf);
                let sz = b.size();
                let r = 0.25 * (sz.x + sz.z);
                if sz.y < 16.0 || r < 14.0 || r > 320.0 {
                    continue;
                }
                let mid = b.center();
                if now.view.distance(mid) > 6500.0 {
                    continue;
                }
                let gy = soil.lie(mid.x, mid.z, 0.0).0;
                if b.lo.y <= gy + 18.0 && b.hi.y >= gy - 4.0 {
                    // For tall trunks measure collar girth near the ground rather than crown spread.
                    let rad = if sz.y >= 120.0 {
                        p.shape
                            .mesh
                            .p
                            .iter()
                            .map(|&q| p.xf.point(q))
                            .filter(|q| q.y >= gy - 5.0 && q.y <= gy + 55.0)
                            .map(|q| (q.x - mid.x).hypot(q.z - mid.z))
                            .fold(0.0f32, f32::max)
                            .clamp(9.0, r)
                    } else {
                        r
                    };
                    feet.push(land::Footprint { x: mid.x, z: mid.z, r: rad, tall: sz.y, seed: p.id as u32 });
                }
            }
        }
        let wind = [now.wind.dir.x, now.wind.dir.z];
        // Soft ground is raised when all stands on it, trunks and boulders that were sown too, and
        // goes to the place that it has in the film.
        let mut lands = vec![];
        for v in &vistas {
            if soft && matches!(v.wish, Wish::Land(_)) {
                lands.push((g.pieces.len(), v));
                continue;
            }
            let mut raise = |b: &mut Self| match &v.wish {
                Wish::Land(l) => b.raise_land(l, v, &soil.end, now.view, &[], wind).map(|p| g.pieces.push(p)),
                Wish::Sea(s) => b.raise_sea(s, v, &soil, now).map(|out| {
                    if let Some((p, w)) = out {
                        g.pieces.push(p);
                        g.waters.push(w);
                    }
                }),
                Wish::Sown(s) => b.in_full(|b| b.raise_sown(s, v, &soil, now, g, &mut feet)),
                Wish::Falling(f) => b.in_full(|b| b.raise_falling(f, v, &soil, now, g)),
            };
            match &v.by {
                Some((name, at)) => self.on_behalf(name, *at, raise)?,
                None => raise(self)?,
            }
        }
        if feet.len() > 96 {
            let eye = now.view.middle();
            feet.sort_by(|a, b| {
                let da = (a.x - eye.x).hypot(a.z - eye.z);
                let db = (b.x - eye.x).hypot(b.z - eye.z);
                da.total_cmp(&db)
            });
            feet.truncate(96);
        }
        for (k, (place, v)) in lands.into_iter().enumerate() {
            let mut raise = |b: &mut Self| match &v.wish {
                Wish::Land(l) => b.raise_land(l, v, &soil.end, now.view, &feet, wind).map(|p| g.pieces.insert(place + k, p)),
                _ => Ok(()),
            };
            match &v.by {
                Some((name, at)) => self.on_behalf(name, *at, raise)?,
                None => raise(self)?,
            }
        }
        Ok(())
    }

    /// Make things as fine as a film has them: where the copies of a thing are, and how many, depends on how fine it is, and nobody
    /// should look for a tree where the film has none.
    fn in_full<T>(&mut self, make: impl FnOnce(&mut Self) -> T) -> T {
        let leeway = std::mem::take(&mut self.cache.grain.leeway);
        let made = make(self);
        self.cache.grain.leeway = leeway;
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::hash::Rng;

    #[test]
    fn viewpoint_sees_matches_trig_formula() {
        let mut rng = Rng::new(7);
        for focal in [8.0f32, 14.0, 28.0, 50.0, 100.0] {
            let eye = v3(1.0, 2.0, 3.0);
            let dir = v3(0.3, -0.2, -0.9).norm();
            let view = Viewpoint::new([Pose { eye, dir, focal, fstop: 4.0, focus: 100.0 }].into_iter(), 1.5, None, 0.0);
            let (_, _, half, _, _) = view.poses[0];
            for _ in 0..2000 {
                let p = v3(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0), rng.range(-50.0, 50.0));
                let r = rng.range(0.0, 25.0);
                let v = p - eye;
                let d = v.len();
                let angle = (v.dot(dir) / d).clamp(-1.0, 1.0).acos();
                let limit = half + (r / d).min(1.0).asin();
                if (angle - limit).abs() < 1e-4 {
                    continue;
                }
                let want = d <= r || angle < limit;
                assert_eq!(view.sees(p, r), want, "focal={focal} p={p:?} r={r} angle={angle} limit={limit}");
            }
        }
    }
}
