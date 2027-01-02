//! Parsing and scene integration for the `fur` statement.
//!
//! One short word (`fur`) under any thing grows a natural coat with everyday
//! defaults, while optional formula fields control direction (`lie`, `whorl`,
//! `part`), `length`, `thick`, `density`, `curl`, `lift`, `clump`, `guard`,
//! and `where`.

use crate::args::{Got, Want};
use crate::ast::{Cmd, Span};
use crate::build::{Builder, Made, Names, LAST};
use crate::error::{err, Result};
use crate::fur_grow::{grow_coat, Parting, Spec, Whorl, F_CLUMP, F_CURL, F_DENS, F_LEN, F_LIFT, F_THICK};
use crate::fur_root::MAX_STRANDS;
use crate::group::{Group, Piece, Solid};
use crate::material::{Mat, MatRef};
use crate::place::Place;
use crate::sims::keyed;
use crate::value::Val;
use em_base::hash::{bytes64, combine, combine64};
use em_base::{v3, Xf, V3};
use em_field::Program;
use em_geo::Shape;
use em_scene::Hair;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Language keyword for growing a fur or hair coat on a thing.
pub const FUR: &str = "fur";

const WANT: [(&str, Want); 13] = [
    ("where", Want::Field),
    ("density", Want::Field),
    ("count", Want::Named),
    ("length", Want::Field),
    ("thick", Want::Field),
    ("lie", Want::Field),
    ("lift", Want::Field),
    ("curl", Want::Field),
    ("clump", Want::Field),
    ("guard", Want::Named),
    ("whorl", Want::Value),
    ("part", Want::Value),
    ("seed", Want::Named),
];

const SCALAR_KEYS: [&str; 7] = ["where", "density", "length", "thick", "lift", "curl", "clump"];

fn bearer<'n>(place: &Place, support: Option<&'n Rc<Solid>>, names: &'n Names) -> Option<&'n Rc<Solid>> {
    match &place.relation {
        Some((_, Some(t))) => Some(&names[t].solid),
        _ => support.or(names.get(LAST).map(|n| &n.solid)),
    }
}

fn get_val<'a>(vals: &'a HashMap<String, Val>, k: &str) -> Option<&'a Val> {
    vals.get(k)
}

fn made_piece(shape: Option<Arc<Shape>>, xf: Xf, mat: Mat, id: u64, hidden: bool) -> Made {
    let mut group = Group::default();
    let mut own_group = Group::default();
    if let Some(shape) = shape {
        let p = Piece { shape, xf, mats: Arc::from([mat]), id, light: None, no_shadow: hidden, off_camera: hidden, slight: false };
        own_group.pieces.push(p.clone());
        group.pieces.push(p);
    }
    Made { own: Solid::new(own_group), all: group, inner: Names::new() }
}

/// Ensure a coat material always activates cylindrical hair scattering.
fn as_hair_mat(mat: Mat) -> Mat {
    if mat.mat.hair.is_some() {
        return mat;
    }
    let mut inner = (*mat.mat).clone();
    inner.hair = Some(Hair::default());
    if (inner.ior - 1.5).abs() < 1e-4 {
        inner.ior = 1.55;
    }
    Mat { mat: Arc::new(inner), ..mat }
}

fn parse_whorl(nums: &[f32], at: Span) -> Result<Whorl> {
    if !(3..=5).contains(&nums.len()) {
        return err(at, "whorl takes x,y,z and optionally spin and radius");
    }
    let radius = nums.get(4).copied().unwrap_or(2.5);
    if !radius.is_finite() || radius <= 0.0 {
        return err(at, "whorl radius must be positive, e.g. whorl 0,5,0,.6,2.5");
    }
    Ok(Whorl { center: v3(nums[0], nums[1], nums[2]), spin: nums.get(3).copied().unwrap_or(0.6), radius })
}

fn parse_parting(nums: &[f32], at: Span) -> Result<Parting> {
    if !matches!(nums.len(), 3 | 6 | 7) {
        return err(at, "part takes x,y,z and optionally normal nx,ny,nz and width");
    }
    let raw_n = if nums.len() >= 6 { v3(nums[3], nums[4], nums[5]) } else { V3::X };
    if raw_n.len2() <= 1e-10 {
        return err(at, "part normal cannot be zero, e.g. part 0,8,0,1,0,0,1.5");
    }
    let width = nums.get(6).copied().unwrap_or(1.5);
    if !width.is_finite() || width <= 0.0 {
        return err(at, "part width must be positive, e.g. part 0,8,0,1,0,0,1.5");
    }
    Ok(Parting { center: v3(nums[0], nums[1], nums[2]), normal: raw_n.norm(), width })
}

fn check_fields(fields: &[Option<Program>; 7], b: &em_base::Aabb, t: f32, at: Span) -> Result<()> {
    for &(idx, min_hi, strict, max_lo, msg) in &[
        (F_DENS, 0.0, true, f32::INFINITY, "density must be positive (hairs per cm2), e.g. density 900"),
        (F_LEN, 0.0, true, f32::INFINITY, "length must be positive (cm), e.g. length 1.5"),
        (F_THICK, 0.0, true, f32::INFINITY, "thick must be positive (cm), e.g. thick .006"),
        (F_LIFT, 0.0, false, f32::INFINITY, "lift must be at least 0 (0 flat to 1 upright), e.g. lift .3"),
        (F_CURL, 0.0, false, f32::INFINITY, "curl must be at least 0, e.g. curl .25"),
        (F_CLUMP, 0.0, false, 1.0, "clump is a share from 0 to 1, e.g. clump .5"),
    ] {
        if let Some(p) = &fields[idx] {
            let [lo, hi] = p.eval_bounds([b.lo.x, b.hi.x], [b.lo.y, b.hi.y], [b.lo.z, b.hi.z], [t, t]);
            if (strict && hi <= min_hi) || (!strict && hi < min_hi) || lo > max_lo {
                return err(at, msg);
            }
        }
    }
    Ok(())
}

fn hash_floats(mut k: u64, fs: &[f32]) -> u64 {
    for &c in fs {
        k = combine64(k, c.to_bits() as u64);
    }
    k
}

/// Content hash of everything that decides the grown strands, so a coat is
/// reused across frames whenever its host surface and fields stay unchanged.
fn coat_key(base: &Solid, spec: &Spec) -> u64 {
    let mut k = bytes64(b"fur-coat");
    for p in base.group.pieces.iter().filter(|p| !p.slight && !p.shape.mesh.tri.is_empty()) {
        k = keyed(combine64(k, p.shape.key()), &p.xf);
    }
    for (i, f) in spec.fields.iter().chain(std::iter::once(&spec.lie_f)).enumerate() {
        k = combine64(k, f.as_ref().map_or(i as u64 + 17, Program::key));
    }
    k = combine64(k, spec.count.map_or(u64::MAX, |n| n as u64));
    k = combine64(k, spec.guard.to_bits() as u64);
    if let Some(w) = &spec.whorl {
        k = hash_floats(k, &[w.center.x, w.center.y, w.center.z, w.spin, w.radius]);
    }
    if let Some(pt) = &spec.parting {
        k = hash_floats(k, &[pt.center.x, pt.center.y, pt.center.z, pt.normal.x, pt.normal.y, pt.normal.z, pt.width]);
    }
    combine64(combine64(k, spec.seed as u64), spec.rooted as u64)
}

impl Builder<'_> {
    fn fur_field(&mut self, got: &Got, k: &str, dim: usize) -> Result<Option<Program>> {
        match got.fields.get(k) {
            Some((e, span)) => Ok(Some(self.at_once(|b| b.field(e, *span, dim..=dim))?)),
            None => Ok(None),
        }
    }

    fn fur_mat(&mut self, got: &Got, at: Span) -> Result<Mat> {
        let mut told = got.mat.clone().unwrap_or_default().edited(&got.edits);
        if told.sets.is_empty() && told.mods.is_empty() {
            if let Some(rgb) = crate::eval::named_color(&told.name) {
                told.name.clear();
                told.sets.push(("color".into(), Val::color(rgb)));
            }
        }
        let default_ref = MatRef { name: "_fur".into(), ..MatRef::default() };
        let mat_ref = if told.name.is_empty() && told.sets.is_empty() && told.mods.is_empty() {
            default_ref
        } else if told.name.is_empty() {
            default_ref.told(&told)
        } else {
            told
        };
        Ok(as_hair_mat(self.material(&mat_ref, at)?))
    }

    fn parse_fur_spec(&mut self, got: &Got, base: &Solid, rooted: bool, at: Span) -> Result<Spec> {
        let mut fields: [Option<Program>; 7] = Default::default();
        for (dst, k) in fields.iter_mut().zip(SCALAR_KEYS) {
            *dst = self.fur_field(got, k, 1)?;
        }
        let lie_f = self.fur_field(got, "lie", 3)?;
        let whorl = match get_val(&got.vals, "whorl") {
            Some(v) => {
                let Some(nums) = v.nums() else { return err(at, "whorl needs numbers x,y,z[,spin[,radius]]") };
                Some(parse_whorl(&nums, at)?)
            }
            None => None,
        };
        let parting = match get_val(&got.vals, "part") {
            Some(v) => {
                let Some(nums) = v.nums() else { return err(at, "part needs numbers x,y,z[,nx,ny,nz[,width]]") };
                Some(parse_parting(&nums, at)?)
            }
            None => None,
        };
        let count = match get_val(&got.vals, "count").and_then(|v| v.num()) {
            Some(n) if !n.is_finite() || n < 1.0 => return err(at, "count must be at least 1, e.g. count 4000"),
            Some(n) => Some((n.round() as usize).min(MAX_STRANDS)),
            None => None,
        };
        let guard = match get_val(&got.vals, "guard").and_then(|v| v.num()) {
            Some(g) if !g.is_finite() || !(0.0..=1.0).contains(&g) => return err(at, "guard is a share from 0 to 1, e.g. guard .35"),
            Some(g) => g,
            None => 0.32,
        };
        let seed_extra = get_val(&got.vals, "seed").and_then(|v| v.num()).unwrap_or(0.0) as u32;
        check_fields(&fields, &base.bounds, self.env.clock.t, at)?;
        Ok(Spec {
            fields,
            lie_f,
            count,
            guard,
            whorl,
            parting,
            time: self.env.clock.t,
            seed: combine(self.env.seed as u32, seed_extra ^ 0x243f_6a88),
            leeway: self.cache.grain.leeway,
            rooted,
        })
    }

    /// Evaluate a `fur` statement, growing a coat directly on its parent or `on X`.
    pub(crate) fn furry(&mut self, c: &Cmd, at: Span, support: Option<&Rc<Solid>>, names: &Names) -> Result<Made> {
        if !c.body.is_empty() {
            return err(at, "fur takes no indented lines; put fur under the thing it grows on");
        }
        let want: Vec<(String, Want)> = WANT.iter().map(|&(n, w)| (n.into(), w)).collect();
        let got = self.arguments(FUR, &want, false, &c.args, names)?;
        let Some(base) = bearer(&got.place, support, names) else {
            return err(at, "fur needs something to grow on: put it under a thing, or write fur on head");
        };
        let Some((first_piece, first_xf)) = base.group.solids().next() else {
            return err(at, "fur needs a solid surface to grow on (not a light or empty group)");
        };
        let rooted = names.is_timed(base);
        self.env.timed |= rooted;
        let spec = self.parse_fur_spec(&got, base, rooted, at)?;
        let mat = self.fur_mat(&got, at)?;

        if self.unused() || self.cache.proof || (self.cache.check && !self.is_authors()) {
            return Ok(made_piece(None, Xf::ID, mat, 0, false));
        }
        if self.cache.grain.is_first() {
            self.cache.grain.coarse = true;
            return Ok(made_piece(Some(first_piece.shape.clone()), first_xf, mat, 0, true));
        }

        let key = coat_key(base, &spec);
        let rough = self.cache.grain.key(key);
        let shape = if let Some(s) = self.cache.shapes.get(key) {
            Some(s)
        } else if let Some(s) = self.cache.shapes.get(rough) {
            self.cache.grain.coarse = true;
            Some(s)
        } else {
            let strands = grow_coat(base, &spec);
            if strands.is_empty() {
                None
            } else {
                let coarse = spec.leeway > 0.0;
                self.cache.grain.coarse |= coarse;
                let store_key = if coarse { rough } else { key };
                let s = Shape::from_strands(strands).roughly(coarse);
                Some(self.cache.shapes.store(store_key, s, self.env.timed, self.env.seed))
            }
        };
        let id = combine(spec.seed, 0x1319_8a2e) as u64;
        Ok(made_piece(shape, Xf::ID, mat, id, false))
    }
}

#[cfg(test)]
mod tests {
    use crate::build::Cache;
    use crate::film::Film;
    use em_geo::{Placed, Ray, World};

    #[test]
    fn fur_builds_and_traces_strands() {
        let src = "ball 5 at 0,0,0\n  fur\nvoid\nlight left\nshot 2s 85mm f4 from 0,5,30 on 0,5,0\n";
        let film = Film::compile(src).expect("compile");
        let sh = film.shapes(0, 1.0, &mut Cache::default(), |_| |_| 0.01).expect("shapes");
        let strand_items: Vec<_> = sh.scene.items.iter().filter(|i| i.shape.strands.is_some()).collect();
        assert!(!strand_items.is_empty(), "expected strand item in shapes scene");
        let si = strand_items[0];
        let s = si.shape.strands.as_ref().unwrap();
        assert!(!si.off_camera, "fur piece must be visible to camera");
        assert!(s.meta.len() > 1000, "expected thousands of hairs, got {}", s.meta.len());
        let world = World::new(vec![Placed::new(si.shape.clone(), si.xf[0], si.xf[1])]);
        let mut hits = 0;
        for dy in -20..=20 {
            for dx in -20..=20 {
                let r = Ray {
                    o: em_base::v3(dx as f32 * 0.2, 5.0 + dy as f32 * 0.2, 20.0),
                    d: -em_base::V3::Z,
                    tmin: 0.0,
                    tmax: f32::INFINITY,
                };
                if world.hit(r, 0.0).item != em_geo::Hit::NONE {
                    hits += 1;
                }
            }
        }
        assert!(hits > 100, "expected many ray hits on fur coat, got {hits}");
    }

    fn coat(src: &str, leeway: f32) -> std::sync::Arc<em_geo::Strands> {
        let film = Film::compile(src).expect("compile");
        let sh = film.shapes(0, 0.5, &mut Cache::default(), |_| move |_| leeway).expect("shapes");
        sh.scene.items.iter().find_map(|i| i.shape.strands.clone()).expect("a coat")
    }

    #[test]
    fn hairs_of_a_long_body_stay_with_their_own_bundle() {
        let s = coat("box 8,8,320 at 0,0,0\n  fur density 60 length .5 thick .01 clump .9\nvoid\nshot 1s\n", 1e-4);
        let far = |i: usize| {
            let of = &s.p[s.starts[i] as usize..s.starts[i + 1] as usize];
            of.iter().map(|p| (em_base::v3(p[0], p[1], p[2]) - s.meta[i].root).len()).fold(0.0, f32::max)
        };
        let most = (0..s.meta.len()).map(far).fold(0.0, f32::max);
        assert!(most < 1.5, "a hair half a centimetre long ends {most} cm from its root");
    }

    #[test]
    fn a_coat_seen_from_afar_has_fewer_and_wider_hairs_that_hide_as_much() {
        let src = "ball 10 at 0,0,0\n  fur density 900 length 1 thick .006 clump 0 guard 1\nvoid\nshot 1s\n";
        let hides = |s: &em_geo::Strands| (0..s.meta.len()).map(|i| s.p[s.starts[i] as usize][3] as f64).sum::<f64>();
        let (near, far) = (coat(src, 1e-4), coat(src, 0.08));
        assert!(far.meta.len() * 5 < near.meta.len(), "{} hairs near, {} far", near.meta.len(), far.meta.len());
        let share = hides(&far) / hides(&near);
        assert!((0.93..1.07).contains(&share), "from afar the coat hides {share} of what it does near");
    }

    #[test]
    fn fur_accepts_tints_and_refuses_bad_settings_with_hints() {
        for good in [
            "ball 5\n  fur cream\nvoid",
            "ball 5\n  fur tabby #d47228\nvoid",
            "ball 5\n  fur hair #22160e length 1.5 curl .3\nvoid",
        ] {
            let film = Film::compile(good).unwrap_or_else(|e| panic!("{good}: {e:?}"));
            assert!(film.proofread().is_empty(), "{good}");
        }
        for (bad, want) in [
            ("fur\nvoid", "grow on"),
            ("ball 5\n  fur count 0\nvoid", "at least 1"),
            ("ball 5\n  fur guard 40\nvoid", "from 0 to 1"),
            ("ball 5\n  fur length 0\nvoid", "positive"),
            ("ball 5\n  fur thick -1\nvoid", "positive"),
            ("ball 5\n  fur density 0\nvoid", "positive"),
            ("ball 5\n  fur clump 2\nvoid", "from 0 to 1"),
            ("ball 5\n  fur whorl 0,5,0,.5,0\nvoid", "positive"),
            ("ball 5\n  fur part 0,5,0,0,0,0,1\nvoid", "cannot be zero"),
            ("ball 5\n  fur\n    ball 1\nvoid", "indented lines"),
            ("def none\n  if 0\n    ball 1\nnone\n  fur\nvoid", "solid surface"),
        ] {
            let film = Film::compile(bad).unwrap_or_else(|e| panic!("compile {bad}: {e:?}"));
            let errs = film.proofread();
            let got = errs
                .first()
                .map(|e| e.msg.clone())
                .or_else(|| film.shapes(0, 0.0, &mut Cache::default(), |_| |_| 0.1).err().and_then(|v| v.into_iter().next().map(|e| e.msg)))
                .unwrap_or_default();
            assert!(got.contains(want), "{bad} -> got '{got}', want '{want}'");
        }
    }
}
