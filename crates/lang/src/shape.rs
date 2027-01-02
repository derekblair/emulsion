//! From a primitive's mesh to a finished shape: fields over the surface,
//! bending, relief, and the cache that keeps shapes from being built twice.

use crate::ast::{Expr, Span};
use crate::build::Builder;
use crate::error::{err, Result};
use crate::group::Piece;
use crate::limits;
use crate::material::Mat;
use crate::sims::keyed;
use crate::sizes;
use crate::solid::Functions;
use crate::value::S;
use em_base::{hash, v3, V3};
use em_field::{at_point, Graph, Input, Program, N};
use em_geo::{Mesh, Shape, Sites};
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

/// What to do where there is no room for one more.
pub(crate) const FEWER: &str = "let things be copies of one, or make them coarser";

/// Times that a shape which depends on the clock is there: as it was at first,
/// an instant ago, and now.
const STAGES: usize = 3;

/// Every shape that was built, by what it was made from.
#[derive(Clone, Default)]
pub struct Shapes {
    kept: HashMap<u64, Arc<Shape>>,
    /// Triangles of all of them.
    held: usize,
    /// Those of the beds that this shot sows, which are kept with the fields.
    sown: usize,
    /// There is no end to those that depend on the clock: only the shapes of
    /// this instant and of the one before are kept.
    passing: [HashMap<u64, Arc<Shape>>; 2],
    /// Triangles of those of this instant.
    moving: usize,
    /// When the shot began, and what each object that changes with the clock
    /// looked like then. Most only move their corners about.
    began: Option<f32>,
    first: HashMap<u64, Arc<Shape>>,
    opening: bool,
}

impl Shapes {
    pub fn new_shot(&mut self) {
        *self = Shapes { kept: std::mem::take(&mut self.kept), held: self.held, ..Shapes::default() };
    }

    /// Now everything is built as it is at time `t`.
    pub fn new_instant(&mut self, t: f32) {
        self.opening = *self.began.get_or_insert(t) == t;
        self.passing.swap(0, 1);
        self.passing[0].clear();
        self.moving = 0;
    }

    /// Release large per-instant pre-motion meshes once an exposure has been built.
    pub(crate) fn clear_heavy_passing(&mut self) {
        if self.moving > 100_000 {
            self.passing[0].clear();
            self.passing[1].clear();
            self.moving = 0;
        }
    }

    /// Is there room for so many triangles more?
    fn holds(&self, more: usize) -> bool {
        self.held + self.sown + STAGES * self.moving + more <= limits::TRIANGLES
    }

    /// Let go of those that nothing is made of any more.
    fn let_go(&mut self) {
        self.kept.retain(|_, s| Arc::strong_count(s) > 1);
        self.held = self.kept.values().map(|s| s.mesh.tri.len()).sum();
    }

    pub(crate) fn has(&self, key: u64) -> bool {
        self.kept.contains_key(&key) || self.passing.iter().any(|p| p.contains_key(&key))
    }

    pub(crate) fn get(&mut self, key: u64) -> Option<Arc<Shape>> {
        if let Some(s) = self.kept.get(&key).or_else(|| self.passing[0].get(&key)) {
            return Some(s.clone());
        }
        // Still the same as an instant ago.
        let s = self.passing[1].remove(&key)?;
        self.moving += s.mesh.tri.len();
        self.passing[0].insert(key, s.clone());
        Some(s)
    }

    fn keep(&mut self, key: u64, shape: Shape) -> Arc<Shape> {
        self.held += shape.mesh.tri.len();
        let s = Arc::new(shape.known_by(key));
        self.kept.insert(key, s.clone());
        s
    }

    /// All `parts` as one shape, as `alone` makes it. If each lies and is slotted as
    /// it was once before, it is the same shape again: so equal things have one
    /// between them, wherever they stand.
    pub(crate) fn join(&mut self, parts: &[Piece], slots: &[Vec<u8>]) -> Arc<Shape> {
        let key = parts.iter().zip(slots).fold(hash::bytes64(b"joined"), |key, (p, slots)| {
            keyed(hash::combine64(hash::combine64(key, p.shape.key()), hash::bytes64(slots)), &p.xf)
        });
        match self.get(key) {
            Some(s) => s,
            None => self.keep(key, joined(parts, slots)),
        }
    }

    /// Add what the object `id` looks like at this instant. It is always
    /// built from its first shape, never from the last one, so that a frame
    /// does not depend on which others were made before it.
    fn pass(&mut self, key: u64, shape: Shape, id: u64) -> Arc<Shape> {
        let s = match self.first.get(&id).filter(|f| !shape.mesh.tri.is_empty() && f.mesh.is_built_like(&shape.mesh)) {
            Some(first) => first.moved(shape.mesh),
            None => shape,
        };
        let s = Arc::new(s.known_by(key));
        if self.opening && !s.mesh.tri.is_empty() {
            self.first.entry(id).or_insert_with(|| s.clone());
        }
        self.moving += s.mesh.tri.len();
        self.passing[0].insert(key, s.clone());
        s
    }

    /// Cache a shape without triangle-mesh displacement (used for grown fur
    /// coats, which reuse their BVH across frames whenever the host stays still).
    pub(crate) fn store(&mut self, key: u64, shape: Shape, timed: bool, id: u64) -> Arc<Shape> {
        if timed { self.pass(key, shape, id) } else { self.keep(key, shape) }
    }
}

/// One mesh of all `parts`. Their `slots` tell under which number the materials
/// of each go in it. If one is only good for a single look, so are all.
fn joined(parts: &[Piece], slots: &[Vec<u8>]) -> Shape {
    let all = |of: fn(&Mesh) -> usize| parts.iter().map(|p| of(&p.shape.mesh)).sum();
    let mut mesh = Mesh::with_room(all(|m| m.p.len()), all(|m| m.tri.len()));
    for (p, slots) in parts.iter().zip(slots) {
        let mut m = p.shape.mesh.clone();
        m.transform(&p.xf);
        m.slot = (0..m.tri.len()).map(|t| slots[(m.slot_of(t) as usize).min(slots.len() - 1)]).collect();
        mesh.append(&m);
    }
    Shape::new(mesh).roughly(parts.iter().any(|p| p.shape.is_rough()))
}

/// The same as a shape that there will be no second one of.
pub(crate) fn alone(parts: &[Piece], slots: &[Vec<u8>]) -> Arc<Shape> {
    Arc::new(joined(parts, slots))
}

impl Builder<'_> {
    /// What `make` reads from the clock is what it shows now.
    pub(crate) fn at_once<T>(&mut self, make: impl FnOnce(&mut Self) -> T) -> T {
        let outer = std::mem::replace(&mut self.env.momentary, true);
        let made = make(self);
        self.env.momentary = outer;
        made
    }

    /// Compile an expression over `p`; a list gives one output per component.
    pub(crate) fn field(&mut self, e: &Expr, at: Span, want: RangeInclusive<usize>) -> Result<Program> {
        self.in_graph(e, at, want, |_, v| v)
    }

    /// Compile a deformation `p -> p'`: the new place, then its derivatives
    /// along x, y and z.
    pub(crate) fn bend(&mut self, e: &Expr, at: Span) -> Result<Program> {
        self.in_graph(e, at, 3..=3, with_slopes)
    }

    /// The functions that a body is given by: one list, or none, for each
    /// parameter that takes some.
    pub(crate) fn functions(&mut self, lists: &[Option<&(Expr, Span)>]) -> Result<Functions> {
        let mut g = Graph::sharp();
        let mut all = vec![];
        for list in lists {
            let Some((e, at)) = list else {
                all.push(vec![]);
                continue;
            };
            all.push(self.nodes(e, *at, &mut g, 1..=usize::MAX)?);
            compiled(&g, &all.concat()).or_else(|e| err(*at, e))?;
        }
        Ok(Functions::new(g, all))
    }

    fn in_graph(
        &mut self,
        e: &Expr,
        at: Span,
        want: RangeInclusive<usize>,
        outputs: impl FnOnce(&mut Graph, Vec<N>) -> Vec<N>,
    ) -> Result<Program> {
        let mut g = Graph::new();
        let nodes = self.nodes(e, at, &mut g, want)?;
        let nodes = outputs(&mut g, nodes);
        compiled(&g, &nodes).or_else(|e| err(at, e))
    }

    /// An expression over `p` as nodes of a graph, one for each of its components.
    fn nodes(&mut self, e: &Expr, at: Span, g: &mut Graph, want: RangeInclusive<usize>) -> Result<Vec<N>> {
        let outer = self.env.graph.replace(std::mem::take(g));
        let v = self.env.value(e, at);
        *g = std::mem::replace(&mut self.env.graph, outer).expect("set above");
        let parts = v?.parts();
        if !want.contains(&parts.len()) {
            return err(at, match want.end() {
                1 => "expected a single number that depends on p".to_string(),
                n => format!("expected {} to {n} numbers that depend on p", want.start()),
            });
        }
        let node = |s| match s {
            S::N(n) => n,
            S::K(k) => g.k(k),
        };
        Ok(parts.into_iter().map(node).collect())
    }

    /// Make sure of room for so many triangles more, or say what to do
    /// `otherwise`. What earlier shots have left behind goes first.
    pub(crate) fn room(&mut self, more: usize, otherwise: &str) -> std::result::Result<(), String> {
        if !self.cache.shapes.holds(more) {
            self.cache.forget_unused();
            self.cache.shapes.let_go();
        }
        if self.cache.shapes.holds(more) {
            return Ok(());
        }
        self.refused += 1;
        Err(format!("with this the shot comes to more than {} triangles: {otherwise}", limits::TRIANGLES))
    }

    /// The same for the beds of a field, which lie there until the shot is over.
    pub(crate) fn room_to_sow(&mut self, triangles: usize) -> std::result::Result<(), String> {
        self.room(triangles, "sow less, or what is coarser")?;
        self.cache.shapes.sown += triangles;
        Ok(())
    }

    /// Shape for `key`, generated on first use. Materials that bend it or have
    /// real relief move the mesh, so they are part of the key. The first one
    /// has the say about how it is bent: parts of one body stay together.
    /// `make` also tells whether it is coarser than in a film.
    pub(crate) fn shape_key(&self, key: u64) -> u64 {
        if self.cache.proof { hash::combine64(key, 0x7072_6f6f) } else { key }
    }

    pub(crate) fn shape(
        &mut self,
        key: u64,
        mats: &[Mat],
        make: impl FnOnce() -> std::result::Result<(Mesh, bool), String>,
    ) -> std::result::Result<Arc<Shape>, String> {
        let reliefs = || mats.iter().filter_map(|m| m.displace.as_ref());
        let bend = mats.first().and_then(|m| m.warp.as_ref());
        let key = self.shape_key(bend.into_iter().chain(reliefs()).fold(key, |k, d| hash::combine64(k, d.key())));
        if let Some(s) = self.cache.shapes.get(key) {
            return Ok(s);
        }
        let leeway = self.cache.grain.leeway;
        let rough = self.cache.grain.key(key);
        if let Some(s) = self.cache.shapes.get(rough) {
            self.cache.grain.coarse = true;
            return Ok(s);
        }
        let (mut mesh, mut coarse) = make()?;
        if mesh.is_full() {
            return Err(format!("it comes to more than {} triangles: make fewer of it, or make it coarser", Mesh::MOST));
        }
        let more = mesh.tri.len() * if self.env.timed { STAGES } else { 1 };
        self.room(more, FEWER)?;
        if let Some(b) = bend {
            mesh.fold(leeway, |s| bent(b, s));
        }
        if reliefs().next().is_some() && !self.cache.proof {
            mesh.displace(leeway, |s| relief(mats, s));
        }
        if !mesh.mend(sizes::MOST) {
            return Err("nothing of it is within 100 km: its formula comes to no number, or to one far too large".into());
        }
        coarse |= leeway > 0.0 && (bend.is_some() || reliefs().next().is_some());
        self.cache.grain.coarse |= coarse;
        let key = if coarse { rough } else { key };
        let shape = Shape::new(mesh).roughly(leeway > 0.0);
        let (shapes, id) = (&mut self.cache.shapes, self.env.seed);
        Ok(if self.env.timed { shapes.pass(key, shape, id) } else { shapes.keep(key, shape) })
    }
}

/// A place and then its derivatives along x, y and z.
pub(crate) fn with_slopes(g: &mut Graph, place: Vec<N>) -> Vec<N> {
    let turn: Vec<N> = (0..3).flat_map(|axis| place.iter().map(move |&c| (c, axis))).map(|(c, a)| g.deriv(c, a)).collect();
    [place, turn].concat()
}

/// `outputs` as a program, unless that takes too long to be run at every point.
pub(crate) fn compiled(g: &Graph, outputs: &[N]) -> std::result::Result<Program, String> {
    if g.is_full() {
        return Err("this formula is too long: name parts of it and leave some out".into());
    }
    let p = g.compile(outputs);
    match p.cost() > limits::FORMULA {
        true => Err(format!("this takes as long as {:.0} noises at every point, and {:.0} are the most: fewer of them, or fewer octaves", p.cost() / limits::NOISE, limits::FORMULA / limits::NOISE)),
        false => Ok(p),
    }
}

/// Bend a mesh by a program from `Builder::bend`, to within `leeway`.
pub fn warp(mesh: &mut Mesh, bend: &Program, leeway: f32) {
    mesh.warp(leeway, |s| bent(bend, s));
}

fn bent(bend: &Program, s: &Sites) -> Vec<[V3; 4]> {
    let v = bend.eval(s.p.len(), |i, k| at_site(i, s, k));
    let vec = |k: usize, first: usize| v3(v[first][k], v[first + 1][k], v[first + 2][k]);
    (0..s.p.len()).map(|k| [0, 3, 6, 9].map(|first| vec(k, first))).collect()
}

/// Height of the relief at each site; every material moves its own faces.
fn relief(mats: &[Mat], s: &Sites) -> Vec<f32> {
    let mut out = vec![0.0; s.p.len()];
    for (slot, m) in mats.iter().enumerate() {
        let Some(d) = &m.displace else { continue };
        let own: Vec<usize> = (0..out.len()).filter(|&i| (s.slot[i] as usize).min(mats.len() - 1) == slot).collect();
        let h = d.eval(own.len(), |i, k| at_site(i, s, own[k]));
        own.iter().zip(&h[0]).for_each(|(&i, &h)| out[i] = h);
    }
    out
}

fn at_site(i: Input, s: &Sites, k: usize) -> f32 {
    let n: V3 = s.n[k];
    match i {
        Input::Nx => n.x,
        Input::Ny => n.y,
        Input::Nz => n.z,
        Input::U => s.uv[k][0],
        Input::V => s.uv[k][1],
        i => at_point(i, s.p[k], 0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{Library, Names};
    use crate::parse::parse;
    use crate::{Cache, Film};
    use std::collections::HashSet;

    #[test]
    fn what_earlier_shots_left_behind_makes_room() {
        let film = Film::compile("void\nball 2\nshot 1s\n  row 3 ball 3\nshot 1s\n  box 4").unwrap();
        let mut cache = film.stage(0, Cache::default()).unwrap().cache;
        let (before, there) = (cache.shapes.held, cache.shapes.kept.len());
        // As if it had been as much as there can be.
        cache.shapes.held = limits::TRIANGLES;
        let shapes = film.stage(1, cache).unwrap().cache.shapes;
        assert_eq!(shapes.kept.len(), there, "the box in place of the larger ball");
        assert!(shapes.held < before && shapes.held == shapes.kept.values().map(|s| s.mesh.tri.len()).sum());
    }

    #[test]
    fn equal_things_have_one_shape_between_them() {
        let two = "void\ndef two c=red lean=0\n  ball 1 c\n  box 1 blue tilt lean\n";
        let made = |lines: &str| {
            let film = Film::compile(&format!("{two}{lines}")).unwrap();
            let mut stage = film.stage(0, Cache::default()).unwrap();
            let items = stage.scene(0).unwrap().items;
            let shapes: HashSet<_> = items.iter().map(|i| Arc::as_ptr(&i.shape)).collect();
            (items.len(), shapes.len(), stage.cache.shapes)
        };
        let (things, shapes, all) = made("for i 9\n  two at 3*i,0");
        assert_eq!((things, shapes, all.kept.len()), (9, 1, 3), "a ball, a box, and both as one");
        assert_eq!(all.held, all.kept.values().map(|s| s.mesh.tri.len()).sum());
        // In another colour it is the same shape, and with a part that leans it is not.
        assert_eq!(made("two\ntwo c green at 3,0\ntwo c navy at 6,0").1, 1);
        assert_eq!(made("two\ntwo lean 5 at 3,0\ntwo at 6,0").1, 2);
    }

    #[test]
    fn a_loop_ends_where_there_is_no_more_room() {
        let film = Film::compile("void\nball 1\nshot 1s").unwrap();
        let mut cache = film.stage(0, Cache::default()).unwrap().cache;
        let (lib, one) = (Library::default(), cache.shapes.held);
        let mut b = Builder::new(&lib, &mut cache);
        b.room_to_sow(limits::TRIANGLES - 4 * one).unwrap();
        let loops = parse("for i 9\n  for j 1000\n    ball 1+i+.001*j\nball 5", 0).unwrap();
        let made = b.block(&loops, None, &mut Names::new());
        assert_eq!((b.refused, b.errors.len()), (2, 2), "one for the loops and one for the last ball");
        assert!((2..=4).contains(&made.pieces.len()), "{}", made.pieces.len());
    }

    #[test]
    fn fields_and_what_moves_take_room_too() {
        let film = Film::compile("ball 3+t\nshot 1s").unwrap();
        let mut cache = film.stage(0, Cache::default()).unwrap().cache;
        let ball = cache.shapes.moving;
        assert!(ball > 1_000, "{ball}");
        let lib = Library::default();
        let mut b = Builder::new(&lib, &mut cache);
        assert!(b.room_to_sow(limits::TRIANGLES - 3 * ball).is_ok());
        assert!(b.room(1, "less").unwrap_err().ends_with("comes to more than 16000000 triangles: less"));
        b.cache.new_shot();
        assert!(b.room(1, "less").is_ok());
    }
}
