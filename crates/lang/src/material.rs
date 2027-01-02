//! `mat` definitions to renderer materials.
//!
//! A material is evaluated as a field: its body assigns names, and whichever
//! of those names are surface slots become program outputs. A child runs its
//! parent's body first and then edits the results; a `mod` does the same to
//! any material it is added to.

use crate::args::mentions;
use crate::ast::{Arg, Def, Expr, Param, Span, Stmt, StmtKind, Unit};
use crate::build::{Builder, OWN};
use crate::error::{err, Result};
use crate::eval::{Coarse, Held, Voice};
use crate::meant::{hint, no_such};
use crate::shape::{compiled, with_slopes};
use crate::sizes::Measure;
use crate::value::{Val, S};
use em_base::{hash, v3, V3};
use em_field::{Graph, Input, Program, Un, N};
use em_scene::sound::Stock;
use em_scene::{Hair, Material, Medium, Slot};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Surface properties that may vary over the surface, with component count.
const FIELDS: &[(&str, Slot, usize)] = &[
    ("color", Slot::ColorR, 3),
    ("rough", Slot::Rough, 1),
    ("haze", Slot::Haze, 1),
    ("metal", Slot::Metal, 1),
    ("spec", Slot::Spec, 1),
    ("aniso", Slot::Aniso, 1),
    ("coat", Slot::Coat, 1),
    ("coatrough", Slot::CoatRough, 1),
    ("sheen", Slot::Sheen, 1),
    ("clear", Slot::Clear, 1),
    ("through", Slot::Through, 1),
    ("sss", Slot::Sss, 1),
    ("opacity", Slot::Opacity, 1),
    ("film", Slot::Film, 1),
    ("glow", Slot::EmitR, 3),
    ("medulla", Slot::Medulla, 1),
];

/// Properties of the whole body. `bump` and `displace` are heights in cm;
/// `warp` is where a point of the shape goes; `stock` is a density in g/cm^3,
/// the speed of sound in km/s and the number of swings after which a blow has
/// died down.
const REST: &[(&str, Measure)] = &[
    ("bump", Measure::Place),
    ("displace", Measure::Place),
    ("warp", Measure::Place),
    ("shift", Measure::Share),
    ("azimuth", Measure::PART),
    ("ior", Measure::Within(1.0, 5.0, "it is 1 in air, 1.33 in water and 2.4 in diamond")),
    ("abbe", Measure::Share),
    ("rimtint", Measure::PART),
    ("thin", Measure::PART),
    ("absorb", Measure::Share),
    ("scatter", Measure::Share),
    ("phase", Measure::Within(-0.99, 0.99, "light goes on with .99, back with -.99 and to all sides with 0")),
    ("radius", Measure::Share),
    ("rank", Measure::Share),
    ("tint", Measure::PART),
    ("depth", Measure::Length),
    ("visc", Measure::Share),
    ("foam", Measure::Share),
    ("fizz", Measure::Share),
    ("soaks", Measure::Share),
    ("fabric", Measure::Share),
    ("stock", Measure::Share),
];

/// Setting that enlarges the whole pattern of a material, relief included.
const COARSE: &str = "coarse";

/// How the library calls the amount of a treatment.
const AMOUNT: &str = "k";

/// Is `n` something any material accepts as an override?
pub fn is_property(n: &str) -> bool {
    n == COARSE || FIELDS.iter().any(|f| f.0 == n) || REST.iter().any(|r| r.0 == n)
}

/// What the numbers of property `n` measure. Those of a setting that only one
/// material knows may be anything.
pub(crate) fn measure(n: &str) -> Measure {
    match FIELDS.iter().find(|f| f.0 == n).map(|f| f.1) {
        Some(Slot::EmitR) => Measure::Within(0.0, 2e9, "it is in cd/m2, of which a screen has 300 and the sun 1.6e9"),
        Some(s) if s.range().1 > 1.0 => Measure::Share,
        Some(_) => Measure::PART,
        None => REST.iter().find(|r| r.0 == n).map_or(Measure::Free, |r| r.1),
    }
}

/// The same for the first number that a treatment of the library takes.
pub(crate) fn amount(first: &Param) -> Measure {
    if first.name == AMOUNT { Measure::PART } else { Measure::of(first) }
}

/// What property `n` takes, if that is no value such as `v`.
pub fn misfit(n: &str, v: &Val) -> Option<&'static str> {
    let width = FIELDS.iter().find(|f| f.0 == n)?.2;
    match v {
        Val::Text(_) | Val::Word(_) => Some(if width == 3 { "a colour" } else { "a number" }),
        Val::Num(..) if n == "color" => Some("a colour, such as red or #a97"),
        Val::Vec(_) | Val::Color(_) if width == 1 => Some("a number"),
        _ => None,
    }
}

/// The place that a point of the surface gets.
const WARP: &str = "warp";

/// Weavers call their threads so, too, and give them a height or a colour:
/// only a place bends anything.
fn is_place(v: &Val) -> bool {
    matches!(v, Val::Vec(v) if v.len() == 3)
}

/// Heights in cm.
const RELIEF: [&str; 2] = ["bump", "displace"];

/// What a displacement cannot know: the surface is moved once, before there
/// are copies of it, turned one way or another, a time or a view; and it is
/// the move that bends it.
const TOO_EARLY: [(Input, &str); 5] =
    [(Input::Id, "id"), (Input::Up, "up"), (Input::Time, "t"), (Input::Facing, "facing"), (Input::Curve, "curve")];

/// How often a material may repeat its lines: every pixel pays for each.
const MOST_TURNS: f32 = 64.0;

/// Longest line of ancestors a material may have.
const MAX_DEPTH: u32 = 16;

/// A material as the language sees it.
#[derive(Clone)]
pub struct Mat {
    pub mat: Arc<Material>,
    /// Height field that moves the actual surface.
    pub displace: Option<Arc<Program>>,
    /// Bends the whole shape before that, as from `Builder::bend`.
    pub warp: Option<Arc<Program>>,
    /// The pattern follows the sides of the shape (`grain`), so it has to be
    /// compiled for each order they can have.
    pub grained: bool,
    /// How thick it is when poured, in Pa s, and how many seconds bubbles
    /// last on it.
    pub visc: Option<f32>,
    pub foam: f32,
    /// As a drink: how much it sparkles.
    pub fizz: f32,
    /// What it takes in of a liquid poured over it, as a depth in cm.
    pub soaks: f32,
    /// As cloth: g/m^2, and resistance to bending in gf cm^2/cm.
    pub fabric: [f32; 2],
    pub stock: Stock,
    pub key: u64,
    /// The same however the thing lies whose grain it follows.
    pub stuff: u64,
}

impl Mat {
    /// For a part that becomes one with an object in which its axis `k` lies
    /// along `to[k]`: grain keeps following the part.
    pub(crate) fn turned(&self, to: [usize; 3]) -> Mat {
        if !self.grained || to == [0, 1, 2] {
            return self.clone();
        }
        let key = to.iter().fold(self.key, |k, &a| hash::combine64(k, a as u64));
        Mat { mat: Arc::new(self.mat.turned(to)), key, ..self.clone() }
    }
}

pub type Sets = Vec<(String, Val)>;

/// A material as written: a name, changed settings, added treatments.
#[derive(Clone, Default)]
pub struct MatRef {
    pub name: String,
    pub sets: Sets,
    pub mods: Vec<(String, Sets)>,
    /// The material whose place this one takes, because the author wants it
    /// so. Settings that only that one knows say nothing about this.
    pub instead: Option<String>,
}

impl MatRef {
    pub fn named(name: &str) -> MatRef {
        MatRef { name: name.into(), ..MatRef::default() }
    }

    /// This material with further edits on top.
    pub fn edited(mut self, o: &MatRef) -> MatRef {
        self.sets.extend(o.sets.iter().cloned());
        self.mods.extend(o.mods.iter().cloned());
        self
    }

    /// Two remarks about one material together, `more` being the later one.
    /// They cannot both name it: then the answer is what they call it.
    pub fn over(self, more: MatRef) -> std::result::Result<MatRef, String> {
        match (self.name.is_empty(), more.name.is_empty()) {
            (false, false) => Err(format!("{} and {}", self.name, more.name)),
            (true, false) => Ok(MatRef { name: more.name.clone(), ..self.edited(&more) }),
            _ => Ok(self.edited(&more)),
        }
    }

    /// What becomes of this material by what is `said` of the thing that is
    /// made of it: another one takes its place, or it is changed.
    pub fn told(self, said: &MatRef) -> MatRef {
        if said.name.is_empty() {
            return self.edited(said);
        }
        let first = self.instead.or(Some(self.name)).filter(|n| !n.is_empty() && *n != said.name);
        MatRef { instead: first, ..said.clone() }
    }

    /// This remark and a `next` one that is closer to the thing. Another
    /// material makes an end of what was said of the one before, but not of the
    /// treatments that were meant for whatever is there.
    pub fn then(&self, next: &MatRef) -> MatRef {
        if next.name.is_empty() {
            return self.clone().edited(next);
        }
        let mods = if self.name.is_empty() { &self.mods[..] } else { &[] };
        MatRef { mods: [mods, &next.mods].concat(), ..next.clone() }
    }

    /// Does it say nothing at all?
    pub fn is_empty(&self) -> bool {
        self.name.is_empty() && self.sets.is_empty() && self.mods.is_empty()
    }

    fn is_clean(&self) -> bool {
        self.mods.iter().any(|m| m.0 == CLEAN)
    }

    pub fn key(&self) -> u64 {
        let h = with_sets(hash::bytes64(self.name.as_bytes()), &self.sets);
        self.mods.iter().fold(h, |h, (n, s)| with_sets(hash::combine64(h, hash::bytes64(n.as_bytes())), s))
    }

    /// A key for every word of it that counts: its name, each treatment, and of
    /// the settings that share a name the last.
    fn words(&self) -> impl Iterator<Item = u64> + '_ {
        let word = |kind: u64, name: &str| hash::combine64(kind, hash::bytes64(name.as_bytes()));
        let name = (!self.name.is_empty()).then(|| word(1, &self.name));
        let counts = |i: usize| self.sets[i + 1..].iter().all(|s| s.0 != self.sets[i].0);
        let sets = (0..self.sets.len()).filter(move |i| counts(*i)).map(|i| with_sets(2, &self.sets[i..=i]));
        name.into_iter().chain(sets).chain(self.mods.iter().map(move |(n, s)| with_sets(word(3, n), s)))
    }
}

/// Mix settings into a key.
fn with_sets(h: u64, sets: &[(String, Val)]) -> u64 {
    sets.iter().fold(h, |h, (n, v)| hash::combine64(hash::combine64(h, hash::bytes64(n.as_bytes())), v.key()))
}

/// What is said by the materials that surfaces have got.
#[derive(Clone, Default)]
pub struct Worn {
    words: HashSet<u64>,
    /// There may be more surfaces at another time.
    pub open: bool,
}

impl Worn {
    pub fn add(&mut self, m: &MatRef) {
        self.words.extend(m.words());
    }

    pub fn join(&mut self, o: &Worn) {
        self.words.extend(&o.words);
        self.open |= o.open;
    }

    /// Is there no surface of which any of `m` is true?
    pub fn lacks(&self, m: &MatRef) -> bool {
        !self.open && m.words().any(|w| !self.words.contains(&w))
    }
}

/// Treatment every material gets unless it is declared `clean`: nothing real
/// is perfectly uniform. Others may build on it, for what is used more.
const EVERYDAY: &str = "everyday";
/// Declares a material free of such treatments, its own or that of the
/// materials it is the parent of.
const CLEAN: &str = "clean";

/// Does the material set `n` without regard to what it was before?
fn replaces(def: &Def, n: &str) -> bool {
    let first = def.body.iter().find_map(|s| match &s.kind {
        StmtKind::Let(_, e) if mentions(e, n) => Some(false),
        StmtKind::Let(m, _) if m == n => Some(true),
        _ => None,
    });
    first == Some(true)
}

impl Builder<'_> {
    /// Compile a material reference.
    pub fn material(&mut self, r: &MatRef, at: Span) -> Result<Mat> {
        let check = self.cache.check && !self.flies;
        let flags = (self.scenery as u64) | ((check as u64) << 1);
        let stuff = hash::combine64(r.key(), flags);
        let key = self.env.sides.0.iter().fold(stuff, |k, &a| hash::combine64(k, a as u64));
        if let Some(m) = self.env.recall(self.cache.mats.get(&key)) {
            return Ok(m);
        }
        if check && self.scenery && !self.is_authors() && r.mods.is_empty() && self.is_plain_scenery_mat(&r.name, &r.sets) {
            let made = Mat {
                mat: Arc::new(Material { name: r.name.clone(), ..Material::default() }),
                displace: None,
                warp: None,
                grained: false,
                visc: None,
                foam: 0.4,
                fizz: 0.0,
                soaks: 0.0,
                fabric: [160.0, 0.08],
                stock: Stock::default(),
                key,
                stuff,
            };
            self.cache.mats.insert(key, Held { made: made.clone(), reads: vec![] });
            return Ok(made);
        }
        let outer = self.env.graph.replace(Graph::new());
        let scopes = std::mem::replace(&mut self.env.scopes, vec![HashMap::new()]);
        let voice = std::mem::replace(&mut self.env.voice, Voice::Library);
        let before = self.env.note();
        self.env.asked_sides = false;
        let built = self.on_behalf(&r.name, at, |b| b.treated(r, at).and_then(|_| b.finish_material(&r.name, key, at)));
        let reads = self.env.noted(before);
        self.env.voice = voice;
        self.env.scopes = scopes;
        self.env.graph = outer;
        let mut made = built?;
        [made.key, made.stuff] = [made.key, stuff].map(|k| reads.iter().fold(k, |k, r| hash::combine64(k, r.1)));
        self.cache.mats.insert(key, Held { made: made.clone(), reads });
        Ok(made)
    }

    /// Run the material's body, then its treatments.
    fn treated(&mut self, r: &MatRef, at: Span) -> Result<()> {
        let left = self.mat_body(&r.name, &r.sets, at, 0)?;
        self.overrides(&r.name, &left, at)?;
        self.dye();
        let clean = self.scenery || r.is_clean() || self.env.own(CLEAN).is_some();
        // Treatments give every property a value, so unset may also be zero.
        let without = |n: &str| self.env.own(n).is_none_or(|v| v.val.v3() == Some(V3::ZERO));
        let opaque = without("clear") && without("glow");
        let (use_, other): (Vec<_>, Vec<_>) = r.mods.iter().partition(|m| self.is_use(&m.0));
        let everyday = self.lib.mods.contains_key(EVERYDAY).then(|| (EVERYDAY.into(), vec![]));
        let use_ = if use_.is_empty() { everyday.iter().collect() } else { use_ };
        for (name, sets) in use_.into_iter().filter(|_| !clean && opaque).chain(other) {
            self.treat(name, sets, at)?;
        }
        Ok(())
    }

    /// A clear body shows no colour on its surface: one that is given to it is
    /// that of what fills it.
    fn dye(&mut self) {
        let known = |n: &str| self.env.own(n).and_then(|v| v.val.v3());
        let is = |n: &str| known(n).is_some_and(|v| v.x > 0.0);
        if let Some(color) = known("color").filter(|c| *c != V3::ONE && is("clear") && !is("thin")) {
            self.env.set("tint", Val::color(color), false);
        }
    }

    /// Is this treatment what everybody's use does to a thing, or built on it?
    fn is_use(&self, treatment: &str) -> bool {
        let parent = |d: &Rc<Def>| matches!(d.base.first(), Some(Arg { e: Expr::Name(n), .. }) if n == EVERYDAY);
        treatment == EVERYDAY || self.lib.mods.get(treatment).is_some_and(parent)
    }

    /// Is what is being built to look as if nobody had ever used it?
    pub(crate) fn unused(&self) -> bool {
        self.scenery || self.skin.main().is_clean()
    }

    /// Run a treatment on the material built so far, after the one it builds
    /// on.
    fn treat(&mut self, name: &str, sets: &Sets, at: Span) -> Result<()> {
        let Some(def) = self.lib.mods.get(name).cloned() else {
            return err(at, no_such("treatment", name, self.lib.mods.keys()));
        };
        match &def.base[..] {
            [] => {}
            [Arg { e: Expr::Name(parent), .. }] if parent == EVERYDAY && name != EVERYDAY => self.treat(EVERYDAY, &vec![], at)?,
            [first, ..] => return err(first.span, format!("a treatment builds on {EVERYDAY} or on nothing: mod {name} : {EVERYDAY}")),
        }
        if name == CLEAN {
            self.env.set(CLEAN, Val::k(1.0), false);
            return Ok(());
        }
        // What a material calls `n` or `t` for itself is none of their
        // business: they see its properties, whether set or not.
        self.env.keep(|n| is_property(n) || n == CLEAN);
        for &(n, slot, width) in FIELDS {
            if self.env.own(n).is_none() {
                let d = Slot::DEFAULTS[slot as usize];
                let v = if width == 3 { Val::color(V3::splat(d)) } else { Val::k(d) };
                self.env.set(n, v, false);
            }
        }
        for relief in RELIEF {
            if self.env.own(relief).is_none() {
                self.env.set(relief, Val::k(0.0), false);
            }
        }
        if self.env.own(WARP).is_none_or(|v| !is_place(&v.val)) {
            let p = self.env.value(&Expr::Name("p".into()), at)?;
            self.env.set(WARP, p, false);
        }
        self.speaking_for(&def, |b| {
            for (i, p) in def.params.iter().enumerate() {
                // An unnamed value is the first parameter.
                let given = sets.iter().find(|s| s.0 == p.name || (s.0.is_empty() && i == 0));
                let v = match (given, &p.default) {
                    (Some((_, v)), _) => v.clone(),
                    (None, Some(e)) => b.env.value(e, at)?,
                    (None, None) => return err(at, format!("{name} needs {}", p.name)),
                };
                b.env.set(&p.name, v, false);
            }
            b.assignments(&def)
        })
    }

    fn assignments(&mut self, def: &Def) -> Result<()> {
        self.lines(&def.name, &def.body)
    }

    /// Lines of a material or treatment: values, one after the other, and some
    /// of them over and over.
    fn lines(&mut self, name: &str, lines: &[Stmt]) -> Result<()> {
        for s in lines {
            match &s.kind {
                StmtKind::Let(n, e) => {
                    let v = self.env.value(e, s.span)?;
                    self.env.set(n, v, false);
                }
                StmtKind::For(count, e, body) => {
                    let Some(n) = self.env.value(e, s.span)?.num().filter(|n| (0.0..=MOST_TURNS).contains(n)) else {
                        return err(s.span, format!("for {count} N: N is a count up to {MOST_TURNS} here"));
                    };
                    for i in 0..n as u32 {
                        self.env.set(count, Val::k(i as f32), false);
                        self.lines(name, body)?;
                    }
                }
                _ => return err(s.span, format!("{name} only takes lines like: rough = .3")),
            }
        }
        Ok(())
    }

    /// A material without the settings that only the one knows whose place it
    /// takes.
    pub(crate) fn fitted(&self, mut m: MatRef) -> MatRef {
        if let Some(other) = &m.instead {
            m.sets.retain(|(n, _)| is_property(n) || self.takes(&m.name, n) || !self.takes(other, n));
        }
        m
    }

    /// The first setting that is no property and that no ancestor of the
    /// material declares.
    pub(crate) fn stray<'s>(&self, m: &'s MatRef) -> Option<&'s str> {
        m.sets.iter().map(|s| s.0.as_str()).find(|n| !is_property(n) && !self.takes(&m.name, n))
    }

    /// Run a material's body with `sets` in place of its defaults. Returns the
    /// settings that no parameter in the line of ancestors took.
    fn mat_body(&mut self, name: &str, sets: &Sets, at: Span, depth: u32) -> Result<Sets> {
        let Some(def): Option<Rc<Def>> = self.lib.mats.get(name).cloned() else {
            return err(at, no_such("material", name, self.lib.mats.keys()));
        };
        if depth > MAX_DEPTH {
            return err(at, format!("material {name} inherits from itself"));
        }
        let (sizes, sets): (Sets, Sets) = sets.iter().cloned().partition(|s| s.0 == COARSE);
        let Some((_, size)) = sizes.last() else {
            return self.speaking_for(&def, |b| b.mat_lines(&def, &sets, at, depth));
        };
        let Some(k) = size.num().filter(|&k| k > 0.0) else {
            return err(at, format!("{COARSE} takes a number above 0: 2 doubles the pattern"));
        };
        let outer = self.env.coarse;
        self.env.coarse = Coarse(outer.0 * k);
        let left = self.speaking_for(&def, |b| b.mat_lines(&def, &sets, at, depth));
        self.env.coarse = outer;
        for relief in RELIEF {
            if let Some(Val::Num(h, unit)) = self.env.own(relief).map(|v| v.val.clone()) {
                let (h, k) = (self.as_node(h), self.as_node(S::K(k)));
                let h = self.env.graph.as_mut().unwrap().mul(h, k);
                self.env.set(relief, Val::Num(S::N(h), unit), false);
            }
        }
        left
    }

    fn mat_lines(&mut self, def: &Def, sets: &Sets, at: Span, depth: u32) -> Result<Sets> {
        let given = |n: &str| sets.iter().rev().find(|s| s.0 == n).map(|s| s.1.clone());
        let mut own: Sets = vec![];
        for p in &def.params {
            let v = match (given(&p.name), &p.default) {
                (Some(v), _) => v,
                (None, Some(e)) => self.env.value(e, at)?,
                (None, None) => return err(at, format!("{} needs {}", def.name, p.name)),
            };
            self.env.set(&p.name, v.clone(), false);
            own.push((p.name.clone(), v));
        }
        let left: Sets = sets.iter().filter(|s| !def.params.iter().any(|p| p.name == s.0)).cloned().collect();
        // A line `color = navy` would undo what the parent makes of a colour
        // that is asked for, so that one comes after all lines.
        let (last, mut left): (Sets, Sets) = left.into_iter().partition(|s| replaces(def, &s.0));
        if let Some(first) = def.base.first() {
            let Expr::Name(parent) = &first.e else {
                return err(first.span, "expected the parent material's name");
            };
            // `steel worn .4 color #a97`: treatments, with an amount or not,
            // and settings.
            let (mut up, mut mods) = (vec![], vec![]);
            let mut more = def.base[1..].iter().peekable();
            while let Some(a) = more.next() {
                let Expr::Name(k) = &a.e else {
                    return err(a.span, "after the parent come settings (name value) and treatments");
                };
                let treatment = self.lib.mods.contains_key(k);
                match more.next_if(|v| !treatment || !matches!(v.e, Expr::Name(_))) {
                    Some(v) => {
                        let v = self.env.value(&v.e, v.span)?;
                        if treatment { mods.push((k, vec![(String::new(), v)])) } else { up.push((k.clone(), v)) }
                    }
                    None if treatment => mods.push((k, vec![])),
                    None => return err(a.span, format!("{k} needs a value")),
                }
            }
            // A parameter the parent has too is the same thing, unless the
            // line above gave the parent its own value; then it is private,
            // and survives whatever the parent does under that name.
            let (shared, private): (Sets, Sets) =
                own.into_iter().partition(|(n, _)| !up.iter().any(|u| u.0 == *n) && self.takes(parent, n));
            up.extend(shared);
            // Settings the child does not declare go to the parent.
            up.extend(left);
            left = self.mat_body(parent, &up, first.span, depth + 1)?;
            for (name, sets) in mods {
                self.treat(name, &sets, first.span)?;
            }
            for (n, v) in private {
                self.env.set(&n, v, false);
            }
        }
        self.assignments(def).map_err(|mut e| {
            // `mat b : a far=8` hands `far` to the parent.
            if let Some((n, _)) = left.iter().find(|(n, _)| e.msg.starts_with(&format!("unknown name '{n}'"))) {
                e.msg = format!("unknown name '{n}'; a setting of its own stands before the colon: mat {} {n}=... : parent", def.name);
            }
            e
        })?;
        left.extend(last);
        Ok(left)
    }

    /// Is `set` a parameter of material `name` or of one it inherits from?
    pub(crate) fn takes(&self, name: &str, set: &str) -> bool {
        let mut next = self.lib.mats.get(name);
        // Materials that inherit in a circle are reported elsewhere.
        for _ in 0..=MAX_DEPTH {
            let Some(def) = next else { return false };
            if def.params.iter().any(|p| p.name == set) {
                return true;
            }
            next = match def.base.first().map(|b| &b.e) {
                Some(Expr::Name(parent)) => self.lib.mats.get(parent),
                _ => None,
            };
        }
        false
    }

    /// Settings that are not parameters replace what the body computed.
    fn overrides(&mut self, name: &str, sets: &Sets, at: Span) -> Result<()> {
        for (n, v) in sets {
            if self.env.own(n).is_none() && !is_property(n) {
                let all = FIELDS.iter().map(|f| f.0).chain(REST.iter().map(|r| r.0));
                return err(at, format!("{name} has no setting '{n}'{}", hint(n, all)));
            }
            self.env.set(n, v.clone(), false);
        }
        Ok(())
    }

    fn finish_material(&mut self, name: &str, key: u64, at: Span) -> Result<Mat> {
        let get = |b: &Self, n: &str| b.env.own(n).map(|v| v.val.clone());
        let constant = |b: &Self, n: &str| -> Result<Option<V3>> {
            match get(b, n) {
                None => Ok(None),
                Some(v) => match v.v3() {
                    Some(v) => Ok(Some(v)),
                    None => err(at, format!("{name}: {n} must be a constant")),
                },
            }
        };
        let mut m = Material { name: name.into(), ..Material::default() };
        let scalar = |b: &Self, n: &str, d: f32| -> Result<f32> { Ok(constant(b, n)?.map_or(d, |v| v.x)) };
        m.ior = scalar(self, "ior", 1.5)?;
        m.abbe = scalar(self, "abbe", m.abbe)?.max(1.0);
        let medulla_set = get(self, "medulla").is_some_and(|v| v.num() != Some(0.0));
        if medulla_set || get(self, "shift").is_some() || get(self, "azimuth").is_some() {
            let shift_deg = scalar(self, "shift", 3.0)?;
            let azimuth = scalar(self, "azimuth", 0.32)?.clamp(0.12, 1.0);
            let medulla = get(self, "medulla").and_then(|v| v.num()).unwrap_or(0.55).clamp(0.0, 0.85);
            if constant(self, "ior")?.is_none() {
                m.ior = 1.55;
            }
            m.hair = Some(Hair { shift: shift_deg.to_radians(), azimuth, medulla });
        }
        m.rim = constant(self, "rimtint")?.unwrap_or(m.rim);
        m.thin = scalar(self, "thin", 0.0)? > 0.0;
        m.rank = scalar(self, "rank", 0.0)?.clamp(0.0, 255.0) as u8;
        m.sss_radius = constant(self, "radius")?.unwrap_or(v3(0.12, 0.08, 0.05));
        let mut absorb = constant(self, "absorb")?.unwrap_or(V3::ZERO);
        if let Some(tint) = constant(self, "tint")? {
            // `tint` is the colour white light has after `depth` cm.
            let depth = scalar(self, "depth", 1.0)?.max(1e-4);
            absorb += tint.map(|c| -c.clamp(1e-4, 1.0).ln() / depth);
        }
        let scatter = constant(self, "scatter")?.unwrap_or(V3::ZERO);

        let check = self.cache.check && !self.flies;
        let coated = get(self, "coat").is_some_and(|v| v.num() != Some(0.0));
        let slopes = if check {
            match self.env.own("bump").map(|v| &v.val) {
                None | Some(Val::Num(..)) => None,
                Some(_) => return err(at, format!("{name}: bump is a height, a single number")),
            }
        } else {
            self.relief(name, coated, at)?
        };
        let mut outs: Vec<N> = vec![];
        for &(n, slot, width) in FIELDS {
            let Some(v) = get(self, n) else { continue };
            if slot == Slot::CoatRough && !coated {
                continue;
            }
            let mut parts = v.parts();
            if parts.len() == 1 {
                parts = vec![parts[0]; width];
            }
            if parts.len() != width {
                return err(at, format!("{name}: {n} cannot be {}", v.what()));
            }
            if check && !check_slot(slot, self.scenery) {
                continue;
            }
            for (k, s) in parts.into_iter().enumerate() {
                let (node, slot) = (self.as_node(s), slot_at(slot, k));
                // What stays at its default is left out: it costs time, and a
                // body that never lets light in must not count as clear.
                let fixed = self.env.graph.as_ref().unwrap().constant(node);
                if fixed != Some(Slot::DEFAULTS[slot as usize]) {
                    outs.push(node);
                    m.slots.push(slot);
                }
            }
        }
        if let Some(d) = slopes {
            outs.extend(d);
            m.slots.extend([Slot::ReliefX, Slot::ReliefY, Slot::ReliefZ]);
        }
        // Neither knows what comes later, and what leaves everything as it is
        // needs no program.
        let early = |b: &mut Self, n: &str, nodes: &[N]| -> Result<Option<Arc<Program>>> {
            let g = b.env.graph.as_mut().unwrap();
            let program = compiled(g, nodes).or_else(|e| err(at, format!("{name}: {e}")))?;
            if let Some((_, w)) = TOO_EARLY.iter().find(|(i, _)| program.reads(*i)) {
                return err(at, format!("{name}: {n} cannot depend on {w}, only on p, uv and n: it makes one shape for all copies and times"));
            }
            let idle = match nodes {
                [height] => g.constant(*height).is_some(),
                place => (0..3).all(|k| place[k] == g.input([Input::X, Input::Y, Input::Z][k])),
            };
            Ok((!idle).then(|| Arc::new(program)))
        };
        let displace = match get(self, "displace") {
            Some(Val::Num(h, _)) => {
                let h = self.as_node(h);
                early(self, "displace", &[h])?
            }
            _ => None,
        };
        let warp = match get(self, WARP).filter(is_place) {
            None => None,
            Some(v) => {
                let place: Vec<N> = v.parts().into_iter().map(|s| self.as_node(s)).collect();
                let nodes = with_slopes(self.env.graph.as_mut().unwrap(), place);
                early(self, WARP, &nodes)?
            }
        };
        if m.drives(Slot::Clear) && !m.thin {
            m.interior = Some(Medium { absorb, scatter, g: scalar(self, "phase", 0.0)? });
        }
        m.program = compiled(self.env.graph.as_ref().unwrap(), &outs).or_else(|e| err(at, format!("{name}: {e}")))?;
        let visc = constant(self, "visc")?.map(|v| v.x);
        let foam = scalar(self, "foam", 0.4)?.max(0.0);
        let fizz = scalar(self, "fizz", 0.0)?.max(0.0);
        let soaks = scalar(self, "soaks", 0.0)?.max(0.0);
        let fabric = match self.env.own("fabric").map(|v| v.val.nums()) {
            None => [160.0, 0.08],
            Some(Some(v)) if v.len() == 2 => [v[0].max(5.0), v[1].max(0.001)],
            _ => return err(at, format!("{name}: fabric is a weight in g/m^2 and a stiffness, as in 190,.12")),
        };
        let stock = constant(self, "stock")?.map_or(Stock::default(), |v| Stock {
            density: v.x.max(0.01),
            speed: v.y.max(0.01),
            ring: v.z.max(0.5),
        });
        let grained = self.env.asked_sides && (!check || !self.scenery || !outs.is_empty() || displace.is_some() || warp.is_some());
        Ok(Mat {
            mat: Arc::new(m),
            displace,
            warp,
            grained,
            visc,
            foam,
            fizz,
            soaks,
            fabric,
            stock,
            key,
            stuff: key,
        })
    }

    /// Whether a library scenery material and all its ancestors stay opaque,
    /// non-emitting and unbent, so `em check` needs no shading graph for it.
    fn is_plain_scenery_mat(&self, name: &str, sets: &Sets) -> bool {
        const ACTIVE: [&str; 7] = ["clear", "opacity", "glow", "displace", "warp", "thin", "visc"];
        if sets.iter().any(|(n, _)| ACTIVE.contains(&n.as_str())) {
            return false;
        }
        fn assigns_active(stmts: &[Stmt]) -> bool {
            stmts.iter().any(|s| match &s.kind {
                StmtKind::Let(n, _) => ACTIVE.contains(&n.as_str()),
                StmtKind::For(_, _, body) => assigns_active(body),
                _ => false,
            })
        }
        let mut cur = self.lib.mats.get(name);
        for _ in 0..=MAX_DEPTH {
            let Some(def) = cur else { return false };
            if def.span.file == OWN {
                return false;
            }
            if def.params.iter().any(|p| ACTIVE.contains(&p.name.as_str())) || assigns_active(&def.body) {
                return false;
            }
            // Any treatment or active property on the parent clause could affect light passage or shape.
            let Some((first, rest)) = def.base.split_first() else {
                return true;
            };
            let mut more = rest.iter().peekable();
            while let Some(a) = more.next() {
                let Expr::Name(k) = &a.e else { return false };
                if self.lib.mods.contains_key(k) || ACTIVE.contains(&k.as_str()) {
                    return false;
                }
                if more.next().is_none() {
                    return false;
                }
            }
            cur = match &first.e {
                Expr::Name(parent) => self.lib.mats.get(parent),
                _ => return false,
            };
        }
        false
    }

    /// Slopes of the bump height, if it has any. Relief too fine for a pixel
    /// is filtered out of them, but it still spreads the light, so it goes
    /// into the roughness instead.
    fn relief(&mut self, name: &str, coated: bool, at: Span) -> Result<Option<[N; 3]>> {
        let height = match self.env.own("bump").map(|v| v.val.clone()) {
            None => return Ok(None),
            Some(Val::Num(h, _)) => self.as_node(h),
            Some(_) => return err(at, format!("{name}: bump is a height, a single number")),
        };
        let g = self.env.graph.as_mut().unwrap();
        let slopes = [0, 1, 2].map(|a| g.deriv(height, a));
        if slopes.iter().all(|&d| g.constant(d) == Some(0.0)) {
            return Ok(None);
        }
        // The square of a lobe's width is twice the variance of the slopes in
        // one direction, so the sum over both.
        let width2 = g.lost_slope(height);
        if g.constant(width2) == Some(0.0) {
            return Ok(Some(slopes));
        }
        let widened = [("rough", Slot::Rough), ("coatrough", Slot::CoatRough)];
        for (n, slot) in widened.into_iter().take(1 + coated as usize) {
            let rough = match self.env.own(n).map(|v| v.val.clone()) {
                Some(Val::Num(r, _)) => self.as_node(r),
                _ => self.as_node(S::K(Slot::DEFAULTS[slot as usize])),
            };
            let g = self.env.graph.as_mut().unwrap();
            let r2 = g.mul(rough, rough);
            let r4 = g.mul(r2, r2);
            let sum = g.sum(r4, width2);
            let root = g.un(Un::Sqrt, sum);
            let wide = g.un(Un::Sqrt, root);
            self.env.set(n, Val::Num(S::N(wide), Unit::None), false);
        }
        Ok(Some(slopes))
    }

    fn as_node(&mut self, s: S) -> N {
        match s {
            S::N(n) => n,
            S::K(v) => self.env.graph.as_mut().unwrap().k(v),
        }
    }
}

/// Slots that `em check` inspects: colour, metal, clear, opacity and emission
/// for film objects, and only light passage and emission for scenery.
fn check_slot(slot: Slot, scenery: bool) -> bool {
    match slot {
        Slot::Clear | Slot::Opacity | Slot::EmitR => true,
        Slot::ColorR | Slot::Metal => !scenery,
        _ => false,
    }
}

fn slot_at(first: Slot, k: usize) -> Slot {
    use Slot::*;
    match (first, k) {
        (ColorR, 1) => ColorG,
        (ColorR, 2) => ColorB,
        (EmitR, 1) => EmitG,
        (EmitR, 2) => EmitB,
        (s, _) => s,
    }
}

#[cfg(test)]
mod tests {
    use crate::{Cache, Film};
    use em_base::{hash::Rng, v3, V3};
    use em_field::Input;
    use em_scene::{Material, Scene, Slot};

    fn scene(src: &str) -> Scene {
        let film = Film::compile(&format!("{src}\nvoid")).unwrap_or_else(|e| panic!("{src}: {e:?}"));
        let mut stage = film.stage(0, Cache::default()).unwrap_or_else(|e| panic!("{src}: {e:?}"));
        stage.scene(0).unwrap_or_else(|e| panic!("{src}: {e:?}"))
    }

    #[test]
    fn every_material_and_treatment_compiles() {
        let film = Film::compile("").unwrap();
        let [_, mats, mods, ..] = film.vocabulary();
        let all: String = mats.iter().map(|m| format!("ball 1 {m}\n")).collect();
        assert_eq!(scene(&all).items.len(), mats.len());
        let much = |m: &str, k: &'static str| if film.library().mods[m].params.is_empty() { "" } else { k };
        let line = |m: &&str| format!("ball 1 steel {m} {}\nball 1 glass {m}\nball 1 linen {m} {}\n", much(m, ".7"), much(m, ".2"));
        let all: String = mods.iter().map(line).collect();
        assert_eq!(scene(&all).items.len(), mods.len() * 3);
    }

    #[test]
    fn use_of_another_kind_builds_on_everyday_use() {
        let twice = "mod everyday\n  rough = rough*2\nmod sticky k=1 : everyday\n  rough = rough+.1*k\n";
        let rough = |m: &str| {
            let s = scene(&format!("{twice}mat plain\n  rough = .11\nmat pristine : plain\n  clean = 1\nball 1 {m}"));
            let m = &s.items[0].materials[0];
            let (_, out) = sampled(m, 1, 1.0, 0.0);
            out[m.slots.iter().position(|s| *s == Slot::Rough).unwrap()][0]
        };
        let near = |m: &str, r: f32| assert!((rough(m) - r).abs() < 1e-3, "{m}: {}", rough(m));
        near("plain", 0.22);
        near("plain sticky", 0.32);
        near("plain sticky 2", 0.42);
        near("plain sticky clean", 0.11);
        near("pristine sticky", 0.11);
        let odd = Film::compile("mod wet2 : wet\n  rough = 0\nball 1 steel wet2\nvoid").and_then(|f| f.stage(0, Cache::default()).map(|_| ()));
        assert!(odd.is_err());
    }

    /// Every output of a material at `n` points strewn over `reach` cm in all
    /// directions, with their normals, for a pixel that covers `foot` cm.
    fn sampled(m: &Material, n: usize, reach: f32, foot: f32) -> (Vec<V3>, Vec<Vec<f32>>) {
        let pts: Vec<[V3; 3]> = (0..n as u32)
            .map(|k| {
                let mut r = Rng::new(k);
                let around = |r: &mut Rng, s: f32| v3(r.range(-s, s), r.range(-s, s), r.range(-s, s));
                (around(&mut r, reach), around(&mut r, 1.0).norm(), around(&mut r, reach))
            })
            .map(|(p, n, uv)| [p, n, uv])
            .collect();
        let out = m.program.eval(n, |i, k| {
            let [p, n, uv] = pts[k];
            // Any two directions along the surface will do for u and v.
            let (tu, tv) = n.basis();
            match i {
                Input::X | Input::Wx => p.x,
                Input::Y | Input::Wy => p.y,
                Input::Z | Input::Wz => p.z,
                Input::Nx => n.x,
                Input::Ny | Input::Up => n.y,
                Input::Nz => n.z,
                Input::U => uv.x,
                Input::V => uv.y,
                Input::Ux => tu.x,
                Input::Uy => tu.y,
                Input::Uz => tu.z,
                Input::Vx => tv.x,
                Input::Vy => tv.y,
                Input::Vz => tv.z,
                Input::Foot => foot,
                Input::Id => 0.37,
                Input::Facing => 0.8,
                Input::Time | Input::Curve => 0.0,
            }
        });
        (pts.into_iter().map(|p| p[1]).collect(), out)
    }

    /// Mean colour and mean squared width of the highlight, roughness and
    /// relief together.
    fn from_afar(m: &Material, foot: f32) -> (V3, f32) {
        const N: usize = 6000;
        let (normals, out) = sampled(m, N, 200.0, foot);
        let at = |s: Slot, k: usize| m.slots.iter().position(|x| *x == s).map_or(Slot::DEFAULTS[s as usize], |i| out[i][k]);
        let (mut color, mut width) = (V3::ZERO, 0.0);
        for (k, n) in normals.iter().enumerate() {
            color += v3(at(Slot::ColorR, k), at(Slot::ColorG, k), at(Slot::ColorB, k)) / N as f32;
            let g = v3(at(Slot::ReliefX, k), at(Slot::ReliefY, k), at(Slot::ReliefZ, k));
            width += (at(Slot::Rough, k).powi(4) + (g - *n * g.dot(*n)).len2()) / N as f32;
        }
        (color, width)
    }

    #[test]
    fn materials_look_the_same_from_afar() {
        let film = Film::compile("").unwrap();
        let [_, mats, ..] = film.vocabulary();
        let mut bad = vec![];
        for name in mats {
            let s = scene(&format!("ball 1 {name}"));
            let m = &s.items[0].materials[0];
            let ((near, w0), (far, w1)) = (from_afar(m, 0.0), from_afar(m, 40.0));
            let off = (near - far).map(f32::abs).max_comp() / near.max_comp().max(0.02);
            // Lobe width as roughness.
            let (r0, r1) = (w0.min(1.0).powf(0.25), w1.min(1.0).powf(0.25));
            if off > 0.12 || (r0 - r1).abs() > 0.15 {
                bad.push(format!("{name}: colour {near:.3?} became {far:.3?}, roughness {r0:.3} became {r1:.3}"));
            }
        }
        assert!(bad.is_empty(), "{} materials change with distance:\n{}", bad.len(), bad.join("\n"));
    }

    /// Veins, creases and cracks are folds of a noise. From afar they cover
    /// as much of the surface as they do from near.
    #[test]
    fn folds_keep_their_share_from_afar() {
        for share in ["smooth(.8,1.03,ridge(p,5))", "smooth(.8,1.03,ridge(p,5))^2", "smooth(.2,0,abs(sfbm(p,4)))"] {
            let s = scene(&format!("mat veins\n  color = {share}*(1,1,1)\nball 1 veins"));
            let m = &s.items[0].materials[0];
            let ((near, _), (far, _)) = (from_afar(m, 0.0), from_afar(m, 40.0));
            assert!((near.x - far.x).abs() < 0.2 * near.x, "{share}: {} became {}", near.x, far.x);
        }
    }

    /// Nanoseconds per shaded point of every material, dearest first:
    /// `cargo test --release -p em-lang cost_of -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn cost_of_every_material() {
        const N: usize = 1 << 13;
        let film = Film::compile("").unwrap();
        let [_, mats, ..] = film.vocabulary();
        let mut costs: Vec<(f64, usize, &str)> = mats
            .into_iter()
            .map(|name| {
                let s = scene(&format!("ball 1 {name}"));
                let m = &s.items[0].materials[0];
                let once = || {
                    let t = std::time::Instant::now();
                    std::hint::black_box(sampled(m, N, 200.0, 0.02));
                    t.elapsed().as_nanos() as f64 / N as f64
                };
                ((0..12).map(|_| once()).fold(f64::MAX, f64::min), m.program.len(), name)
            })
            .collect();
        costs.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (ns, ops, name) in costs {
            println!("{ns:7.0} ns {ops:5} instructions  {name}");
        }
    }

    #[test]
    fn a_setting_reaches_the_ancestor_that_takes_it() {
        // `color` is a parameter of wood, so the grain survives a new colour;
        // steel computes no `sheen`, so that setting becomes the property.
        let src = "mat base color=#888\n  color = color*(1+.5*sfbm(p))\nmat child : base\nball 1 child color #a00\nball 1 child sheen .5";
        let s = scene(src);
        let varies = |i: usize| s.items[i].materials[0].program.reads(Input::X);
        assert!(varies(0) && varies(1));
        assert!(s.items[1].materials[0].drives(Slot::Sheen));
    }

    #[test]
    fn a_word_with_a_number_is_a_setting_before_it_is_a_treatment() {
        // Treated with `wet` it has a coat of water. `wet 30` is a setting
        // when the material defines a `wet` parameter.
        let coated = |src: &str| scene(src).items.iter().any(|i| i.materials[0].drives(Slot::Coat));
        let decl = "mat tide color=#888 wet=-1000\n  color = color*(1-.5*smooth(2,0,wp.y-wet))\n";
        assert!(coated(&format!("{decl}boulder 20 tide wet")) && !coated(&format!("{decl}boulder 20 tide wet 30")));
        assert!(coated("boulder 20 clay wet 1"));
        // Rocks are dry by default, accept named stone varieties, and stones
        // honour custom materials and colours.
        assert!(!coated("rock 20"));
        assert!(!coated("rock 20 basalt") && !coated("rock 20 granite") && !coated("rock 20 slate"));
        assert!(!coated("rock 20 limestone") && !coated("rock 20 sandstone"));
        assert!(coated("rock 20 wet"));
        let basalt_s = scene("stones basalt");
        assert!(basalt_s.items.iter().all(|i| i.materials[0].name == "_pbasalt"));
        let glass_s = scene("stones glass");
        assert!(glass_s.items.iter().all(|i| i.materials[0].name == "glass"));
        assert_eq!(Film::compile("stones red\nvoid").unwrap().proofread(), []);
        assert_eq!(Film::compile("ground grass mountains\nshot 2s 50mm f8 from 0,3000,400 on 0,24000,-95000").unwrap().proofread(), []);
        assert_eq!(Film::compile("ground sand dunes\nshot 2s 50mm f8 from 0,300,600 on 600,350,-3200").unwrap().proofread(), []);
    }

    #[test]
    fn a_parameter_is_shared_with_the_parent_unless_the_parent_gets_its_own() {
        let src = "mat base color=#888\n  color = color*.5\n  bare = color\n\
                   mat same color=rgb(.8,0,0) : base\n\
                   mat apart color=rgb(.8,0,0) : base color=rgb(0,.6,0)\n  color = color+bare\n\
                   ball 1 same clean\nball 1 apart clean\nball 1 same color rgb(.4,0,0) clean";
        let s = scene(src);
        let near = |i: usize, want: V3| (from_afar(&s.items[i].materials[0], 0.0).0 - want).len() < 1e-3;
        assert!(near(0, v3(0.4, 0.0, 0.0)), "the parent works on the child's colour");
        assert!(near(1, v3(0.8, 0.3, 0.0)), "the child keeps its colour beside the parent's");
        assert!(near(2, v3(0.2, 0.0, 0.0)));
    }

    #[test]
    fn a_coarse_pattern_is_the_same_one_enlarged() {
        // `apart` is coarse through its parent; the author's 2 comes on top.
        let src = "mat base\n  color = gray(.5+.2*sfbm(p*.8)+.2*sfbm(uv))\n  bump = .1*sfbm(p*2)\nmat apart : base coarse=3\n\
                   ball 1 base clean\nball 1 base coarse 2 clean\nball 1 apart coarse 2 clean";
        let s = scene(src);
        let at = |i: usize, k: f32| sampled(&s.items[i].materials[0], 500, 50.0 * k, 0.1 * k).1;
        let plain = at(0, 1.0);
        for (i, k) in [(1, 2.0), (2, 6.0)] {
            for (a, b) in plain.iter().flatten().zip(at(i, k).iter().flatten()) {
                assert!((a - b).abs() < 2e-3, "{k} times: {a} became {b}");
            }
        }
    }

    #[test]
    fn displacement_only_reads_what_it_can_know() {
        let compile = |by: &str| {
            let src = format!("mat m\n  displace = .1*sfbm(p+{by})\nball 1 m\nvoid");
            Film::compile(&src).unwrap().stage(0, Cache::default()).and_then(|mut s| s.scene(0)).map(|_| ())
        };
        assert!(compile("n").is_ok());
        for by in ["id", "up", "t", "curve", "facing"] {
            let e = compile(by).expect_err(by);
            assert!(format!("{e:?}").contains(&format!("depend on {by}")), "{e:?}");
        }
    }

    #[test]
    fn a_treatment_bends_what_wears_it_step_by_step() {
        let bounds = |line: &str| {
            let s = scene(&format!("mod lifted k=1\n  for i 3\n    warp = warp+(0,k*i,0)\nmod broad\n  warp = warp*(2,1,1)\n{line}"));
            s.items[0].shape.bounds()
        };
        let (flat, up) = (bounds("sheet 4,6 paper"), bounds("sheet 4,6 paper lifted 2 broad"));
        assert_eq!(flat.hi.y, 0.0);
        assert!((up.lo.y - 6.0).abs() < 1e-3 && (up.hi - v3(4.0, 6.0, 3.0)).len() < 1e-3, "{up:?}");
        // What weavers call warp is a thread, whatever they say of it.
        assert_eq!(bounds("sheet 4,6 upholstery").hi, flat.hi);
        for own in ["warp=#a33", "warp=.4"] {
            assert_eq!(bounds(&format!("mat plaid {own} : cloth\n  color = gray(.5)*warp\nsheet 4,6 plaid")), flat, "{own}");
        }
        let e = Film::compile("mod m\n  warp = p+(id,0,0)\nsheet 4,6 paper m\nvoid").unwrap().stage(0, Cache::default()).and_then(|mut s| s.scene(0)).map(|_| ());
        assert!(format!("{e:?}").contains("warp cannot depend on id"), "{e:?}");
    }

    #[test]
    fn grain_follows_the_longest_side() {
        let s = scene("mat m : matte\n  color = gray(.5+.1*sin(grain.x))\nbox 20,3,4 m clean\nbox 4,30,5 m clean\nbox 4,3,30 m clean");
        for (i, along) in [Input::X, Input::Y, Input::Z].into_iter().enumerate() {
            let p = &s.items[i].materials[0].program;
            assert!([Input::X, Input::Y, Input::Z].into_iter().all(|a| p.reads(a) == (a == along)), "box {i}");
        }
    }

    /// Brightness of the top of what `line` makes at `n` points, `at` so far
    /// along its grain and across it, for a pixel that covers `foot` cm.
    fn top(line: &str, foot: f32, n: usize, at: impl Fn(usize) -> (f32, f32)) -> Vec<f32> {
        let s = scene(line);
        let m = &s.items[0].materials[0];
        let red = m.slots.iter().position(|s| *s == Slot::ColorR).unwrap();
        let out = m.program.eval(n, |i, k| match i {
            Input::X | Input::Wx => at(k).0,
            Input::Z | Input::Wz => at(k).1,
            Input::Y | Input::Wy => 1.5,
            Input::Ny | Input::Up => 1.0,
            Input::Foot => foot,
            Input::Id => 0.37,
            _ => 0.0,
        });
        out[red].clone()
    }

    /// The same along 40 cm across the grain, every half millimetre.
    fn across(line: &str, foot: f32) -> Vec<f32> {
        top(line, foot, 800, |k| (7.0, k as f32 * 0.05 - 20.0))
    }

    #[test]
    fn wood_has_something_to_see_at_every_size() {
        // Share of brightness by which neighbours differ, `step` half
        // millimetres apart.
        let differ = |c: &[f32], step: usize| {
            let mean = c.iter().sum::<f32>() / c.len() as f32;
            let part = |k: usize| c[k * step..(k + 1) * step].iter().sum::<f32>() / step as f32;
            let n = c.len() / step - 1;
            (0..n).map(|k| (part(k + 1) - part(k)).powi(2)).sum::<f32>().sqrt() / (n as f32).sqrt() / mean
        };
        // Boards of no width are as wide as the thing.
        for wood in ["oak", "walnut", "pine", "ash", "teak", "oak board 0"] {
            let c = across(&format!("box 90,3,60 {wood} clean"), 0.02);
            for (step, least) in [(1, 0.04), (4, 0.03), (20, 0.015)] {
                let much = differ(&c, step);
                assert!((least..0.4).contains(&much), "{wood}: {much:.3} at {} mm", step as f32 * 0.5);
            }
        }
    }

    #[test]
    fn a_year_has_no_outline() {
        // Along the grain, where a line that ends at once would be a step: how
        // much half a millimetre changes, in a hundred rows across many boards.
        for wood in ["oak", "ash", "pine"] {
            let at = |k: usize| ((k % 800) as f32 * 0.05 - 20.0, (k / 800) as f32 * 5.9 - 295.0);
            let c = top(&format!("box 900,3,600 {wood} pore 0 knot 0 clean"), 0.02, 100 * 800, at);
            let mut step: Vec<f32> = c.chunks(800).flat_map(|r| r.windows(2)).map(|w| (w[1] / w[0]).ln().abs()).collect();
            step.sort_by(f32::total_cmp);
            let much = step[step.len() - step.len() / 1000];
            assert!(much < 0.15, "{wood}: one step in a thousand is over {much:.3}");
        }
    }

    #[test]
    fn years_run_with_the_grain() {
        // Arches are long: with nothing but the years drawn, few of the places
        // where something changes have a line that crosses the grain at more
        // than one in five.
        for wood in ["oak", "ash", "pine"] {
            let line = format!("box 900,3,600 {wood} pore 0 knot 0 fibre 0 streak 0 vary 0 clean");
            let c = top(&line, 0.02, 3 * 8000, |k| {
                let (row, step) = (k / 3, 0.02);
                let (x, z) = ((row % 97) as f32 * 0.7, row as f32 * 0.07 - 280.0);
                [(x, z), (x + step, z), (x, z + step)][k % 3]
            });
            let slopes = c.chunks(3).map(|c| [c[1], c[2]].map(|v| (v / c[0]).ln().abs()));
            let seen: Vec<_> = slopes.filter(|[along, across]| along + across > 0.004).collect();
            let steep = seen.iter().filter(|[along, across]| *along > 0.2 * across).count();
            assert!(seen.len() > 2000 && steep * 12 < seen.len(), "{wood}: {steep} of {}", seen.len());
        }
    }

    #[test]
    fn a_film_may_have_an_oak_of_its_own() {
        // The floors of the library stay wood, though they are called oak.
        let s = scene("mat oak\n  color = rgb(.1,.7,.1)\nbox 9 oak\nbox 60,1,40 floorboards");
        assert_eq!(s.items.len(), 2);
    }

    #[test]
    fn floors_are_laid_in_boards_as_wide_as_asked() {
        // With nothing drawn on the wood, the seams are the darkest there is.
        for w in [13, 20] {
            let c = across(&format!("box 90,3,60 floorboards w {w} ring 0 pore 0 fibre 0 streak 0 clean"), 0.02);
            let mean = c.iter().sum::<f32>() / c.len() as f32;
            let mut seams: Vec<f32> = vec![];
            for (k, _) in c.iter().enumerate().filter(|(_, c)| **c < 0.6 * mean) {
                let at = k as f32 * 0.05;
                if seams.last().is_none_or(|s| at - s > 1.0) {
                    seams.push(at);
                }
            }
            assert!(seams.len() >= 2 && seams.windows(2).all(|s| (s[1] - s[0] - w as f32).abs() < 0.3), "{w}: {seams:?}");
        }
    }

    #[test]
    fn a_slow_bend_moves_a_pattern_and_costs_less() {
        let s = scene(
            "mat plain\n  color = gray(.5+.2*sfbm(p*3+2*sfbm(p*.05)))\n  bump = .01*sfbm(p*3+2*sfbm(p*.05))\n\
             mat spared\n  bend = slow(2*sfbm(p*.05))\n  color = gray(.5+.2*sfbm(p*3+bend))\n  bump = .01*sfbm(p*3+bend)\n\
             ball 1 plain clean\nball 1 spared clean",
        );
        let [a, b] = [0, 1].map(|i| &s.items[i].materials[0]);
        let color = |m: &Material| sampled(m, 200, 50.0, 0.05).1[0].clone();
        for (x, y) in color(a).iter().zip(color(b)) {
            assert!((x - y).abs() < 0.02, "{x} became {y}");
        }
        assert!(b.program.cost() < 0.9 * a.program.cost(), "{} and {} ns", b.program.cost(), a.program.cost());
    }

    /// The colour in the middle of what `line` makes, by the name of the
    /// material.
    fn color_of(src: &str, material: &str) -> V3 {
        let s = scene(src);
        let m = s.items.iter().flat_map(|i| i.materials.iter()).find(|m| m.name == material).unwrap_or_else(|| panic!("{src}: no {material}"));
        let c = m.program.eval(1, |_, _| 0.4);
        // What is at its default is left out.
        let of = |s: Slot| m.slots.iter().position(|o| *o == s).map_or(Slot::DEFAULTS[s as usize], |i| c[i][0]);
        v3(of(Slot::ColorR), of(Slot::ColorG), of(Slot::ColorB))
    }

    #[test]
    fn a_colour_that_is_asked_for_wins_over_the_lines_of_a_material() {
        let blue = "mat plain color=#888\n  rough = .5\nmat mine : plain\n  color = #00f\nmat half : plain\n  pale = color*.5\n  color = pale\n";
        let is = |line: &str, m: &str, c: V3| {
            let got = color_of(&format!("{blue}ball 3 {line} clean"), m);
            assert!((got - c).len() < 1e-3, "{line}: {got:?}");
        };
        is("mine", "mine", v3(0.0, 0.0, 1.0));
        is("mine #f00", "mine", v3(1.0, 0.0, 0.0));
        // What a material makes of a colour it still does.
        is("half #f00", "half", v3(0.5, 0.0, 0.0));
    }

    #[test]
    fn another_material_keeps_its_own_colour() {
        for thing in ["apple", "pen", "pencil", "coin", "cherry"] {
            let c = color_of(&format!("{thing} gold clean"), "gold");
            assert!(c.x > c.y && c.y > c.z && c.y > 0.5, "{thing} gold is {c:?}");
        }
    }

    #[test]
    fn a_colour_given_to_a_clear_body_is_that_of_its_inside() {
        let inside = |line: &str| {
            let s = scene(line);
            s.items[0].materials[0].interior.expect("a clear body").absorb
        };
        let (plain, blue) = (inside("ball 3 glass"), inside("ball 3 glass blue"));
        assert!(blue.x > plain.x + 0.1 && blue.x > 2.0 * blue.z, "{plain:?} {blue:?}");
    }

    #[test]
    fn a_treatment_does_not_see_what_a_material_calls_its_own() {
        // `n` and `t` are the normal and the time to a treatment.
        let src = |own: &str| format!("mat mine{own} : steel\n  rough = .3\nball 1 mine misted");
        let bumps = |own: &str| {
            let s = scene(&src(own));
            sampled(&s.items[0].materials[0], 64, 1.0, 0.0).1
        };
        assert!(bumps(" n=8 t=3") == bumps(""));
    }

    #[test]
    fn check_materials_skip_relief_and_shading_slots_but_keep_validation() {
        let film = Film::compile("ball 3 oak\nvoid").unwrap();
        let full = film.stage(0, Cache::default()).unwrap().scene(0).unwrap();
        let mut cache = Cache::default();
        cache.check = true;
        let check = film.stage(0, cache).unwrap().scene(0).unwrap();
        let (fm, cm) = (&full.items[0].materials[0], &check.items[0].materials[0]);
        assert!(fm.drives(Slot::ReliefX) && !cm.drives(Slot::ReliefX));
        assert!(fm.drives(Slot::Rough) && !cm.drives(Slot::Rough));
        assert!(cm.drives(Slot::ColorR));
        let bad = Film::compile("mat bad\n  bump = (1,2,3)\nball 3 bad\nvoid").unwrap();
        let mut cache = Cache::default();
        cache.check = true;
        assert!(bad.stage(0, cache).is_err());
        // Opaque library scenery materials need no shading program in check, while clear/lit ones keep theirs.
        let mut cache = Cache::default();
        cache.check = true;
        let b = crate::build::Builder::new(film.library(), &mut cache);
        let none = vec![];
        assert!(b.is_plain_scenery_mat("oak", &none) && b.is_plain_scenery_mat("floorboards", &none));
        assert!(!b.is_plain_scenery_mat("window", &none) && !b.is_plain_scenery_mat("lampshade", &none) && !b.is_plain_scenery_mat("_leaves", &none));
    }

    #[test]
    fn wood_pores_clamp_above_one_point_six() {
        let eval_rgb = |line: &str| {
            let s = scene(&format!("box 20,2,20 {line}"));
            let m = &s.items[0].materials[0];
            let (_, out) = sampled(m, 2000, 12.0, 0.0);
            let idx = |slot: Slot| m.slots.iter().position(|x| *x == slot).unwrap();
            let [r, g, b] = [Slot::ColorR, Slot::ColorG, Slot::ColorB].map(idx);
            (0..2000).map(|k| [out[r][k], out[g][k], out[b][k]]).collect::<Vec<_>>()
        };
        // Values above 1.6 match 1.6 identically and never push colour to zero/negative.
        let at16 = eval_rgb("oak pore 1.6");
        let at25 = eval_rgb("oak pore 2.5");
        let max_diff = at16.iter().zip(&at25).flat_map(|(a, b)| (0..3).map(move |i| (a[i] - b[i]).abs())).fold(0.0f32, f32::max);
        assert!(max_diff < 1e-6, "oak pore 2.5 differed from 1.6 by {max_diff}");
        for wood in ["wood", "oak", "ash", "walnut", "pine", "birch", "maple", "cherry", "mahogany", "teak", "ebony", "bamboo", "painted", "planks", "driftwood", "plywood", "floorboards"] {
            let rgb = eval_rgb(&format!("{wood} pore 2.5"));
            let min_ch = rgb.iter().flat_map(|c| c.iter().copied()).fold(f32::INFINITY, f32::min);
            assert!(min_ch > 1e-5, "{wood} pore 2.5 dropped to {min_ch}");
        }
    }

    #[test]
    fn worn_has_no_flat_craters_and_marks_edges() {
        let eval_curve = |mat: &str, curve: f32| {
            let s = scene(&format!("box 20,2,20 {mat}"));
            let m = &s.items[0].materials[0];
            let n = 4000usize;
            let out = m.program.eval(n, |i, k| {
                let mut r = Rng::new(k as u32 + 17);
                let (x, z) = (r.range(-10.0, 10.0), r.range(-10.0, 10.0));
                match i {
                    Input::X | Input::Wx | Input::U => x,
                    Input::Y | Input::Wy => 1.0,
                    Input::Z | Input::Wz | Input::V => z,
                    Input::Ny | Input::Up => 1.0,
                    Input::Ux | Input::Vz => 1.0,
                    Input::Foot => 0.005,
                    Input::Id => 0.37,
                    Input::Facing => 0.8,
                    Input::Curve => curve,
                    _ => 0.0,
                }
            });
            let get = |slot: Slot| m.slots.iter().position(|x| *x == slot).map(|i| &out[i]);
            let [r, g, b] = [Slot::ColorR, Slot::ColorG, Slot::ColorB].map(|s| get(s).unwrap());
            let min_luma = (0..n).map(|k| 0.3 * r[k] + 0.6 * g[k] + 0.1 * b[k]).fold(f32::INFINITY, f32::min);
            let [gx, gy, gz] = [Slot::ReliefX, Slot::ReliefY, Slot::ReliefZ].map(get);
            let max_slope = match (gx, gy, gz) {
                (Some(gx), Some(gy), Some(gz)) => (0..n).map(|k| gx[k].hypot(gz[k]).max(gy[k].abs())).fold(0.0f32, f32::max),
                _ => 0.0,
            };
            (min_luma, max_slope)
        };
        let (base_luma, _) = eval_curve("matte", 0.0);
        let (flat_luma, flat_slope) = eval_curve("matte worn", 0.0);
        let (edge_luma, edge_slope) = eval_curve("matte worn", 2.5);
        // Flat faces must not get dark circular crater pits or steep spot rims.
        assert!(flat_luma >= base_luma * 0.99, "flat worn darkened {flat_luma} < {base_luma}");
        assert!(flat_slope < 0.25, "flat worn had steep crater slope {flat_slope}");
        // Outward edges take real knocks (darkening and relief above flat wear).
        assert!(edge_luma < base_luma * 0.92, "edge worn lacked knocks: {edge_luma} vs {base_luma}");
        assert!(edge_slope > flat_slope * 1.1, "edge slope {edge_slope} not stronger than flat {flat_slope}");
    }
}
