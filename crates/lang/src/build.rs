//! Statements to placed objects.
//!
//! A frame is a pure function of the clock: the whole shot is re-evaluated
//! for each instant. That stays cheap because definitions are memoised by
//! their arguments, shapes and materials by their content, and statements
//! that never read the clock are evaluated once per shot.

use crate::arrange::ARRANGE;
use crate::sims::{Bakes, Busy, ACTS, HANG};
use crate::args::{Got, Said, Want};
use crate::ast::*;
use crate::bodies::unites;
use crate::cover;
use crate::error::{err, Error, Result};
use crate::eval::{named_color, Env, Held, Sides, Var, Voice, MIXED};
use crate::forms::HULL;
use crate::grain::Grain;
use crate::fur::FUR;
use crate::group::{Group, Piece, Solid};
use crate::lamps;
use crate::lexicon::{is_inner, Kind};
use crate::limits;
use crate::material::{Mat, MatRef, Worn};
use crate::instead;
use crate::meant::no_thing;
pub use crate::names::{Named, Names};
use crate::place::{Place, RELATIONS};
use crate::prims::{self, Prim, D};
use crate::shape::{self, Shapes, FEWER};
use crate::shelf::Shelf;
use crate::sizes::{self, told, Measure};
use crate::skin::{Skin, PLAIN};
use crate::sound::{silences, SOUND};
use crate::value::Val;
use crate::vista::{self, Crop, Flock, Swell, VISTA};
use em_base::{hash, v3, Aabb, Xf, V3};
use em_geo::Shape;
use em_scene::Slot;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// The file that a film is written in; others are those of the library.
pub(crate) const OWN: u16 = 0;

/// Definitions available to a film: the standard library plus its own.
pub struct Library {
    pub defs: Shelf,
    pub mats: Shelf,
    pub mods: Shelf,
    /// Names inside definitions that the film looks at from outside, as in
    /// `on watch.balance`.
    pub sought: HashSet<String>,
    pub looks: Shelf,
    /// Places to be in: definitions written `set`.
    pub sets: Shelf,
    /// What `light` can set up besides objects that shine.
    pub fixtures: Shelf,
}

impl Default for Library {
    fn default() -> Library {
        let [defs, mats, mods, looks, sets, fixtures] = Shelf::of([Kind::Thing, Kind::Material, Kind::Treatment, Kind::Look, Kind::Place, Kind::Light]);
        Library { defs, mats, mods, sought: HashSet::new(), looks, sets, fixtures }
    }
}

/// Sets what stands on an object apart from the object.
const ON_TOP: u64 = 0x746f70;

/// Results that outlive a frame, keyed by what produced them.
#[derive(Default)]
pub struct Cache {
    /// Round things get fewer sides, as is enough for a sketch.
    pub coarse: bool,
    /// Only surveying the shot in words, so scenery and shading details need not be full.
    pub check: bool,
    /// Only finding mistakes in the film, so heavy shapes and covers need not be laid out in full.
    pub(crate) proof: bool,
    pub shapes: Shapes,
    /// Stems that were bent in a bunch.
    pub bent: HashMap<u64, Arc<Shape>>,
    pub mats: HashMap<u64, Held<Mat>>,
    /// Finished calls of definitions that do not depend on the clock, and what
    /// their materials say.
    defs: HashMap<u64, Held<(Rc<Group>, Rc<Worn>)>>,
    /// Finished top-level statements that do not depend on the clock.
    fixed: HashMap<u64, (Rc<Group>, Rc<Names>)>,
    /// Automatically chosen spots, by statement.
    pub spots: HashMap<u64, (f32, f32)>,
    /// The side that `beside` was found to mean, by statement.
    pub sides: HashMap<u64, &'static str>,
    pub bakes: Bakes,
    /// What grows where, by `sow` statement.
    pub crops: HashMap<u64, Rc<Crop>>,
    /// What is in the air, by `fall` statement.
    pub flocks: HashMap<u64, Rc<Flock>>,
    /// Open water, by `sea` statement.
    pub seas: HashMap<u64, Rc<Swell>>,
    /// Cover placements of the current and previous instant, reused when base and `where` match.
    pub(crate) covers: [HashMap<u64, Arc<[Option<Xf>]>>; 2],
    pub grain: Grain,
}

impl Cache {
    /// Forget layout, keep shapes, materials and simulations: for a new shot.
    pub fn new_shot(&mut self) {
        self.shapes.new_shot();
        self.fixed.clear();
        self.spots.clear();
        self.sides.clear();
        self.crops.clear();
        self.seas.clear();
        self.flocks.clear();
        self.covers.iter_mut().for_each(HashMap::clear);
    }

    /// Advance per-instant passing caches to time `t`.
    pub(crate) fn new_instant(&mut self, t: f32) {
        self.shapes.new_instant(t);
        self.covers.swap(0, 1);
        self.covers[0].clear();
    }

    /// Let go of whatever holds shapes only because it may be asked for again.
    pub(crate) fn forget_unused(&mut self) {
        self.defs.clear();
        self.bent.clear();
        self.covers.iter_mut().for_each(HashMap::clear);
    }
}

/// Parameter by which a definition says how many different copies there are.
pub(crate) const KINDS: &str = "kinds";

/// Word in `Names` for the previous object, whatever it is.
pub(crate) const LAST: &str = "\u{1}last";
/// Entry of `Names` for the land that everything stands on.
pub(crate) const GROUND: &str = "\u{1}ground";
/// The same for the largest table, chest or counter of a film.
pub(crate) const TABLE: &str = "\u{1}table";

/// Arguments of a definition matched to its parameters.
pub(crate) struct Bound {
    vals: HashMap<String, Val>,
    /// The materials inside of it.
    skin: Skin,
    /// The parameter that what is said of the whole is said of.
    part: Option<String>,
    /// Remarks about its materials, which have to come true.
    pub said: Vec<Said>,
    pub place: Place,
    /// An argument depends on the clock.
    timed: bool,
}

impl Bound {
    /// What tells this object from others. `around` is what things without a
    /// material are made of where it stands.
    fn id(&self, def: &Def, seed: u64, around: &Skin) -> u64 {
        let mut key = hash::combine64(hash::bytes64(def.name.as_bytes()), seed);
        let mut given: Vec<_> = self.vals.iter().map(|(n, v)| (n, v.key())).collect();
        given.extend(self.skin.parts().map(|(n, m)| (n, m.key())));
        given.sort();
        for (n, k) in given {
            key = hash::combine64(hash::combine64(key, hash::bytes64(n.as_bytes())), k);
        }
        // One of the parts is in there already.
        hash::combine64(key, if self.part.is_some() { around.main().key() } else { self.skin.main().key() })
    }
}

/// What was made inside a definition.
pub(crate) struct Within<T> {
    pub made: T,
    /// It depends on the clock.
    pub timed: bool,
    /// What its surfaces say.
    pub worn: Worn,
}

/// A finished object statement.
pub(crate) struct Made {
    pub own: Rc<Solid>,
    /// The object with everything standing on it.
    pub all: Group,
    pub inner: Names,
}

pub struct Builder<'a> {
    pub lib: &'a Library,
    pub env: Env,
    pub cache: &'a mut Cache,
    pub errors: Vec<Error>,
    /// Statements about the picture rather than its contents, for the caller.
    pub deferred: Vec<(Cmd, Span)>,
    pub(crate) skin: Skin,
    /// What the surfaces say that have been made in the definition at hand.
    pub(crate) worn: Worn,
    /// Definitions and objects currently being built, one inside the other.
    pub(crate) depth: u32,
    /// Depth of the statements that describe a whole place, the film's or a
    /// set's: only there can words such as `sun` stand.
    level: u32,
    /// Building scenery, which nobody handles: it shows no traces of use.
    pub(crate) scenery: bool,
    /// The film shows light on its way, and so lamps that are out.
    pub(crate) flies: bool,
    /// Room taken by what the film has placed so far.
    pub(crate) standing: Vec<Aabb>,
    /// How many things have been laid out, those inside of others too, and how
    /// many times loops have gone round.
    pub(crate) things: usize,
    pub(crate) rounds: usize,
    /// How many shapes there was no room for.
    pub(crate) refused: usize,
    pub(crate) busy: Busy,
    /// The line of the author for whose sake the library is at work, and what
    /// that makes.
    pub(crate) author: Option<(Rc<str>, Span)>,
    /// The size of the body that the things in the block at hand become a part of, or 0.
    pub(crate) whole: f32,
}

/// Heads that describe the picture: collected, then handled by `film`.
pub const STAGE: &[&str] = &["camera", "look", "sky", "sun", "moon", "haze", "wind", "light", "title"];

/// Heads that describe the film itself.
const REEL: &[&str] = &["film", "shot", "fade", "flight", "must"];

/// Is this a word of the language itself, which nobody can give a meaning of
/// their own? A statement that begins with it would not find that.
pub(crate) fn is_taken(head: &str) -> bool {
    let commands = [REEL, STAGE, SOUND, ARRANGE, ACTS, VISTA, &[GROUP, HANG, FUR]];
    commands.iter().any(|c| c.contains(&head)) || prims::find(head).is_some() || lamps::find(head).is_some()
}

/// Statements that are no thing of the library: what an author can begin a line with
/// besides those.
pub(crate) fn spoken() -> Vec<&'static str> {
    [ACTS, VISTA, &STAGE[2..], SOUND, ARRANGE, &[GROUP, HANG, FUR]].concat()
}

/// Heads a block whose objects are placed by their own coordinates and then
/// move as one.
pub(crate) const GROUP: &str = "group";

/// Setting every primitive takes: where each point goes, over `p`.
const WARP: &str = "warp";

/// Fusing stops at this many triangles, so big shared shapes stay shared.
const FUSE_LIMIT: usize = 300_000;

impl<'a> Builder<'a> {
    pub fn new(lib: &'a Library, cache: &'a mut Cache) -> Builder<'a> {
        let (env, skin) = (Env::default(), Skin::default());
        Builder { lib, env, cache, errors: vec![], deferred: vec![], skin, worn: Worn::default(), depth: 0, level: 0, scenery: false, flies: false, standing: vec![], things: 0, rounds: 0, refused: 0, busy: Busy::default(), author: None, whole: 0.0 }
    }

    pub(crate) fn is_object(&self, w: &str) -> bool {
        self.lib.defs.contains_key(w) || prims::find(w).is_some() || lamps::find(w).is_some() || ARRANGE.contains(&w) || ACTS.contains(&w) || VISTA.contains(&w) || w == HANG || w == FUR
    }

    /// Has the definition of this object a parameter of that name?
    pub(crate) fn asks(&self, head: &str, parameter: &str) -> bool {
        self.lib.defs.get(head).is_some_and(|d| d.params.iter().any(|p| p.name == parameter))
    }

    pub(crate) fn is_set(&self, w: &str) -> bool {
        self.lib.sets.contains_key(w)
    }

    /// Do something for the sake of the errors it may show.
    pub(crate) fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) {
        if let Err(e) = f(self) {
            self.errors.push(e);
        }
    }

    /// Make something by definitions of the library for a line of the author,
    /// at `at`, who has never seen those: what goes wrong in them is told of
    /// that line.
    pub(crate) fn on_behalf<T>(&mut self, name: &str, at: Span, make: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if at.file != OWN {
            return make(self);
        }
        let first = self.errors.len();
        let outer = self.author.replace((name.into(), at));
        let made = make(self);
        self.author = outer;
        let told = |e: Error| match e.span.file {
            OWN => e,
            _ => Error::new(at, format!("{name} cannot be made like this: {} (at {}:{} in the library)", e.msg, e.span.line, e.span.col)),
        };
        // One fault is enough: others follow from it.
        let inside = self.errors.split_off(first);
        for e in inside.into_iter().map(told) {
            if !self.errors.iter().any(|o| o.span == at || *o == e) {
                self.errors.push(e);
            }
        }
        made.map_err(told)
    }

    /// Where the author asks for what is made at `at`.
    pub(crate) fn line(&self, at: Span) -> Span {
        self.author.as_ref().filter(|_| at.file != OWN).map_or(at, |a| a.1)
    }

    /// Run a block. Objects land on `support` when given, else on the ground;
    /// their names become visible to later statements through `names`.
    pub fn block(&mut self, stmts: &[Stmt], support: Option<&Rc<Solid>>, names: &mut Names) -> Group {
        let mut out = Group::default();
        // Chance goes by what a line makes and how many of these there were
        // before, so other lines may come and go.
        let mut made: Vec<(&str, u64)> = vec![];
        for s in stmts {
            let word = s.word();
            let k = made.iter().position(|m| m.0 == word).unwrap_or(made.len());
            if k == made.len() {
                made.push((word, 0));
            }
            made[k].1 += 1;
            let outer = (self.env.seed, self.env.draws);
            self.env.seed = hash::combine64(hash::combine64(self.env.seed, hash::bytes64(word.as_bytes())), made[k].1);
            self.env.draws = 0;
            if let Err(e) = self.statement(s, support, names, &mut out) {
                if !self.errors.contains(&e) {
                    self.errors.push(e);
                }
            }
            (self.env.seed, self.env.draws) = outer;
        }
        out
    }

    fn statement(&mut self, s: &Stmt, support: Option<&Rc<Solid>>, names: &mut Names, out: &mut Group) -> Result<()> {
        let id = self.env.seed;
        match &s.kind {
            StmtKind::Let(n, e) => {
                if let Expr::Name(w) = e {
                    if self.env.get(w).is_none() && self.is_object(w) {
                        let cmd = Cmd { head: w.clone(), args: vec![], body: vec![], bind: Some(n.clone()) };
                        return self.object(&cmd, s.span, support, names, out);
                    }
                }
                match self.env.tracked(|env| env.value(e, s.span)) {
                    Ok((v, timed)) => self.env.set(n, v, timed),
                    Err(e) => {
                        // For what comes after it there is one all the same:
                        // a mistake is told once.
                        self.env.set(n, Val::k(1.0), false);
                        return Err(e);
                    }
                }
            }
            StmtKind::Cmd(c) if self.depth == self.level && (STAGE.contains(&c.head.as_str()) || self.is_set(&c.head)) => {
                self.deferred.push((c.clone(), s.span));
                // Things indented under a place are simply in it.
                let g = self.block(&c.body, support, names);
                out.append(&g, id);
            }
            StmtKind::Cmd(c) if silences(c) => self.deferred.push((c.clone(), s.span)),
            StmtKind::Cmd(c) if SOUND.contains(&c.head.as_str()) => {
                out.sounds.extend(self.cues(c, s.span, id)?);
            }
            StmtKind::Cmd(c) => self.object(c, s.span, support, names, out)?,
            StmtKind::Def(d) | StmtKind::Mat(d) | StmtKind::Mod(d) => {
                return err(s.span, format!("define {} at the top level, not inside a block", d.name));
            }
            StmtKind::For(var, e, body) => {
                if self.depth == 0 {
                    if let Some((g, added)) = self.cache.fixed.get(&id) {
                        out.append_raw(g);
                        names.extend(added);
                        return Ok(());
                    }
                }
                let (n, timed) = self.env.tracked(|env| env.value(e, s.span))?;
                self.worn.open |= timed;
                let n = match n.num() {
                    Some(n) if (0.0..=limits::THINGS as f32).contains(&n) => n as u64,
                    Some(n) => return err(s.span, format!("for {var} {}: it goes from 0 to {} times", told(n), limits::THINGS)),
                    None => return err(s.span, format!("for {var} N: N is how many times, not {}", n.what())),
                };
                if let [Stmt { kind: StmtKind::Cmd(c), span }] = &body[..] {
                    if self.fast_for(id, var, n, timed, c, *span, support, names, out)? {
                        return Ok(());
                    }
                }
                let refused = self.refused;
                for i in 0..n {
                    // Where one round found no room, those after it find none.
                    if self.is_full() || self.refused > refused {
                        break;
                    }
                    self.rounds += 1;
                    if self.rounds > limits::ROUNDS {
                        return err(s.span, format!("this goes round and round: loops do so {} times in one shot at most", limits::ROUNDS));
                    }
                    self.env.seed = hash::combine64(id, i + 1);
                    self.env.push();
                    self.env.set(var, Val::k(i as f32), false);
                    let g = self.block(body, support, names);
                    self.env.pop();
                    out.append(&g, self.env.seed);
                }
            }
            StmtKind::If(c, yes, no) => {
                let (v, timed) = self.env.tracked(|env| env.value(c, s.span))?;
                self.worn.open |= timed;
                let Some(v) = v.num() else { return err(s.span, format!("if asks about a number, as in if a>b, not about {}", v.what())) };
                let g = self.block(if v > 0.0 { yes } else { no }, support, names);
                out.append(&g, id);
            }
        }
        Ok(())
    }

    /// Has the shot got more than it can hold? What went past that has said
    /// so, and all that is left is let go.
    fn is_full(&self) -> bool {
        self.things > limits::THINGS || self.rounds > limits::ROUNDS
    }

    fn object(&mut self, c: &Cmd, at: Span, support: Option<&Rc<Solid>>, names: &mut Names, out: &mut Group) -> Result<()> {
        if self.is_full() {
            return Ok(());
        }
        if self.depth > 24 {
            return err(at, format!("{} is nested too deeply (does it contain itself?)", c.head));
        }
        let id = self.env.seed;
        if self.depth == 0 {
            if let Some((g, added)) = self.cache.fixed.get(&id) {
                out.append(g, id);
                names.extend(added);
                return Ok(());
            }
        }
        let whole = self.depth == self.level;
        if whole {
            self.cache.grain.begin(id);
        }
        self.depth += 1;
        let before = std::mem::replace(&mut self.env.timed, false);
        let made = self.placed(c, at, support, names).and_then(|m| self.fits(m, at, names));
        let timed = std::mem::replace(&mut self.env.timed, before);
        self.env.timed |= timed;
        self.depth -= 1;
        let mut words = vec![c.head.as_str()];
        words.extend(c.bind.as_deref());
        let made = match made {
            Ok(m) => m,
            Err(e) => {
                // What is said about it later is no further mistake.
                names.enter(&words, Named::missing(c.bind.as_ref().unwrap_or(&c.head)));
                return Err(e);
            }
        };
        if whole {
            self.cache.grain.done(id, &made.all);
        }
        if !made.all.set {
            words.push(LAST);
        }
        if self.depth == 0 && self.lib.defs.contains_key(&c.head) && made.own.is_table() {
            // Of several it is the largest, or the first of its size.
            if names.get(TABLE).is_none_or(|t| 1.25 * t.solid.area() < made.own.area()) {
                words.push(TABLE);
            }
        }
        let bare = made.own.group.pieces.len() == made.all.pieces.len();
        let named = Named {
            name: self.called(c).into(),
            kind: self.item(c).unwrap_or(&c.head).into(),
            whole: if bare { made.own.clone() } else { Solid::new(made.all.clone()) },
            solid: made.own,
            timed,
            blends: c.head == GROUP || c.head == "cover" || c.head == FUR,
        };
        for w in words.iter().filter(|w| self.depth > 0 && self.lib.sought.contains(**w)) {
            out.parts.push(((*w).into(), named.whole.outline().to_vec()));
        }
        let mut added = made.inner;
        added.forget(LAST);
        if self.depth == 0 && named.solid.group.ground(0.0, 0.0).is_some() {
            // Things stand on whichever is higher of all land and water.
            let mut all = names.get(GROUND).map_or(Group { set: true, ..Group::default() }, |g| g.solid.group.clone());
            all.vistas.extend(named.solid.group.vistas.iter().cloned());
            let solid = Solid::new(all);
            added.enter(&[GROUND], Named { solid: solid.clone(), whole: solid, ..named.clone() });
        }
        added.enter(&words, named);
        names.extend(&added);
        out.append(&made.all, id);
        if self.depth == 0 && !timed {
            self.cache.fixed.insert(id, (Rc::new(made.all), Rc::new(added)));
        }
        Ok(())
    }

    /// `made` by the statement `at`, unless a shot has no room for it beside
    /// what is there already.
    fn fits(&mut self, made: Made, at: Span, names: &Names) -> Result<Made> {
        let before = names.get(GROUND).map_or(&[][..], |g| &g.solid.group.vistas);
        if let Some(why) = vista::crowd(before, &made.all.vistas).filter(|_| self.is_authors()) {
            return err(at, why);
        }
        let busy = self.busy.with(&made.all.sims).fitting(at)?;
        if self.depth == 1 {
            self.busy = busy;
        }
        Ok(made)
    }

    /// What to call an object when speaking to the author: its name, else
    /// its kind, `row of lantern` for several.
    fn called(&self, c: &Cmd) -> String {
        match (&c.bind, self.item(c)) {
            (Some(b), _) => b.clone(),
            (None, Some(n)) => format!("{} of {n}", c.head),
            _ => c.head.clone(),
        }
    }

    /// What a statement repeats, drops, pours or drapes: named in its line, or
    /// the only thing below it.
    fn item<'c>(&self, c: &'c Cmd) -> Option<&'c str> {
        let head = c.head.as_str();
        let thing = head == "drop" || ARRANGE.contains(&head);
        let stuff = matches!(head, "pour" | "drape");
        let is_stuff = |a: &Arg| matches!(&a.e, Expr::Name(n) if stuff && self.lib.mats.contains_key(n));
        let which = if thing { self.repeated(c) } else { c.args.iter().position(is_stuff) };
        let named = which.and_then(|i| if let Expr::Name(n) = &c.args[i].e { Some(n.as_str()) } else { None });
        named.or(match &c.body[..] {
            [Stmt { kind: StmtKind::Cmd(one), .. }] if thing => Some(&one.head),
            _ => None,
        })
    }

    /// Build an object, what stands on it, and move both into position.
    pub(crate) fn placed(&mut self, c: &Cmd, at: Span, support: Option<&Rc<Solid>>, names: &Names) -> Result<Made> {
        self.things += 1;
        if self.things > limits::THINGS {
            return err(at, format!("no more fits: one shot holds {} things, the parts of things among them", limits::THINGS));
        }
        let mut inner = Names::new();
        if ACTS.contains(&c.head.as_str()) {
            let all = self.act(c, at, support, names)?;
            return Ok(Made { own: Solid::new(all.clone()), all, inner });
        }
        let arranged = ARRANGE.contains(&c.head.as_str());
        let (mut own, mut place) = if c.head == GROUP {
            let got = self.arguments(GROUP, &[], false, &c.args, names)?;
            let all = self.dressed(GROUP, &got, |b| Ok(b.block(&c.body, None, &mut inner)))?;
            (all, got.place)
        } else if arranged {
            let (mut group, place) = self.arrangement(c, at, support, names)?;
            let Some(place) = place else {
                // The copies already lie where they belong.
                let (on_top, base) = self.on_top(c, &mut group, &mut inner);
                let mut all = group.clone();
                all.append(&on_top, ON_TOP);
                let own = Solid::new(group);
                if let Some(base) = base {
                    own.carry(&base, &Xf::ID);
                }
                return Ok(Made { own, all, inner });
            };
            (group, place)
        } else if VISTA.contains(&c.head.as_str()) {
            self.vista(c, at, names)?
        } else if c.head == HANG {
            self.hung(c, at, names)?
        } else if c.head == FUR {
            return self.furry(c, at, support, names);
        } else if c.head == HULL && !c.body.is_empty() {
            self.hulled(c, at, names)?
        } else if unites(c) {
            self.united(c, at, names)?
        } else {
            let (g, p) = self.make(&c.head, &c.args, at, names)?;
            ((*g).clone(), p)
        };
        let apply = |b: &mut Self, own: &mut Group, place: &Place| -> Result<()> {
            b.work(own, place, at)?;
            if let Some((mat, level)) = &place.with {
                b.fill(own, mat, *level, at)?;
            }
            Ok(())
        };
        if let Err(e) = apply(self, &mut own, &place) {
            if !self.cache.proof || matches!(c.head.as_str(), GROUP | HANG) || arranged || VISTA.contains(&c.head.as_str()) {
                return Err(e);
            }
            self.cache.proof = false;
            let retry = if c.head == HULL && !c.body.is_empty() {
                self.hulled(c, at, names)
            } else if unites(c) {
                self.united(c, at, names)
            } else {
                self.make(&c.head, &c.args, at, names).map(|(g, p)| ((*g).clone(), p))
            }
            .and_then(|(mut g, p)| apply(self, &mut g, &p).map(|()| (g, p)));
            self.cache.proof = true;
            (own, place) = retry?;
        }
        // Size first: what stands on the object keeps its own size.
        let bounds = own.bounds();
        // Its body is below the point that holds it. What is only drawn around
        // that point stands like anything else.
        place.hangs = bounds.center().y < -0.2 * bounds.size().y;
        if self.env.voice == Voice::Film && self.lib.defs.get(&c.head).is_some_and(|d| d.span.file != OWN) {
            place.put_down(&own, self.env.seed as u32);
        }
        let pose = place.pose(&bounds);
        let size = Xf::scale(em_base::v3(pose.x.len(), pose.y.len(), pose.z.len()));
        let lean = pose * size.inverse();
        if size != Xf::ID {
            own.transform(&size);
            inner.transform(&size);
        }
        let (mut on_top, base) = self.on_top(c, &mut own, &mut inner);
        own.transform(&lean);
        let posed = Solid::new(own);
        let stands = support.is_none() && !place.hangs && posed.group.vistas.is_empty();
        let table = if stands { self.table_under(posed.bounds.size(), &mut place, names) } else { None };
        let offset = self.settle(&posed, &place, support.or(table.as_ref()), names, at)?;
        if self.depth == 1 {
            self.standing.push(Aabb::new(posed.bounds.lo + offset, posed.bounds.hi + offset));
        }
        let shift = Xf::translate(offset);
        let mut own = posed.group.clone();
        own.transform(&shift);
        let all_xf = shift * lean;
        on_top.transform(&all_xf);
        inner.transform(&all_xf);
        let mut all = own.clone();
        all.append(&on_top, ON_TOP);
        if let Some(free) = place.free {
            // Whatever stands on a loose thing is part of it.
            (own, all) = (self.let_go(own, free, false, at), self.let_go(all, free, false, at));
        }
        let own = Solid::around(all_xf.o, own);
        if let Some(base) = base {
            own.carry(&base, &all_xf);
        }
        Ok(Made { own, all, inner })
    }

    /// What the block under `own` puts on it, and `own` as it knows of that.
    /// What is pressed into the surface leaves dents there.
    fn on_top(&mut self, c: &Cmd, own: &mut Group, inner: &mut Names) -> (Group, Option<Rc<Solid>>) {
        let alone = [GROUP, HULL, "sow"].contains(&c.head.as_str()) || unites(c) || ARRANGE.contains(&c.head.as_str()) && !self.heaped(c);
        if c.body.is_empty() || alone {
            return (Group::default(), None);
        }
        let base = Solid::new(own.clone());
        let words: Vec<&str> = [c.head.as_str()].into_iter().chain(c.bind.as_deref()).collect();
        inner.stand_on(&words, &Named { solid: base.clone(), whole: base.clone(), timed: self.env.timed, ..Named::missing(&self.called(c)) });
        let g = self.block(&c.body, Some(&base), inner);
        let dents = base.dents.take();
        if !dents.is_empty() {
            let grain = &mut self.cache.grain;
            grain.coarse |= grain.leeway > 0.0;
            own.pieces.iter_mut().for_each(|p| p.shape = cover::dented(&p.shape, &p.xf, &dents, grain.leeway));
        }
        (g, Some(base))
    }

    /// Repeat a bare primitive whose only changing argument is `at`, building the shape
    /// and material once and placing all copies directly. Returns `false` if the loop
    /// needs the general path.
    fn fast_for(
        &mut self,
        for_id: u64,
        var: &str,
        n: u64,
        count_timed: bool,
        c: &Cmd,
        span: Span,
        support: Option<&Rc<Solid>>,
        names: &mut Names,
        out: &mut Group,
    ) -> Result<bool> {
        if self.depth != 0
            || support.is_some()
            || n <= 4
            || self.cache.grain.is_active()
            || !c.body.is_empty()
            || c.bind.is_some()
            || prims::find(&c.head).is_none()
            || names.get(GROUND).is_some()
            || names.get(TABLE).is_some()
            || self.env.own("at").is_some()
            || self.rounds + n as usize > limits::ROUNDS
            || self.things + n as usize > limits::THINGS
        {
            return Ok(false);
        }
        let Some(at_idx) = translated_at_index(&c.args, var) else { return Ok(false) };
        let (at_word_span, at_arg) = (c.args[at_idx].span, &c.args[at_idx + 1]);
        if has_odd_length_unit(&at_arg.e) {
            return Ok(false);
        }
        let head_hash = hash::bytes64(c.head.as_bytes());
        let obj_seed = |i: u64| {
            let iter_seed = hash::combine64(for_id, i + 1);
            (iter_seed, hash::combine64(hash::combine64(iter_seed, head_hash), 1))
        };
        // Evaluate iteration 0 through the normal path so all argument validation,
        // material compilation and shape construction happen identically.
        let (iter0, seed0) = obj_seed(0);
        let errors_before = self.errors.len();
        let refused_before = self.refused;
        let standing_before = self.standing.len();
        let outer_seed = (self.env.seed, self.env.draws);
        self.env.seed = seed0;
        self.env.draws = 0;
        self.env.push();
        self.env.set(var, Val::k(0.0), false);
        self.depth += 1;
        let before_timed = std::mem::replace(&mut self.env.timed, false);
        let first = self.placed(c, span, None, names).and_then(|m| self.fits(m, span, names));
        let timed0 = std::mem::replace(&mut self.env.timed, before_timed);
        self.depth -= 1;
        let Ok(made0) = first else {
            self.env.pop();
            (self.env.seed, self.env.draws) = outer_seed;
            self.things -= 1;
            self.standing.truncate(standing_before);
            return Ok(false);
        };
        let simple = self.errors.len() == errors_before
            && self.refused == refused_before
            && made0.all.pieces.len() == 1
            && made0.own.group.pieces.len() == 1
            && made0.all.lights.is_empty()
            && made0.all.volumes.is_empty()
            && made0.all.sounds.is_empty()
            && made0.all.sims.is_empty()
            && made0.all.vistas.is_empty()
            && made0.all.parts.is_empty()
            && !made0.all.set
            && !made0.own.is_table();
        let off0 = self.eval_at(at_arg, at_word_span, var, 0.0, seed0).ok().map(|(o, _)| o);
        if !simple || off0.is_none_or(|o| (o - made0.own.origin).len() > 1e-6) {
            self.env.pop();
            (self.env.seed, self.env.draws) = outer_seed;
            self.things -= 1;
            self.standing.truncate(standing_before);
            return Ok(false);
        }
        let off0 = off0.unwrap();
        // Undo iteration 0's standing entry and shift the template back to the origin.
        self.standing.truncate(standing_before);
        let template = made0.own.translated(-off0, 0);
        let tpl_piece = template.group.pieces[0].clone();
        let tpl_bounds = template.bounds;
        let name_rc: Rc<str> = c.head.clone().into();
        let mut loop_timed = count_timed || timed0;
        let mut for_out = Group { pieces: Vec::with_capacity(n as usize), ..Group::default() };
        let mut named_items = Vec::with_capacity(n as usize);
        self.standing.reserve(n as usize);
        // Push iteration 0 using the exact result already built.
        for_out.pieces.push(Piece {
            id: hash::combine64(iter0, hash::combine64(seed0, made0.all.pieces[0].id)),
            ..made0.all.pieces[0].clone()
        });
        self.standing.push(made0.own.bounds);
        named_items.push(Named {
            name: name_rc.clone(),
            kind: name_rc.clone(),
            whole: made0.own.clone(),
            solid: made0.own,
            timed: timed0,
            blends: false,
        });
        for i in 1..n {
            let (iter_seed, seed) = obj_seed(i);
            let (offset, at_timed) = match self.eval_at(at_arg, at_word_span, var, i as f32, seed) {
                Ok(v) => v,
                Err(e) => {
                    if !self.errors.contains(&e) {
                        self.errors.push(e);
                    }
                    continue;
                }
            };
            loop_timed |= at_timed;
            let solid = template.translated(offset, seed);
            let piece_id = hash::combine64(iter_seed, hash::combine64(seed, seed));
            for_out.pieces.push(Piece { xf: Xf { o: tpl_piece.xf.o + offset, ..tpl_piece.xf }, id: piece_id, ..tpl_piece.clone() });
            self.standing.push(Aabb::new(tpl_bounds.lo + offset, tpl_bounds.hi + offset));
            named_items.push(Named {
                name: name_rc.clone(),
                kind: name_rc.clone(),
                whole: solid.clone(),
                solid,
                timed: timed0 || at_timed,
                blends: false,
            });
        }
        self.env.pop();
        (self.env.seed, self.env.draws) = outer_seed;
        self.rounds += n as usize;
        self.things += (n - 1) as usize;
        self.env.timed |= loop_timed;
        let mut for_names = Names::new();
        for_names.enter_many(&[c.head.as_str(), LAST], named_items.into_iter());
        names.extend(&for_names);
        out.append_raw(&for_out);
        if !loop_timed {
            self.cache.fixed.insert(for_id, (Rc::new(for_out), Rc::new(for_names)));
        }
        Ok(true)
    }

    fn eval_at(&mut self, at_arg: &Arg, at_word_span: Span, var: &str, i: f32, seed: u64) -> Result<(V3, bool)> {
        if let Some((nums, len)) = eval_at_fast(&at_arg.e, var, i) {
            let slice = &nums[..len];
            sizes::check("at", slice, Measure::Place, None, at_arg.span, false)?;
            return Ok((offset_from_nums(slice), false));
        }
        self.env.seed = seed;
        self.env.draws = 0;
        self.env.set(var, Val::k(i), false);
        let (val, timed) = self.env.tracked(|env| env.value(&at_arg.e, at_arg.span))?;
        match val.nums() {
            Some(nums) if !nums.is_empty() && nums.len() <= 3 => {
                sizes::check("at", &nums, Measure::Place, None, at_arg.span, false)?;
                Ok((offset_from_nums(&nums), timed))
            }
            _ => err(at_word_span, "at takes x,z or x,y,z"),
        }
    }

    /// An object's own geometry, standing at the origin.
    pub(crate) fn make(&mut self, head: &str, args: &[Arg], at: Span, names: &Names) -> Result<(Rc<Group>, Place)> {
        if let Some(p) = prims::find(head) {
            return self.primitive(p, args, at, names);
        }
        if let Some(l) = lamps::find(head) {
            let want: Vec<_> = wants(l.params).collect();
            let got = self.arguments(head, &want, false, args, names)?;
            if self.is_authors() {
                l.params.iter().try_for_each(|(n, d)| got.check(n, Measure::built_in(n, *d), None))?;
            }
            return Ok((Rc::new(self.lamp(l, &got, at)?), got.place));
        }
        // Fixtures build on one another; elsewhere it takes a `light` statement.
        let fixture = || self.lib.fixtures.get(head).filter(|_| self.depth > 1);
        let Some(def) = self.lib.defs.get(head).or_else(fixture).cloned() else {
            let all = self.lib.defs.keys().chain(self.lib.sets.keys()).chain(prims::all().map(|p| p.name));
            let all = all.chain(lamps::LAMPS.iter().map(|l| l.name)).chain(REEL.iter().chain(STAGE).chain(SOUND).chain(ARRANGE).chain(ACTS).chain(VISTA).copied()).chain([GROUP, HANG, FUR]);
            return err(at, match head {
                _ if instead::say(instead::LINES, head).is_some() => no_thing(head, all),
                _ if self.lib.fixtures.contains_key(head) => format!("{head} is set up by a light statement: light {head} left"),
                _ if STAGE.contains(&head) => format!("{head} belongs to a shot or to a place, not to a thing: move the line out, or begin with 'set' instead of 'def'"),
                _ if self.lib.mats.contains_key(head) => format!("{head} is a material: say first what is made of it, as in: ball 3 {head}"),
                _ if self.lib.mods.contains_key(head) => format!("{head} is a treatment: say first what has it, as in: ball 3 {head}"),
                _ if named_color(head).is_some() => format!("{head} is a colour: say first what has it, as in: ball 3 {head}"),
                _ => no_thing(head, all),
            });
        };
        self.call(&def, args, at, names)
    }

    /// Evaluate a definition. The result depends only on its arguments, the
    /// object's identity and the clock, so clock-free results are reused.
    pub(crate) fn call(&mut self, def: &Rc<Def>, args: &[Arg], at: Span, names: &Names) -> Result<(Rc<Group>, Place)> {
        let mut bound = self.bind(def, args, at, names)?;
        let (place, said) = (std::mem::take(&mut bound.place), std::mem::take(&mut bound.said));
        // Copies of a kind draw the same random numbers and so share all their
        // shapes.
        let own_seed = self.env.seed;
        if let Some(p) = def.params.iter().find(|p| p.name == KINDS) {
            let kinds = match (bound.vals.get(KINDS), &p.default) {
                (Some(v), _) => v.num(),
                (None, Some(e)) => self.env.value(e, at)?.num(),
                (None, None) => None,
            };
            let kind = own_seed % (kinds.unwrap_or(1.0).max(1.0) as u64);
            self.env.seed = hash::combine64(hash::bytes64(b"kind"), kind);
        }
        let made = self.on_behalf(&def.name, at, |b| b.instance(def, bound, at));
        self.env.seed = own_seed;
        let (made, worn) = made?;
        self.heeded(&said, &worn, || format!("of {}{}", def.name, taken(&def.params)))?;
        self.worn.join(&worn);
        Ok((made, place))
    }

    /// The body of a definition, for settled arguments and the current seed,
    /// and what its surfaces say.
    fn instance(&mut self, def: &Rc<Def>, bound: Bound, at: Span) -> Result<(Rc<Group>, Rc<Worn>)> {
        let id = hash::combine64(bound.id(def, self.env.seed, &self.skin), self.scenery as u64 | ((self.cache.proof as u64) << 1));
        let key = bound.skin.key().map_or(id, |k| hash::combine64(id, k));
        if let Some(done) = self.env.recall(self.cache.defs.get(&key)) {
            return Ok(done);
        }
        let rough = self.cache.grain.key(key);
        if let Some(done) = self.env.recall(self.cache.defs.get(&rough)) {
            self.cache.grain.coarse = true;
            return Ok(done);
        }
        let timed_args = bound.timed;
        let before = self.env.note();
        let others = std::mem::replace(&mut self.cache.grain.coarse, false);
        let built = self.within(def, bound, at, |b| Ok(b.block(&def.body, None, &mut Names::new())));
        let coarse = self.cache.grain.coarse;
        self.cache.grain.coarse |= others;
        let reads = self.env.noted(before);
        let Within { made: group, timed, worn } = built?;
        if timed || timed_args {
            return Ok((Rc::new(group), Rc::new(worn)));
        }
        let own = reads.iter().fold(id, |k, r| hash::combine64(k, r.1));
        let made = Rc::new(fuse(group, own, |parts, slots| self.cache.shapes.join(parts, slots)));
        self.room(0, FEWER).or_else(|e| err(at, e))?;
        let done = (made, Rc::new(worn));
        self.cache.defs.insert(if coarse { rough } else { key }, Held { made: done.clone(), reads });
        Ok(done)
    }

    /// Do something under what a line says of several things together: it
    /// goes for each of them.
    pub(crate) fn dressed<T>(&mut self, head: &str, got: &Got, make: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if got.said.is_empty() {
            return make(self);
        }
        let told = got.mat.clone().unwrap_or_default().edited(&got.edits);
        let under = self.skin.under(&told);
        let (skin, before) = (std::mem::replace(&mut self.skin, under), std::mem::take(&mut self.worn));
        let made = make(self);
        self.skin = skin;
        let worn = std::mem::replace(&mut self.worn, before);
        self.worn.join(&worn);
        let made = made?;
        self.heeded(&got.said, &worn, || format!("of what this {head} holds: all of it says what it is made of"))?;
        Ok(made)
    }

    /// Nothing is said in vain: a remark about the material that is true of no
    /// surface of the thing is refused. `what` tells what stays as it is.
    fn heeded(&self, said: &[Said], worn: &Worn, what: impl Fn() -> String) -> Result<()> {
        match said.iter().find(|s| self.env.voice != Voice::Library && worn.lacks(&s.what)) {
            Some(s) => err(s.at, format!("'{}' would change nothing {}", s.text, what())),
            None => Ok(()),
        }
    }

    /// Match arguments to the parameters of a definition.
    pub(crate) fn bind(&mut self, def: &Def, args: &[Arg], at: Span, names: &Names) -> Result<Bound> {
        // `pawn 7` is about its height, and not about what only the program sets.
        let named = |p: &Param| def.span.file != OWN && is_inner(&p.name);
        let kind = |p: &Param| if named(p) { Want::Named } else { self.kind_of(p) };
        let want: Vec<(String, Want)> = def.params.iter().map(|p| (p.name.clone(), kind(p))).collect();
        let (got, timed) = {
            let before = std::mem::replace(&mut self.env.timed, false);
            let got = self.arguments(&def.name, &want, false, args, names);
            let timed = std::mem::replace(&mut self.env.timed, before);
            self.env.timed |= timed;
            (got?, timed)
        };
        // Those who write a definition of their own are told by what it is
        // made of.
        if self.is_authors() && def.span.file != OWN {
            for p in &def.params {
                let usual = p.default.as_ref().filter(|e| e.span().is_some()).map(|e| e.to_string());
                got.check(&p.name, Measure::of(p), usual)?;
            }
        }
        let Got { mut vals, plainly, mat, kind, edits, mut parts, said, place, .. } = got;
        // `ground sand` is made of sand, where `tree birch` is not made of
        // planks: it names what it is made of itself.
        let mat = mat.or(kind.filter(|_| !def.base.is_empty()));
        let mut told = mat.unwrap_or_default().edited(&edits);
        // The word behind the colon may be one of its own parameters: that
        // part is what one means when one speaks of the whole.
        let part = match def.base.first() {
            Some(Arg { e: Expr::Name(n), .. }) if want.iter().any(|p| p.0 == *n && p.1 == Want::Mat) => Some(n.clone()),
            _ => None,
        };
        if let Some(m) = part.as_ref().and_then(|n| parts.remove(n)) {
            told = m.over(told).map_err(|two| Error::new(at, format!("{} is given two materials, {two}", def.name)))?;
        }
        let base = self.base(def, part.as_deref(), !told.name.is_empty())?;
        let mut around = self.skin.around(base.as_ref(), &told);
        // What is said around it may be a setting of its own, as if it stood
        // on its line.
        around.sets.retain(|(n, v)| {
            let takes = want.iter().any(|(p, k)| p == n && k.suits(v)) && !vals.contains_key(n);
            if takes {
                vals.insert(n.clone(), v.clone());
                self.worn.add(&MatRef { sets: vec![(n.clone(), v.clone())], ..MatRef::default() });
            }
            !takes
        });
        let mut skin = self.skin.inside(base.as_ref(), &around, &told);
        if let Some(w) = self.stray(&self.fitted(skin.main())) {
            let at = said.iter().find(|s| s.what.sets.iter().any(|(n, _)| n == w)).map_or(at, |s| s.at);
            return err(at, format!("{} does not know '{w}'{}", def.name, taken(&def.params)));
        }
        for (p, (_, kind)) in def.params.iter().zip(&want) {
            match (kind, &p.default) {
                (Want::Switch, _) => {
                    vals.entry(p.name.clone()).or_insert(Val::k(0.0));
                }
                (Want::Amount, usual) if !vals.contains_key(&p.name) => {
                    let on = usual.as_ref().and_then(Expr::usual).filter(|_| plainly.contains(&p.name));
                    vals.insert(p.name.clone(), on.map_or(Ok(Val::k(0.0)), |e| self.env.value(e, at))?);
                }
                (Want::Mat, _) if part.as_ref() == Some(&p.name) => skin.set_part(&p.name, skin.main()),
                (Want::Mat, Some(e)) => {
                    let usual = skin.dress(self.library_material(e).expect("known by its default"));
                    let given = parts.remove(&p.name).unwrap_or_default();
                    skin.set_part(&p.name, usual.told(&given));
                }
                (_, None) if !vals.contains_key(&p.name) => {
                    return err(at, format!("{} needs {}", def.name, p.name));
                }
                _ => {}
            }
        }
        Ok(Bound { vals, skin, part, said, place, timed })
    }

    /// The material a definition names behind the colon, or by the default of
    /// the `part` it names there. When it is `replaced` only its name counts.
    fn base(&mut self, def: &Def, part: Option<&str>, replaced: bool) -> Result<Option<MatRef>> {
        if def.base.is_empty() {
            return Ok(None);
        }
        let usual = part.and_then(|n| def.params.iter().find(|p| p.name == n)?.default.as_ref());
        let usual = usual.and_then(|e| self.library_material(e));
        if replaced {
            let named = usual.or_else(|| def.base.iter().find_map(|a| self.library_material(&a.e)));
            return Ok(Some(named.unwrap_or_else(|| MatRef::named(PLAIN))));
        }
        // Nothing of what is said around it reaches in there.
        let outer = std::mem::take(&mut self.skin);
        let got = self.arguments(&def.name, &[], false, &def.base[usual.is_some() as usize..], &Names::new());
        self.skin = outer;
        let got = got?;
        Ok(Some(usual.or(got.mat).unwrap_or_else(|| MatRef::named(PLAIN)).edited(&got.edits)))
    }

    /// What a parameter of a definition accepts, as its default shows.
    fn kind_of(&self, p: &Param) -> Want {
        match &p.default {
            Some(Expr::Name(n)) if n == OFF => Want::Switch,
            Some(e) if e.usual().is_some() => Want::Amount,
            Some(e) if self.library_material(e).is_some() => Want::Mat,
            Some(Expr::Str(_)) => Want::Text,
            Some(e) if is_color(e) => Want::Color,
            Some(e) if e.span().is_some() => Want::Number,
            _ => Want::Value,
        }
    }

    /// Read lines of `def`, which decide what of the film can be seen.
    pub(crate) fn speaking_for<T>(&mut self, def: &Def, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let voice = if def.span.file == OWN { Voice::Author } else { Voice::Library };
        let outer = std::mem::replace(&mut self.env.voice, voice);
        let out = read(self);
        self.env.voice = outer;
        out
    }

    /// Run `body` inside a definition, with its parameters in scope.
    pub(crate) fn within<T>(
        &mut self,
        def: &Def,
        bound: Bound,
        at: Span,
        body: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<Within<T>> {
        let caller = std::mem::replace(&mut self.env.scopes, vec![HashMap::new()]);
        let outer = std::mem::replace(&mut self.skin, bound.skin);
        let around = std::mem::take(&mut self.worn);
        let before = std::mem::replace(&mut self.env.timed, false);
        let draws = std::mem::replace(&mut self.env.draws, 1000);
        let whole = std::mem::take(&mut self.whole);
        self.depth += 1;
        let level = self.level;
        if def.role == Role::Place {
            self.level = self.depth;
        }
        let made = self.speaking_for(def, |b| {
            for p in &def.params {
                let v = match (bound.vals.get(&p.name), &p.default) {
                    (Some(v), _) => Var { val: v.clone(), timed: bound.timed },
                    (None, Some(e)) if b.skin.part(&p.name).is_none() => {
                        let (val, timed) = b.env.tracked(|env| env.value(e, at))?;
                        Var { val, timed }
                    }
                    _ => continue,
                };
                b.env.scopes[0].insert(p.name.clone(), v);
            }
            body(b)
        });
        self.level = level;
        self.depth -= 1;
        self.env.draws = draws;
        self.whole = whole;
        let timed = std::mem::replace(&mut self.env.timed, before);
        self.env.timed |= timed;
        self.skin = outer;
        self.env.scopes = caller;
        let worn = std::mem::replace(&mut self.worn, around);
        Ok(Within { made: made?, timed, worn })
    }

    fn primitive(&mut self, p: &'static Prim, args: &[Arg], at: Span, names: &Names) -> Result<(Rc<Group>, Place)> {
        let want: Vec<_> = wants(p.params).chain([(WARP.to_string(), Want::Field)]).collect();
        let got = self.arguments(p.name, &want, p.points, args, names)?;
        let (asked, still, leeway) = (self.is_authors(), !self.env.timed, self.cache.grain.leeway);
        if asked {
            p.params.iter().try_for_each(|(n, d)| got.check(n, Measure::built_in(n, *d), None))?;
            got.points.iter().try_for_each(|q| sizes::check("a point", q, Measure::Place, None, at, false))?;
        }
        let mut a = prims::Args { points: got.points, traced: got.traced, holes: got.holes, asked, still, coarse: self.cache.coarse, check: self.cache.check, proof: self.cache.proof, leeway, whole: self.whole, ..Default::default() };
        for (n, d) in p.params {
            match (got.vals.get(*n), d) {
                (Some(v), D::Req | D::Size(_)) => a.vals.insert(n.to_string(), sizes::no_less(v)),
                (Some(v), _) => a.vals.insert(n.to_string(), v.clone()),
                (None, D::Num(d) | D::Much(d)) => a.vals.insert(n.to_string(), Val::k(*d)),
                (None, D::Off) => a.vals.insert(n.to_string(), Val::k(0.0)),
                (None, D::Text) => return err(at, format!("{0} needs its letters in quotes: {0} \"OPEN\" 12", p.name)),
                (None, D::Req | D::Size(_)) => return err(at, format!("{} needs {n}", p.name)),
                (None, D::Field | D::Fields | D::Mat | D::Holes) => None,
            };
        }
        let bend = got.fields.get(WARP).map(|(e, span)| self.at_once(|b| b.bend(e, *span))).transpose()?;
        for (n, _) in p.params.iter().filter(|(_, d)| matches!(d, D::Field)) {
            if let Some((e, span)) = got.fields.get(*n) {
                a.fields.insert(n.to_string(), self.at_once(|b| b.field(e, *span, 1..=1))?);
            }
        }
        let lists: Vec<_> = p.params.iter().filter(|(_, d)| matches!(d, D::Fields)).map(|(n, _)| got.fields.get(*n)).collect();
        if !lists.is_empty() {
            a.functions = Some(self.at_once(|b| b.functions(&lists))?);
        }
        let mut key = hash::bytes64(p.name.as_bytes());
        if self.whole > 0.0 {
            key = hash::combine64(key, self.whole.to_bits() as u64);
        }
        for (n, _) in p.params {
            key = hash::combine64(key, a.vals.get(*n).map_or(7, |v| v.key()));
            key = a.fields.get(*n).map_or(key, |f| hash::combine64(key, f.key()));
        }
        for q in &a.points {
            key = q.iter().fold(hash::combine64(key, q.len() as u64), |k, c| hash::combine64(k, c.to_bits() as u64));
        }
        key = a.holes.iter().fold(key, |k, h| hash::combine64(k, h.key()));
        key = a.functions.as_ref().map_or(key, |f| hash::combine64(key, f.key()));
        key = bend.as_ref().map_or(key, |f| hash::combine64(key, f.key()));
        let make = || {
            let (mut m, mut fewer) = a.make(p)?;
            if let Some(b) = &bend {
                shape::warp(&mut m, b, leeway);
                fewer |= leeway > 0.0;
            }
            Ok((m, fewer))
        };
        let failed = |msg| Error::new(at, msg);
        let inner = p.params.iter().filter(|(_, d)| matches!(d, D::Mat)).filter_map(|(n, _)| got.parts.get(*n));
        let painted = |b: &mut Self| -> Result<Vec<Mat>> {
            let mut mats = vec![b.surface(got.mat.clone(), &got.edits, at)?];
            for m in inner.clone() {
                // Without a name it is the outer one, but for what is said.
                let (own, edits) = if m.name.is_empty() { (got.mat.clone(), got.edits.clone().edited(m)) } else { (Some(m.clone()), MatRef::default()) };
                mats.push(b.surface(own, &edits, at)?);
            }
            Ok(mats)
        };
        let mut mats = painted(self)?;
        if mats.iter().any(|m| m.grained) {
            let size = self.shape(key, &[], &make).map_err(failed)?.mesh.bounds().size();
            self.env.sides = Sides::of(size);
            let again = painted(self);
            self.env.sides = Sides::default();
            mats = again?;
        }
        let shape = self.shape(key, &mats, make).map_err(failed)?;
        Ok((Rc::new(self.piece(shape, mats.into())), got.place))
    }

    /// The material of a piece: its own, else the object's, with edits.
    pub(crate) fn surface(&mut self, own: Option<MatRef>, edits: &MatRef, at: Span) -> Result<Mat> {
        let m = self.fitted(self.skin.wear(own).edited(edits));
        self.worn.add(&m);
        self.material(&m, at)
    }

    pub(crate) fn piece(&self, shape: Arc<Shape>, mats: Arc<[Mat]>) -> Group {
        let id = self.env.seed;
        let p = Piece { shape, xf: Xf::ID, mats, id, light: None, no_shadow: false, off_camera: false, slight: false };
        Group { pieces: vec![p], ..Group::default() }
    }
}

/// Index of the sole `at` keyword when every other argument is independent of `var`
/// and free of randomness, relations, tilt or physics.
fn translated_at_index(args: &[Arg], var: &str) -> Option<usize> {
    let mut at_idx = None;
    for (i, a) in args.iter().enumerate() {
        if let Expr::Name(w) = &a.e {
            if w == "at" {
                if at_idx.is_some() || i + 1 >= args.len() {
                    return None;
                }
                at_idx = Some(i);
                continue;
            }
            if RELATIONS.contains(&w.as_str())
                || matches!(w.as_str(), "with" | "loose" | "push" | "spin" | "after" | "bounce" | "as" | "tilt")
            {
                return None;
            }
        }
    }
    let at_idx = at_idx?;
    for (i, a) in args.iter().enumerate() {
        if i == at_idx || i == at_idx + 1 {
            continue;
        }
        if expr_varies(&a.e, var) {
            return None;
        }
    }
    Some(at_idx)
}

fn expr_varies(e: &Expr, var: &str) -> bool {
    match e {
        Expr::Name(n) => n == var,
        Expr::Range(..) => true,
        Expr::Call(f, args) => f == "rnd" || args.iter().any(|a| expr_varies(a, var)),
        Expr::Neg(a) | Expr::Member(a, _) => expr_varies(a, var),
        Expr::Bin(_, a, b) => expr_varies(a, var) || expr_varies(b, var),
        Expr::Tuple(a) => a.iter().any(|e| expr_varies(e, var)),
        Expr::Num(..) | Expr::Color(_) | Expr::Str(_) => false,
    }
}

fn has_odd_length_unit(e: &Expr) -> bool {
    match e {
        Expr::Num(_, u) => *u != Unit::None && *u != Unit::Length,
        Expr::Tuple(v) => v.iter().any(has_odd_length_unit),
        Expr::Range(a, b) => has_odd_length_unit(a) || has_odd_length_unit(b),
        _ => false,
    }
}

fn offset_from_nums(n: &[f32]) -> V3 {
    match n {
        [x] => v3(*x, 0.0, 0.0),
        [x, z] => v3(*x, 0.0, *z),
        [x, y, z] => v3(*x, *y, *z),
        _ => V3::ZERO,
    }
}

/// Evaluate a plain numeric `at` expression over `var` without heap allocations.
/// Falls back to `None` for anything that needs scope lookup, randomness or errors.
fn eval_at_fast(e: &Expr, var: &str, i: f32) -> Option<([f32; 3], usize)> {
    match e {
        Expr::Tuple(parts) if !parts.is_empty() && parts.len() <= 3 => {
            let mut out = [0.0; 3];
            for (k, p) in parts.iter().enumerate() {
                let v = eval_scalar(p, var, i)?;
                if !v.is_finite() {
                    return None;
                }
                out[k] = v;
            }
            Some((out, parts.len()))
        }
        _ => {
            let v = eval_scalar(e, var, i)?;
            v.is_finite().then_some(([v, 0.0, 0.0], 1))
        }
    }
}

fn eval_scalar(e: &Expr, var: &str, i: f32) -> Option<f32> {
    match e {
        Expr::Num(v, _) => Some(*v),
        Expr::Name(n) if n == var => Some(i),
        Expr::Name(n) if n == "pi" => Some(std::f32::consts::PI),
        Expr::Name(n) if n == "tau" => Some(std::f32::consts::TAU),
        Expr::Neg(a) => Some(-eval_scalar(a, var, i)?),
        Expr::Bin(op, a, b) => {
            let (x, y) = (eval_scalar(a, var, i)?, eval_scalar(b, var, i)?);
            let r = match op {
                BinOp::Add => x + y,
                BinOp::Sub => x - y,
                BinOp::Mul => x * y,
                BinOp::Div => x / y,
                BinOp::Mod => x - (x / y).floor() * y,
                BinOp::Pow if y == 2.0 => x * x,
                BinOp::Pow => x.max(0.0).powf(y),
                _ => return None,
            };
            r.is_finite().then_some(r)
        }
        Expr::Call(f, args) => match (f.as_str(), args.as_slice()) {
            ("floor", [a]) => Some(eval_scalar(a, var, i)?.floor()),
            ("fract", [a]) => {
                let x = eval_scalar(a, var, i)?;
                Some(x - x.floor())
            }
            ("abs", [a]) => Some(eval_scalar(a, var, i)?.abs()),
            ("sqrt", [a]) => {
                let x = eval_scalar(a, var, i)?;
                (x >= 0.0).then(|| x.sqrt())
            }
            ("sin", [a]) => Some(eval_scalar(a, var, i)?.sin()),
            ("cos", [a]) => Some(eval_scalar(a, var, i)?.cos()),
            ("min", [a, b]) => Some(eval_scalar(a, var, i)?.min(eval_scalar(b, var, i)?)),
            ("max", [a, b]) => Some(eval_scalar(a, var, i)?.max(eval_scalar(b, var, i)?)),
            _ => None,
        },
        _ => None,
    }
}

/// What a thing takes, for an author who said something else.
fn taken(params: &[Param]) -> String {
    let own: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
    if own.is_empty() { String::new() } else { format!(" (it takes {})", own.join(" ")) }
}

/// Settings that have a default need their name, except the first of all:
/// `bulb 3 lumens 800`.
fn wants(params: &'static [(&'static str, D)]) -> impl Iterator<Item = (String, Want)> {
    params.iter().enumerate().map(|(i, (n, d))| {
        let want = match d {
            D::Off => Want::Switch,
            D::Field => Want::Field,
            D::Fields => Want::Fields,
            D::Holes => Want::Holes,
            D::Mat => Want::Mat,
            D::Num(_) | D::Much(_) if i > 0 => Want::Named,
            D::Req | D::Num(_) | D::Much(_) => Want::Number,
            D::Size(most) => Want::Size(*most),
            D::Text => Want::Text,
        };
        (n.to_string(), want)
    })
}

/// Does a colour stand there, as far as can be told without working it out?
fn is_color(e: &Expr) -> bool {
    match e {
        Expr::Color(_) => true,
        Expr::Call(f, _) => MIXED.contains(&f.as_str()),
        Expr::Name(n) => named_color(n).is_some(),
        _ => false,
    }
}

/// Merge the opaque pieces of a finished object into one, of the shape that
/// `join` makes of theirs. Fewer, larger objects trace faster, and copies of the
/// object then share everything. What use has left on it stays apart: it can
/// still be wiped away. So does what glows, brighter here than there: that goes
/// by where it is in its own space.
pub(crate) fn fuse(g: Group, key: u64, join: impl FnOnce(&[Piece], &[Vec<u8>]) -> Arc<Shape>) -> Group {
    let solid = |p: &Piece| {
        let plain = |m: &Mat| !m.mat.drives(Slot::Clear) && !m.mat.emits();
        p.light.is_none() && !p.no_shadow && !p.off_camera && !p.slight && p.shape.strands.is_none() && p.mats.iter().all(plain)
    };
    let (mut melt, keep): (Vec<Piece>, Vec<Piece>) = g.pieces.into_iter().partition(solid);
    let tris: usize = melt.iter().map(|p| p.shape.mesh.tri.len()).sum();
    if melt.len() < 2 || tris > FUSE_LIMIT {
        melt.extend(keep);
        return Group { pieces: melt, ..g };
    }
    let (shape, mats) = melted(&melt, join);
    let one = Piece {
        shape,
        xf: Xf::ID,
        mats: mats.into(),
        id: key,
        light: None,
        no_shadow: false,
        off_camera: false,
        slight: false,
    };
    let mut pieces = vec![one];
    pieces.extend(keep);
    Group { pieces, ..g }
}

/// The shape that `join` makes of all these, where they stand, and what it is made of.
pub(crate) fn melted(pieces: &[Piece], join: impl FnOnce(&[Piece], &[Vec<u8>]) -> Arc<Shape>) -> (Arc<Shape>, Vec<Mat>) {
    let mut mats: Vec<Mat> = vec![];
    let mut slots_of = |p: &Piece| -> Vec<u8> {
        let lies = p.xf.axes();
        let slot = |mat: &Mat| {
            let mat = mat.turned(lies);
            let i = mats.iter().position(|o| o.key == mat.key).unwrap_or_else(|| {
                mats.push(mat);
                mats.len() - 1
            });
            i.min(255) as u8
        };
        p.mats.iter().map(slot).collect()
    };
    let slots: Vec<Vec<u8>> = pieces.iter().map(&mut slots_of).collect();
    (join(pieces, &slots), mats)
}
