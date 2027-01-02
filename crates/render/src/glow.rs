//! Light that crosses a translucent body: in where a lamp shines on it, out
//! again far from there.
//!
//! A walk that starts where the camera looks finds the one bright spot on a
//! candle only by accident. So light from lamps and sun is left to paths only
//! where their walks come out nearby. The rest is worked out from its own end:
//! walks start all over the body, the more the brighter it is there, and leave
//! a soft patch where they come out. The places they start from belong to the
//! body, so what is left of their noise sticks to it like a stain, and does
//! not flicker. The sky lights a body evenly enough for paths to find.

use crate::cells::{side, Cell, Cells};
use crate::frame::Settings;
use crate::lights::Facing;
use crate::matter::Sight;
use crate::media::offsets;
use crate::patches::Patches;
use crate::path::surface::{look_up, Faces};
use crate::path::GROUP;
use crate::prepare::Prepared;
use crate::table::Table;
use crate::walk::{walk, Body, ACROSS};
use em_base::hash::{combine, combine64, unit, Rng};
use em_base::{par, Aabb, Fx8, V3x8, LANES, V3};
use em_field::Machine;
use em_geo::{Contact, Hit};
use em_scene::Slot;
use std::array::from_fn;
use std::f32::consts::{FRAC_2_PI, PI};

/// Walks for every pixel's worth of surface.
const WALKS: f32 = 6.0;
/// Places looked at for every walk that is started.
const TRIES: f32 = 2.0;
/// Pixels that a walk has to lead away for its light to be counted here.
const FAR: f32 = 12.0;
/// How much that grows where the camera does not look.
const UNSEEN: f32 = 8.0;
/// Nothing is gained if light fades over less than this share of the way.
const FADES: f32 = 0.33;
/// Radius of a patch relative to the way its light has come.
const WIDTH: f32 = 0.35;
/// Light may come out where the body has another colour than where it went in.
/// What is missing there, but for this share of the strongest colour, is not
/// made up for: the pith of a lemon would glow blue behind its yellow rind.
const MISSING: f32 = 0.12;
/// Edge of the cells that light is stored in, relative to the shortest way.
const CELL: f32 = 0.12;
/// Shutter time at which bodies are looked at.
const MIDDLE: f32 = 0.5;

#[derive(Default)]
pub struct Glow {
    /// By item.
    bodies: Vec<Option<Lit>>,
    cells: Cells<3>,
}

#[cfg(test)]
impl Glow {
    pub(crate) fn cells_room(&self) -> usize {
        self.cells.room()
    }
}

/// A body that light crosses.
struct Lit {
    /// How far away walks must come out to be counted here, cm.
    far: f32,
    /// Least edge of the cells that light is stored in, and what it is worked
    /// out from, both in the body's own coordinates.
    cell: f32,
    patches: Patches<Patch8>,
}

/// Light that comes out around a point.
struct Patch {
    at: V3,
    n: V3,
    r: f32,
    /// Per unit area in the middle.
    light: V3,
}

/// Eight patches looked at together; spare lanes carry no light.
struct Patch8 {
    at: V3x8,
    n: V3x8,
    r2: Fx8,
    light: V3x8,
}

impl Glow {
    pub fn new(r: &Prepared, set: &Settings) -> Glow {
        let soaks = |i: &em_scene::Item| {
            i.light.is_none()
                && i.shape.strands.is_none()
                && i.materials.iter().any(|m| m.drives(Slot::Sss) && m.hair.is_none())
        };
        if set.exact || r.lights.list().is_empty() || !r.scene.items.iter().any(soaks) {
            return Glow::default();
        }
        let lit = |(i, item)| if soaks(item) { Source::new(r, i as u32, set).and_then(Source::lit) } else { None };
        let bodies: Vec<Option<Lit>> = r.scene.items.iter().enumerate().map(lit).collect();
        let cells = if bodies.iter().any(Option::is_some) { Cells::new(set.squares().len()) } else { Cells::default() };
        Glow { bodies, cells }
    }

    /// Is the direct light counted here of walks through `item` that come out
    /// `way` cm from their start?
    #[inline(always)]
    pub fn is_far(&self, item: u32, way: f32) -> bool {
        self.bodies.get(item as usize).and_then(|b| b.as_ref()).is_some_and(|b| way >= b.far)
    }

    /// Light from far away that leaves a unit of area of `item` around `p`,
    /// if the body is white. `n` is the normal there and `size` the detail
    /// that matters, all in the item's own coordinates. Interpolated by random
    /// numbers `u`.
    pub fn at(&self, item: u32, p: V3, n: V3, size: f32, u: [f32; 3]) -> V3 {
        let Some(Some(body)) = self.bodies.get(item as usize) else { return V3::ZERO };
        let (side, own) = side(n);
        let cell = Cell::around(p, n, size.max(body.cell), u).of(combine64(own, item as u64));
        let [x, y, z] = self.cells.get(cell, |c| body.around(c.center(), side, c.edge()).to_array());
        V3::new(x, y, z)
    }
}

/// A body on which light falls.
struct Source<'a> {
    r: &'a Prepared<'a>,
    item: u32,
    /// Its triangles by size, and their area, cm^2.
    table: Table,
    area: f32,
    walks: f32,
    /// Shortest way to be counted, cm.
    far: f32,
}

/// A place on a body and the light that falls on it.
struct Spot {
    hit: Hit,
    key: u32,
    light: V3,
}

/// Where a walk sets out below a spot.
struct Start {
    spot: usize,
    p: V3,
    n: V3,
    body: Body,
}

impl<'a> Source<'a> {
    /// `None` for bodies that are too small in the picture, or that light does
    /// not cross.
    fn new(r: &'a Prepared<'a>, item: u32, set: &Settings) -> Option<Source<'a>> {
        let it = &r.matter.world.items[item as usize];
        let (mesh, xf) = (&it.shape.mesh, it.at(MIDDLE));
        let area = |t: usize| {
            let m = &r.matter.materials[r.matter.material(item, mesh.slot_of(t)) as usize];
            let [a, b, c] = mesh.corners(t, MIDDLE);
            if m.drives(Slot::Sss) { xf.vector(b - a).cross(xf.vector(c - a)).len() * 0.5 } else { 0.0 }
        };
        let table = Table::new(mesh.tri.len(), 1, |t, _| area(t));
        let (area, bounds, squares) = (table.sum, it.bounds(), set.squares());
        let seen = r.view.sees(bounds.center()) || bounds.corners().iter().any(|&c| r.view.sees(c));
        let px = r.view.pixel(bounds.center()) * squares.side as f32 * if seen { 1.0 } else { UNSEEN };
        let wanted = WALKS * area / (px * px);
        let walks = wanted.min(squares.len() as f32);
        let far = FAR * px * (wanted / walks).sqrt();
        let s = Source { r, item, table, area, walks, far };
        let spots: Vec<Spot> = (0..GROUP as u32).map(|i| s.spot(i)).collect();
        let fades = s.look(&mut Machine::default(), &spots).iter().map(|s| s.body.fades()).fold(0.0, f32::max);
        (fades > far * FADES && walks > 100.0).then_some(s)
    }

    /// Place `i` of a sequence that covers the body more and more evenly.
    fn spot(&self, i: u32) -> Spot {
        let key = combine(self.r.scene.items[self.item as usize].id as u32 ^ 0x610, i);
        let mesh = &self.r.matter.world.items[self.item as usize].shape.mesh;
        let u = (i as f64 * 0.618_033_988_749_895).fract() as f32;
        let tri = (self.table.sample(u, 0.5).0 * mesh.tri.len() as f32) as usize;
        let (a, b) = (unit(combine(key, 1)).sqrt(), unit(combine(key, 2)));
        let hit = Hit { t: 0.0, u: 1.0 - a, v: a * b, tri: tri.min(mesh.tri.len() - 1) as u32, item: self.item, ..Hit::MISS };
        Spot { hit, key, light: V3::ZERO }
    }

    /// The body at eight spots.
    fn places(&self, hits: [&Hit; LANES]) -> Contact {
        self.r.matter.world.contact(hits, Fx8::splat(MIDDLE))
    }

    /// Where walks from `spots` start, and what they go through.
    fn look(&self, machine: &mut Machine, spots: &[Spot]) -> Vec<Start> {
        let m = &self.r.matter;
        let mut order: Vec<(u32, u32)> = spots.iter().enumerate().map(|(i, s)| (m.material_at(&s.hit), i as u32)).collect();
        order.sort_unstable();
        let mut out = vec![];
        for same in order.chunk_by(|a, b| a.0 == b.0).flat_map(|s| s.chunks(GROUP)) {
            let mat = &m.materials[same[0].0 as usize];
            let seen = |part: &[(u32, u32)]| {
                let hits = from_fn(|l| &spots[part[l.min(part.len() - 1)].1 as usize].hit);
                // Looked at from outside.
                Faces::new(m, hits, -self.places(hits).ng, Fx8::splat(MIDDLE), Fx8::zero())
            };
            let mut faces: Vec<Faces> = same.chunks(LANES).map(seen).collect();
            let slots = look_up(m, machine, mat, &mut faces);
            out.extend(same.iter().enumerate().map(|(k, &(_, i))| {
                let (f, l) = (&faces[k / LANES], k % LANES);
                let slot = |s: Slot| slots[s as usize][k / LANES].lane(l);
                let color = V3::new(slot(Slot::ColorR), slot(Slot::ColorG), slot(Slot::ColorB)).max(V3::splat(0.01));
                Start { spot: i as usize, p: f.at.p.lane(l), n: f.ng.lane(l), body: Body::new(color, mat.sss_radius) }
            }));
        }
        out
    }

    /// Let direct light fall on spots, one look at one lamp each.
    fn shine(&self, machine: &mut Machine, spots: &mut [Spot]) {
        let mut ways = vec![];
        for spots in spots.chunks_mut(LANES) {
            let at = |l: usize| &spots[l.min(spots.len() - 1)];
            let Contact { p, ng: n, .. } = self.places(from_fn(|l| &at(l).hit));
            let u = |k: u32| Fx8::from_array(from_fn(|l| unit(combine(at(l).key, k))));
            let o = p + n * offsets(p);
            let look = self.r.lights.lamps_at(o, &Facing::matte(n)).sample(u(3), (u(4), u(5)));
            let share = look.pdf.gt(Fx8::zero()).select(look.d.dot(n).max(Fx8::zero()) / look.pdf, Fx8::zero());
            let (light, o, d, dist) = ((look.radiance * share).to_lanes(), o.to_lanes(), look.d.to_lanes(), look.dist.to_array());
            for (l, s) in spots.iter_mut().enumerate().filter(|(l, _)| light[*l] != V3::ZERO) {
                s.light = light[l];
                ways.push((Sight::to_light(o[l], d[l], dist[l], look.goal(l), MIDDLE, s.key), s));
            }
        }
        self.r.dim(machine, &mut ways.iter_mut().map(|w| &mut w.0).collect::<Vec<_>>());
        ways.into_iter().for_each(|(way, s)| s.light = s.light * way.left);
    }

    /// Follow the light that falls on the body to where it comes out.
    fn lit(self) -> Option<Lit> {
        let tries = (self.walks * TRIES) as usize;
        let batches = par::map(tries.div_ceil(GROUP), |b| {
            let mut spots: Vec<Spot> = (b * GROUP..tries.min((b + 1) * GROUP)).map(|i| self.spot(i as u32)).collect();
            self.shine(&mut Machine::default(), &mut spots);
            spots
        });
        let spots: Vec<Spot> = batches.into_iter().flatten().collect();
        // Every walk is to carry about as much light as any other.
        let load = spots.iter().map(|s| s.light.luma()).sum::<f32>() / self.walks;
        let start = |mut s: Spot| {
            let share = s.light.luma() / load;
            s.light = s.light * (self.area / tries as f32 / share.min(1.0));
            (unit(combine(s.key, 6)) < share).then_some(s)
        };
        let starts: Vec<Spot> = spots.into_iter().filter_map(start).collect();
        let patches = par::map(starts.len().div_ceil(GROUP), |b| self.follow(&starts[b * GROUP..starts.len().min((b + 1) * GROUP)]));
        let all: Vec<Patch> = patches.into_iter().flatten().collect();
        let cell = self.far * CELL / self.r.matter.world.items[self.item as usize].scale;
        (!all.is_empty()).then(|| Lit { far: self.far, cell, patches: Patches::new(all, Patch::bounds, Patch8::new) })
    }

    fn follow(&self, starts: &[Spot]) -> Vec<Patch> {
        let mut out = vec![];
        let world = &self.r.matter.world;
        let it = &world.items[self.item as usize];
        let inv = it.inv_at(MIDDLE);
        for Start { spot, p, n, body } in self.look(&mut Machine::default(), starts) {
            let s = &starts[spot];
            let (exit, _) = walk(world, self.item, MIDDLE, (p, n), &body, s.light, ACROSS, &mut Rng::new(combine(s.key, 7)));
            let Some(e) = exit else { continue };
            let way = (e.p - p).len();
            if way >= self.far {
                let r = way * WIDTH;
                let color = body.color().max(V3::splat(MISSING * body.color().max_comp()));
                let light = s.light * e.weight / color * (3.0 / (PI * r * r));
                out.push(Patch { at: inv.point(e.p), n: inv.vector(e.n).norm(), r: r / it.scale, light });
            }
        }
        out
    }
}

impl Patch {
    fn bounds(&self) -> Aabb {
        Aabb::new(self.at - V3::splat(self.r), self.at + V3::splat(self.r))
    }
}

impl Patch8 {
    fn new(p: &[&Patch]) -> Patch8 {
        let v = |f: fn(&Patch) -> V3| V3x8::from_lanes(|i| p.get(i).map_or(V3::ZERO, |p| f(p)));
        let r2 = Fx8::from_array(from_fn(|i| p.get(i).map_or(1.0, |p| p.r * p.r)));
        Patch8 { at: v(|p| p.at), n: v(|p| p.n), r2, light: v(|p| p.light) }
    }
}

impl Lit {
    /// Light leaving the surface around `p`, a point within half a cell of
    /// `edge` from it along `side`, the main direction of its normal.
    fn around(&self, p: V3, side: V3, edge: f32) -> V3 {
        let mut sum = V3::ZERO;
        let (one, soft) = (Fx8::one(), Fx8::splat(edge * edge));
        self.patches.near(p, edge, |s| {
            let q = V3x8::splat(p) - s.at;
            let along = s.n.dot(V3x8::splat(side));
            // How far `p` is off the patch does not count where the surface
            // may well pass.
            let off = q.dot(s.n);
            let lift = (off.abs() - along.abs() * (0.5 * edge)).max(Fx8::zero());
            let r2 = s.r2 + soft;
            let k = (one - (q.len2() - off.sq() + lift.sq()) / r2).max(Fx8::zero());
            // Thin bodies have another side, which light leaves elsewhere. The
            // way around an edge is longer than straight on: at a right angle
            // this share is what makes up for the light that is lost there.
            let same = ((along + 1.0) * FRAC_2_PI).min(one);
            let f = s.light * (k.sq() * same * s.r2 / r2);
            sum += V3::new(f.x.sum(), f.y.sum(), f.z.sum());
        });
        sum
    }
}
