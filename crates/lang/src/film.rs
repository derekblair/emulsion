//! Whole programs: definitions, shots, and the scene at any instant.

use crate::ast::*;
use crate::build::{is_taken, spoken, Builder, Cache, Library, Names, OWN, STAGE};
use crate::error::Error;
use crate::eval::{Clock, Env as EvalEnv, COLORS};
use crate::events::{Event, Story};
use crate::bodies::BODIES;
use crate::forms::FORMS;
use crate::group::{Group, Solid};
use crate::idiom;
use crate::idle::{hollow, idle};
use crate::lexicon::{self, may_be_off, Entry, File, Kind};
use crate::limits;
use crate::listed::{self, gathered, gathered_shown, Listed};
use crate::look::is_look;
use crate::must::{self, MomentView, Rule};
use crate::names::Named;
use crate::outlines;
use crate::parse::parse;
use crate::prims::PRIMS;
use crate::scenery::{self, Surroundings, Vantage};
use crate::sims::{Act, Air, Busy, Physics, MOUTH};
use crate::sound;
use crate::stage::{side, Fit, Subject};
use crate::survey::{self, is_judged_named, Adrift, Clash, Ground, Lamp, Lighting, Missed, Own, Picture, Sight, SWARM};
use crate::title;
use crate::traces;
use crate::view::{Rig, Site};
use crate::vista::{stir, Conditions, Viewpoint, Wind, Wish};
use crate::worked::WORKS;
use em_base::{hash, v3, Aabb, V3};
use em_field::Input;
use em_geo::Shape;
use em_scene::{Camera, Cue, Env, Flight, Item, Look, Scene, Sky, Stir, Title};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

mod cast;
mod plain;
mod things;
pub use cast::{Cast, CastThing};
pub use things::There;

pub use plain::Shapes;

/// The standard library, written in the language itself, and what its files
/// are about. Names that begin with `_` are of use only within it. A `static`,
/// since a constant would be in the program once for every part that reads it.
pub(crate) static STD: &[File] = &[
    (MATERIALS, include_str!("../std/materials.em")),
    (MATERIALS, include_str!("../std/fur.em")),
    ("traces", include_str!("../std/traces.em")),
    ("table", include_str!("../std/objects.em")),
    ("table", include_str!("../std/soft.em")),
    ("desk", include_str!("../std/desk.em")),
    ("desk", include_str!("../std/watch.em")),
    ("desk", include_str!("../std/hifi.em")),
    ("printed", include_str!("../std/print.em")),
    ("printed", include_str!("../std/papers.em")),
    ("parts", include_str!("../std/parts.em")),
    ("making", include_str!("../std/making.em")),
    ("food", include_str!("../std/food.em")),
    ("outdoors", include_str!("../std/nature.em")),
    ("outdoors", include_str!("../std/far.em")),
    ("flowers", include_str!("../std/flowers.em")),
    ("furniture", include_str!("../std/furniture.em")),
    ("places", include_str!("../std/sets.em")),
    ("places", include_str!("../std/venues.em")),
    ("light", include_str!("../std/lights.em")),
    ("look", include_str!("../std/looks.em")),
];
/// Where the materials are that suit anything; those elsewhere belong to one
/// thing.
pub(crate) const MATERIALS: &str = "materials";

/// Seconds that a shot may take: a frame at the least.
const SHOT: std::ops::RangeInclusive<f32> = 0.04..=3600.0;
/// Fraction of the frame interval during which the shutter is open.
const SHUTTER: f32 = 0.5;
/// White balance outdoors, kelvin. A photographer leaves the camera on
/// daylight: grass stays green, skies blue and sunsets orange. The moon is no
/// bluer than the sun, but nights are to us.
const DAYLIGHT: f32 = 5400.0;
const MOONLIGHT: f32 = 3900.0;

pub struct Film {
    pub w: usize,
    pub h: usize,
    pub fps: f32,
    pub shots: Vec<Shot>,
    lib: Library,
}

pub struct Shot {
    pub dur: f32,
    /// Scene time at which the shot begins.
    pub start: f32,
    /// Seconds in which the picture comes out of black, and goes back to it.
    pub fade: [f32; 2],
    /// Whether it shows light on its way, and where that is written.
    flight: Option<(Flight, Span)>,
    /// Statements outside any shot, present in all of them.
    common: Vec<Stmt>,
    /// Lettering on black by itself: nothing of the scene shows.
    pub card: bool,
    body: Vec<Stmt>,
    /// Author-written `must` rules checked by `em check`; never alters rendered pictures.
    rules: Vec<Rule>,
}

impl Default for Shot {
    fn default() -> Shot {
        Shot { dur: 4.0, start: 0.0, fade: [0.0; 2], flight: None, card: false, common: vec![], body: vec![], rules: vec![] }
    }
}

impl Shot {
    /// Does it show light on its way?
    pub fn flies(&self) -> bool {
        self.flight.is_some()
    }

    /// Bring in the statements outside any shot. A value that the shot sets
    /// itself takes the place of the film's: `glow = 900` in the shot lights
    /// the lamps that say `glow` everywhere.
    fn join(&mut self, common: &[Stmt]) {
        let own = |name: &str| {
            self.body.iter().find_map(|s| match &s.kind {
                StmtKind::Let(n, _) if n == name => Some(s.clone()),
                _ => None,
            })
        };
        let seen = |s: &Stmt| match &s.kind {
            StmtKind::Let(n, _) => own(n).unwrap_or_else(|| s.clone()),
            _ => s.clone(),
        };
        self.common = common.iter().map(seen).collect();
    }
}

/// Remove the `fade` lines from a block and add up their seconds: out of
/// black, into black.
fn take_fades(body: &mut Vec<Stmt>, errors: &mut Vec<Error>) -> [f32; 2] {
    let mut fade = [0.0; 2];
    body.retain(|s| {
        let StmtKind::Cmd(c) = &s.kind else { return true };
        if c.head != "fade" {
            return true;
        }
        let mut way = 1;
        let mut wrong = |span| errors.push(Error::new(span, "fade is written: fade in 1s, fade out 2s"));
        if c.args.is_empty() {
            wrong(s.span);
        }
        for (i, a) in c.args.iter().enumerate() {
            let next = c.args.get(i + 1).map(|a| &a.e);
            match &a.e {
                Expr::Name(n) if n == "in" || n == "out" => {
                    way = (n == "out") as usize;
                    if !matches!(next, Some(Expr::Num(..))) {
                        fade[way] = 1.0;
                    }
                }
                Expr::Num(v, _) => fade[way] = *v,
                _ => wrong(a.span),
            }
        }
        false
    });
    fade
}

/// Fewest nanoseconds that a second may show, and most: in the ones light goes a
/// third of a thousandth of a millimetre, in the others 30,000 km.
const PACE: std::ops::RangeInclusive<f32> = 1e-6..=1e8;

/// What a `flight` line says, or where it goes wrong and how.
fn flight(c: &Cmd, span: Span) -> Result<Flight, Error> {
    let (mut pace, mut off, mut after) = (None, None, None);
    let mut args = c.args.iter();
    while let Some(a) = args.next() {
        let wrong = |msg: &str| Err(Error::new(a.span, msg));
        match &a.e {
            Expr::Name(n) if n == "off" || n == "on" => match off.replace(n == "off") {
                Some(before) if before != (n == "off") => return wrong("in one shot the lamps go on or off, not both"),
                _ => {}
            },
            Expr::Name(n) if n == "after" => match args.next().map(|a| &a.e) {
                Some(Expr::Num(t, Unit::Time)) if after.replace(*t).is_none() => {}
                Some(Expr::Num(_, Unit::Time)) => return wrong("the lamps can go on or off only once in a shot"),
                _ => return wrong("after takes the time in the shot at which the lamps go on or off: flight 1ns off after 4s"),
            },
            Expr::Num(t, Unit::Time) if PACE.contains(&(t * 1e9)) => {
                if pace.replace(t * 1e9).is_some() {
                    return wrong("flight takes one time only, which one second shows; when the lamps go on or off is told by after: flight 1ns off after 4s");
                }
            }
            Expr::Num(_, Unit::Time) => return wrong("one second can show from .000001ns to 100ms of light on its way, as in flight 1ns"),
            _ => return wrong("flight is written: flight 1ns, or flight 1ns off after 4s"),
        }
    }
    let pace = pace.ok_or(Error::new(span, "flight takes the time that one second shows: flight 1ns"))?;
    Ok(Flight { pace, after: after.unwrap_or(0.0), off: off == Some(true) })
}

/// Remove the `flight` lines from a block. The last one counts.
fn take_flight(body: &mut Vec<Stmt>, errors: &mut Vec<Error>) -> Option<(Flight, Span)> {
    let mut last = None;
    body.retain(|s| {
        let StmtKind::Cmd(c) = &s.kind else { return true };
        if c.head != "flight" {
            return true;
        }
        match flight(c, s.span) {
            Ok(f) => last = Some((f, s.span)),
            Err(e) => errors.push(e),
        }
        false
    });
    last
}

/// Parts of objects that a statement about the picture speaks of:
/// `camera on watch.balance`.
fn parts_seen(s: &Stmt) -> Vec<String> {
    let part = |a: &Arg| match &a.e {
        Expr::Member(_, part) => Some(part.clone()),
        _ => None,
    };
    match &s.kind {
        StmtKind::Cmd(c) if STAGE.contains(&c.head.as_str()) => c.args.iter().filter_map(part).collect(),
        _ => vec![],
    }
}

type Fallible<T> = std::result::Result<T, Vec<Error>>;

impl Film {
    pub fn compile(src: &str) -> Fallible<Film> {
        let mut f = Film { w: 1920, h: 1080, fps: 24.0, shots: vec![], lib: Library::default() };
        let mut common = vec![];
        let mut errors = vec![];
        // Titles waiting for the shot they lie over.
        let mut waiting = vec![];
        for s in idiom::canonical(parse(src, 0)?, &f.lib) {
            let c = match &s.kind {
                StmtKind::Def(d) if d.role == Role::Object && !is_look(d) && is_taken(&d.name) => {
                    errors.push(Error::new(d.span, format!("{} is a word of the language itself: give your own thing another name", d.name)));
                    continue;
                }
                _ if f.define(&s) => continue,
                StmtKind::Cmd(c) => c,
                _ => {
                    common.push(s);
                    continue;
                }
            };
            match c.head.as_str() {
                "film" => {
                    for a in &c.args {
                        match &a.e {
                            Expr::Tuple(v) => match v[..] {
                                [Expr::Num(w, _), Expr::Num(h, _)] => (f.w, f.h) = (w as usize & !1, h as usize & !1),
                                _ => errors.push(Error::new(a.span, "film takes a size like 1920x1080")),
                            },
                            // A bare number is a rate too, unless it can only be a shape.
                            Expr::Num(r, unit) if *unit == Unit::Rate || *r > 5.0 => {
                                if limits::RATE.contains(r) {
                                    f.fps = *r;
                                } else {
                                    let msg = format!("a film has {} to {} pictures a second, not {r}: film 24fps", limits::RATE.start(), limits::RATE.end());
                                    errors.push(Error::new(a.span, msg));
                                }
                            }
                            // `film 2.39` keeps the width and sets the shape. A
                            // height that comes out whole may be a hair short.
                            Expr::Num(r, Unit::None | Unit::Clock) => f.h = (f.w as f32 / r + 0.01) as usize & !1,
                            _ => errors.push(Error::new(a.span, "film takes a size and a rate: film 1920x1080 24fps")),
                        }
                    }
                    if ![f.w, f.h].iter().all(|side| limits::SIDE.contains(side)) {
                        let msg = format!("each side of a film has {} to {} pixels: film 1920x1080", limits::SIDE.start(), limits::SIDE.end());
                        errors.push(Error::new(s.span, msg));
                    }
                }
                "shot" => {
                    let mut shot = Shot { body: c.body.clone(), ..Shot::default() };
                    let (mut from, mut length) = (false, None);
                    for a in &c.args {
                        match &a.e {
                            Expr::Num(d, _) if from => shot.start = *d,
                            Expr::Num(d, _) if !SHOT.contains(d) => errors.push(Error::new(a.span, format!("a shot takes from {} to {} seconds, not {d}", SHOT.start(), SHOT.end()))),
                            Expr::Num(d, _) => match length.replace(*d) {
                                None => shot.dur = *d,
                                Some(one) => errors.push(Error::new(a.span, format!("two lengths for one shot: {one}s and {d}s; a lens is written 85mm"))),
                            },
                            Expr::Name(n) if n == "from" => from = true,
                            _ => errors.push(Error::new(a.span, "shot takes a length: shot 4s, or shot 4s from 10s")),
                        }
                    }
                    shot.fade = take_fades(&mut shot.body, &mut errors);
                    shot.flight = take_flight(&mut shot.body, &mut errors);
                    shot.rules = must::take_rules(&mut shot.body, false, &mut errors);
                    shot.body.append(&mut waiting);
                    f.shots.push(shot);
                }
                "title" => match title::card(c) {
                    Some((dur, c)) => {
                        let body = vec![Stmt { kind: StmtKind::Cmd(c), ..s }];
                        f.shots.push(Shot { dur, card: true, body, ..Shot::default() });
                    }
                    None => waiting.push(s),
                },
                _ => common.push(s),
            }
        }
        let [open, close] = take_fades(&mut common, &mut errors);
        let flight = take_flight(&mut common, &mut errors);
        let film_rules = must::take_rules(&mut common, true, &mut errors);
        let only_cards = f.shots.iter().all(|s| s.card);
        if only_cards && (f.shots.is_empty() || !common.is_empty()) {
            f.shots.push(Shot::default());
        }
        let seen: Vec<_> = f.shots.iter().filter(|s| !s.card).map(|s| &s.body[..]).collect();
        errors.extend(idle(&common, &seen, |w| f.lib.sets.contains_key(w)));
        f.shots.iter_mut().for_each(|s| s.join(&common));
        f.shots.iter_mut().filter(|s| !s.card).for_each(|s| s.flight = s.flight.or(flight));
        for rule in film_rules {
            match rule.at {
                None => f.shots.iter_mut().filter(|s| !s.card).for_each(|s| s.rules.push(rule.clone())),
                Some(t) => {
                    let target = (0..f.shots.len())
                        .find(|&i| !f.shots[i].card && t >= f.before(i) - 1e-3 && t <= f.before(i + 1) + 1e-3)
                        .or_else(|| (0..f.shots.len()).rposition(|i| !f.shots[i].card));
                    if let Some(i) = target {
                        let local = t - f.before(i);
                        f.shots[i].rules.push(rule.with_local_time(Some(local)));
                    }
                }
            }
        }
        let first = f.shots.iter().position(|s| !s.card).unwrap_or(0);
        let last = f.shots.iter().rposition(|s| !s.card).unwrap_or(0);
        f.shots[last].body.append(&mut waiting);
        // Fades outside any shot open and close the film: the cards at its
        // ends, and the picture next to them.
        f.shots[..=first].iter_mut().for_each(|s| s.fade[0] += open);
        f.shots[last..].iter_mut().for_each(|s| s.fade[1] += close);
        let all = f.shots.iter().flat_map(|s| s.common.iter().chain(&s.body));
        f.lib.sought = all.flat_map(parts_seen).chain([MOUTH.to_string()]).collect();
        if errors.is_empty() {
            Ok(f)
        } else {
            Err(errors)
        }
    }

    fn define(&mut self, s: &Stmt) -> bool {
        match &s.kind {
            StmtKind::Def(d) if is_look(d) => self.lib.looks.add(d),
            StmtKind::Def(d) if d.role == Role::Place => self.lib.sets.add(d),
            StmtKind::Def(d) if d.role == Role::Fixture => self.lib.fixtures.add(d),
            StmtKind::Def(d) => self.lib.defs.add(d),
            StmtKind::Mat(d) => self.lib.mats.add(d),
            StmtKind::Mod(d) => self.lib.mods.add(d),
            _ => return false,
        }
        true
    }

    /// What an author can ask for, by subject.
    pub fn words(&self) -> Vec<(&'static str, Vec<&str>)> {
        let [things, mats, mods, looks, places, fixtures] = self.vocabulary();
        let l = &self.lib;
        let at: HashMap<&str, Span> = l.defs.entries().collect();
        let about = |n: &str| (at[n].file as usize).checked_sub(1).map_or("", |i| STD[i].0);
        let mut all: Vec<(&str, Vec<&str>)> = vec![];
        for subject in ["table", "food", "desk", "printed", "furniture", "flowers", "outdoors", "parts", "making", "traces"] {
            all.push((subject, things.iter().copied().filter(|n| !n.starts_with('_') && about(n) == subject).collect()));
        }
        // What the land can be is said to `ground`.
        let land = l.defs["ground"].params.iter().filter(|p| p.default.as_ref().is_some_and(may_be_off)).map(|p| p.name.as_str()).collect();
        let own = |n: &&str| !n.starts_with('_');
        let colors = COLORS.iter().map(|c| c.0).collect();
        all.extend([("ground", land), (MATERIALS, mats.into_iter().filter(own).collect()), ("colours", colors), ("treatments", mods.into_iter().filter(own).collect())]);
        let shapes = PRIMS.iter().chain(FORMS).chain(BODIES).map(|p| p.name).chain(WORKS.iter().map(|w| w.0)).collect();
        all.extend([("places", places), ("light", fixtures), ("look", looks), ("shapes", shapes), ("of the language itself", spoken())]);
        all
    }

    /// The subject by which the library has a word of one of these kinds, the first of them that
    /// there is; none if the film itself says what it is.
    pub fn subject(&self, kinds: &[Kind], word: &str) -> Option<&'static str> {
        let file = kinds.iter().find_map(|k| lexicon::file(&self.lib, *k, word))?;
        file.checked_sub(1).map(|i| STD[i].0)
    }

    /// Where a word is understood that is only another name for something, and
    /// as what.
    pub fn understood(&self, word: &str) -> Vec<(String, String)> {
        idiom::understood(word)
    }

    /// Every meaning of a word of the library, from its definition.
    pub fn explain(&self, word: &str) -> Vec<Entry> {
        lexicon::explain(&self.lib, STD, word)
    }

    /// The material that one of the library is a kind of, if it is.
    pub fn origin(&self, material: &str) -> Option<&str> {
        lexicon::origin(&self.lib, material)
    }

    /// Words of the library that may have been meant by one that is not in it.
    pub fn like(&self, word: &str) -> Vec<&str> {
        lexicon::like(&self.lib, STD, word)
    }

    pub(crate) fn library(&self) -> &Library {
        &self.lib
    }

    /// What there is in the first shot, as it is before anything moves.
    #[cfg(test)]
    pub(crate) fn things(&self) -> Group {
        lay_out(self, 0, &mut Cache::default(), self.shots[0].start).1.all
    }

    /// All names in the library: objects, materials, treatments, looks, places
    /// and fixtures.
    pub fn vocabulary(&self) -> [Vec<&str>; 6] {
        let l = &self.lib;
        [&l.defs, &l.mats, &l.mods, &l.looks, &l.sets, &l.fixtures].map(|m| {
            let mut names: Vec<_> = m.keys().collect();
            names.sort();
            names
        })
    }

    /// Is there nothing in it, neither things nor a place nor letters?
    pub fn is_blank(&self) -> bool {
        self.shots.iter().all(|s| !s.card && s.common.is_empty() && s.body.is_empty())
    }

    pub fn frames(&self, shot: usize) -> usize {
        (self.shots[shot].dur * self.fps).round().max(1.0) as usize
    }

    /// Seconds of the film gone by when a shot begins; of all shots, how long
    /// it is.
    pub fn before(&self, shot: usize) -> f32 {
        self.shots[..shot].iter().map(|s| s.dur).sum()
    }

    /// Seconds in which the film as a whole opens and closes.
    pub fn fades(&self) -> [f32; 2] {
        [self.shots[0].fade[0], self.shots[self.shots.len() - 1].fade[1]]
    }

    /// Brightness left by the fades of a shot, 0 to 1.
    pub fn fade(&self, shot: usize, frame: usize) -> f32 {
        let [open, close] = self.shots[shot].fade.map(|s| s * self.fps);
        let rest = (self.frames(shot) - 1).saturating_sub(frame);
        let ease = |k: usize, over: f32| {
            let u = if over > 0.0 { (k as f32 / over).min(1.0) } else { 1.0 };
            u * u * (3.0 - 2.0 * u)
        };
        ease(frame, open) * ease(rest, close)
    }

    /// Everything wrong with the film, in reading order.
    pub fn proofread(&self) -> Vec<Error> {
        self.proofread_shots(0..self.shots.len())
    }

    /// Everything wrong with one shot, in reading order.
    pub fn proofread_shot(&self, shot: usize) -> Vec<Error> {
        self.proofread_shots(shot..shot + 1)
    }

    /// Whether `shot` uses heavy author-written commands (`solid`, `cover`, `drape`)
    /// worth proofreading before staging so mistakes fail fast without slowing other films.
    pub fn proofread_first(&self, shot: usize) -> bool {
        let mut seen = HashSet::new();
        self.has_heavy(&self.shots[shot].common, &mut seen) || self.has_heavy(&self.shots[shot].body, &mut seen)
    }

    fn has_heavy<'a>(&'a self, stmts: &'a [Stmt], seen: &mut HashSet<&'a str>) -> bool {
        for s in stmts {
            match &s.kind {
                StmtKind::Cmd(c) => {
                    if matches!(c.head.as_str(), "cover" | "solid" | "drape") {
                        return true;
                    }
                    let mut check_def = |name: &'a str| -> bool {
                        if let Some(d) = self.lib.defs.get(name).filter(|d| d.span.file == OWN) {
                            if seen.insert(name) && self.has_heavy(&d.body, seen) {
                                return true;
                            }
                        }
                        false
                    };
                    if check_def(&c.head)
                        || c.args.iter().any(|a| matches!(&a.e, Expr::Name(n) if check_def(n)))
                        || self.has_heavy(&c.body, seen)
                    {
                        return true;
                    }
                }
                StmtKind::For(_, _, body) => {
                    if self.has_heavy(body, seen) {
                        return true;
                    }
                }
                StmtKind::If(_, then, else_) => {
                    if self.has_heavy(then, seen) || self.has_heavy(else_, seen) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn proofread_shots(&self, shots: std::ops::Range<usize>) -> Vec<Error> {
        let mut cache = Cache::default();
        cache.check = true;
        cache.proof = true;
        let mut all: Vec<Error> = vec![];
        for i in shots {
            let shot = &self.shots[i];
            cache.new_shot();
            let (mut b, mut m) = lay_out(self, i, &mut cache, shot.start);
            let camera = m.camera();
            b.attempt(|b| b.view(&camera, &m.names));
            b.attempt(|b| b.air(&m.air, m.setting().is_some()));
            b.attempt(|b| b.wind(&m.air));
            for (c, at) in &m.lights {
                let subject = Subject::new((V3::ZERO, 10.0), None, None);
                b.attempt(|b| b.light(c, *at, &subject, None, None, &m.names));
            }
            if let Some((c, at)) = &m.place {
                b.attempt(|b| b.raise(c, *at, &Aabb::EMPTY));
            }
            b.titles(&m.titles, 0.0, 1.0);
            // Shots share lines, and clouds, mist and plants all ask for the wind.
            for e in b.errors {
                if !all.contains(&e) {
                    all.push(e);
                }
            }
        }
        all.sort_by_key(|e| (e.span.file, e.span.line, e.span.col));
        all
    }

    /// Prepare a shot: play out its physics, lay it out at its first instant,
    /// solve the camera and build the place around it.
    pub fn stage(&self, shot: usize, mut cache: Cache) -> Fallible<Stage<'_>> {
        cache.new_shot();
        let (physics, laid) = rehearse(self, shot, &mut cache)?;
        self.set_up(shot, physics, cache, Some(laid))
    }

    /// The same once it is known what the physics do.
    fn set_up(&self, shot: usize, physics: Physics, mut cache: Cache, laid: Option<Laid>) -> Fallible<Stage<'_>> {
        let Shot { start, dur, .. } = self.shots[shot];
        let (mut b, mut m) = match laid {
            Some(laid) => {
                let mut b = Builder::new(&self.lib, &mut cache);
                b.env = laid.env;
                b.standing = laid.standing;
                b.things = laid.things;
                b.rounds = laid.rounds;
                b.refused = laid.refused;
                b.busy = laid.busy;
                b.flies = laid.flies;
                (b, laid.moment)
            }
            None => lay_out(self, shot, &mut cache, start),
        };
        let has_sims = !m.all.sims.is_empty();
        let script = if has_sims { m.names.clone() } else { Names::new() };
        physics.perform(start, None, &mut m.all, &mut m.names);
        let mut things = m.things();
        let place = m.setting();
        let mut set = None;
        if let Some((c, at)) = place {
            set = Some(b.raise(&c, at, &things).map_err(|e| vec![e])?);
        }
        let mut camera = m.camera();
        if self.shots[shot].flies() {
            // A few nanoseconds are too short even for a hand to tremble.
            camera.args.insert(0, Arg { e: Expr::Name("still".into()), span: Span::default() });
        }
        let others = std::mem::replace(&mut b.env.timed, false);
        let view = b.view(&camera, &m.names).map_err(|e| b.errors.push(e));
        let timed = std::mem::replace(&mut b.env.timed, others);
        let sky = b.air(&m.air, m.setting().is_some()).map_err(|e| b.errors.push(e));
        let aspect = self.w as f32 / self.h as f32;
        b.titles(&m.titles, 0.0, aspect);
        checked(&mut b)?;
        let (Ok(view), Ok((sky, haze))) = (view, sky) else { unreachable!("errors were reported") };
        if things.is_empty() && set.is_some() {
            // Only a place: show the middle of it.
            things = Aabb::new(v3(-90.0, 0.0, -60.0), v3(90.0, 130.0, 60.0));
        }
        let room = set.as_ref().map_or(Aabb::new(V3::splat(-1e7), V3::splat(1e7)), |s| s.inside());
        let rig = Rig::new(view, aspect, dur, &Site { names: &m.names, things, room });
        let (center, reach) = rig.interest(&m.names);
        let subject = Subject::new((center, reach), set.as_ref().and_then(|s| s.lux), sky.as_ref());
        let walls = set.as_ref().map(|s| s.walls());
        let (mut lamps, mut fits) = (Group::default(), vec![]);
        for (i, (c, at)) in m.lights.iter().enumerate() {
            b.env.seed = lamp_seed(i);
            let (g, fit) = b.light(c, *at, &subject, None, walls.as_deref(), &m.names).map_err(|e| vec![e])?;
            lamps.append(&g, i as u64);
            fits.push(fit);
        }
        let camera = timed.then_some((camera, things));
        let mut path = vec![];
        for t in (0..=8).map(|k| dur * k as f32 / 8.0) {
            b.env.clock.t = start + t;
            path.push((t, rehung(&mut b, &rig, &camera, &m.names).map_err(|e| vec![e])?));
        }
        let views: Vec<Camera> = path.iter().step_by(4).map(|(t, r)| r.camera(*t, r, *t, [V3::ZERO; 2])).collect();
        let viewpoint = Viewpoint::new(path.iter().map(|(t, r)| r.pose(*t)), aspect, haze.as_ref(), b.cache.grain.point);
        let real = b.cache.coarse;
        let check = b.cache.check && !self.shots[shot].flies();
        let place = set.map(|set| Vantage { center, room, reach, views: views.clone(), real, check }.divide(set, sky, &lamps));
        // While light is on its way, no leaf gets anywhere: there is no wind.
        let windy = place.is_none() && !self.shots[shot].flies();
        let breeze = windy.then(|| b.wind(&m.air).unwrap_or_default());
        let sea = m.all.vistas.iter().any(|v| matches!(&v.wish, Wish::Sea(s) if s.is_open()));
        let air = sound::air(breeze.as_ref(), sea);
        let heard = m.all.sounds.iter().chain(place.iter().flat_map(|p| &p.near.sounds));
        let written = heard.map(|c| rig.hear(c)).collect();
        let titled = !m.titles.is_empty();
        let acts = if has_sims { OnceCell::new() } else { OnceCell::from(vec![]) };
        let shared = m.shared;
        let (first, silent) = (m.names, m.silent);
        Ok(Stage { film: self, shot, written, air, silent, cache, rig, views, camera, viewpoint, breeze, physics, has_sims, acts, place, subject, fits, script, shared, first, titled })
    }
}

/// What the statements of a shot add up to at one instant.
#[derive(Default)]
struct Moment {
    all: Group,
    names: Names,
    /// How many of the names are those of the film as a whole; the others
    /// belong to the shot.
    shared: usize,
    camera: Option<Cmd>,
    lights: Vec<(Cmd, Span)>,
    air: Vec<(Cmd, Span)>,
    /// It has a sky over it, not a roof, unless it names a place.
    outdoors: bool,
    /// The set it plays in.
    place: Option<(Cmd, Span)>,
    look: Look,
    /// Whether that changes with time, apart from anything else.
    fades: bool,
    titles: Vec<(Cmd, Span)>,
    /// Only the sounds it asks for are heard.
    silent: bool,
}

impl Moment {
    /// Extent of everything that is not scenery.
    fn things(&self) -> Aabb {
        self.names.values().filter(|n| !n.solid.group.set).fold(Aabb::EMPTY, |a, n| a.union(&n.bounds()))
    }

    /// The place asked for, or the one that suits what there is.
    fn setting(&self) -> Option<(Cmd, Span)> {
        let usual = || scenery::usual(self.outdoors, !self.lights.is_empty(), &self.things());
        self.place.clone().or_else(|| usual().map(|c| (c, Span::default())))
    }

    /// The camera statement; without one everything is shown.
    fn camera(&mut self) -> Cmd {
        self.camera.take().unwrap_or(Cmd { head: "camera".into(), args: vec![], body: vec![], bind: None })
    }
}

/// Everything laid out at a shot's first instant, carried from `rehearse` to `set_up`
/// so the first instant is not laid out twice.
struct Laid {
    moment: Moment,
    env: EvalEnv,
    standing: Vec<Aabb>,
    things: usize,
    rounds: usize,
    refused: usize,
    busy: Busy,
    flies: bool,
}

/// Everything at one instant of a shot.
struct Instant {
    scene: Scene,
    /// Whether the time counts for anything but how the picture is developed.
    timed: bool,
    fades: bool,
    has_vistas: bool,
    wind: Wind,
    names: Names,
    rig: Rig,
}

/// A shot described rather than rendered.
pub struct Survey {
    pub sights: Vec<Sight>,
    /// Whether anything was made that could be missed: land and sea are not
    /// things.
    pub things: bool,
    /// The same at the end of the shot.
    pub later: Vec<Sight>,
    /// What does not get into the picture at any time.
    pub missed: Vec<Missed>,
    pub lighting: Lighting,
    /// Whether that stays the same through all of the shot.
    pub steady: bool,
    pub events: Vec<Event>,
    /// Objects that cut through each other.
    pub collisions: Vec<Clash>,
    /// Objects in the picture that hang in the air or are in the floor.
    pub adrift: Vec<Adrift>,
    /// Objects whose outlines run along each other in the picture.
    pub touching: Vec<(String, String)>,
    /// Objects the camera is in or under when the shot begins.
    pub buried_in: Vec<String>,
    /// The film itself says at which point the camera looks, and not at which
    /// of its things.
    pub aimed: bool,
    /// The lens that would show as much as was asked for, if the walls keep
    /// the camera from stepping back.
    pub cramped: Option<f32>,
    /// Author `must` rules kept and broken in this shot.
    pub rules_kept: usize,
    pub rules_broken: Vec<String>,
    pub scene: Scene,
}

impl Survey {
    /// How that to which something happens looks at the end of the shot.
    pub fn seen(&self, e: &Event) -> Option<&Sight> {
        self.later.iter().find(|s| s.name == e.name)
    }
}

/// One moment for whoever describes it instead of filming it: the camera is in
/// its place, and what has been dropped is where it is just then.
struct Still {
    scene: Scene,
    names: Names,
    /// What there is to be looked at, every object by itself. Of what is yet to
    /// be dropped there is only the name.
    things: Vec<Listed>,
}

impl Still {
    /// Whether the camera sees in it just what it sees in the `other`.
    fn shows_what(&self, other: &Still) -> bool {
        self.scene.rests(&other.scene)
            && self.scene.camera == other.scene.camera
            && self.things.len() == other.things.len()
            && self.things.iter().zip(&other.things).all(|(a, b)| a.rests(b))
    }
}

/// One moment of a shot.
pub struct Glimpse {
    /// What is in the picture, largest first, things on their way down too.
    pub sights: Vec<Sight>,
    /// Where the camera is.
    pub eye: V3,
    pub outdoors: bool,
    /// Whether the sun is up, be it behind clouds or walls.
    pub daylight: bool,
}

/// One shot, ready to produce scenes.
pub struct Stage<'a> {
    film: &'a Film,
    shot: usize,
    pub cache: Cache,
    /// The sounds the film asks for, as heard from the camera's first
    /// position, and whether there are to be no others.
    written: Vec<Cue>,
    silent: bool,
    /// What the place sounds like when nothing happens.
    air: Vec<Cue>,
    rig: Rig,
    /// Camera poses at the start, middle and end of the shot.
    views: Vec<Camera>,
    /// The camera statement, if what it says changes during the shot, and the
    /// extent of everything it could show.
    camera: Option<(Cmd, Aabb)>,
    /// What the camera does, for scenery to suit it.
    viewpoint: Viewpoint,
    /// The wind, out of doors.
    breeze: Option<Wind>,
    physics: Physics,
    has_sims: bool,
    /// What the simulations do, once somebody has asked for it.
    acts: OnceCell<Vec<Act>>,
    /// The set around the subject; none out of doors.
    place: Option<Surroundings>,
    /// What the lights are set up around, and how each of them was fitted.
    subject: Subject,
    fits: Vec<Fit>,
    /// Every object as it was written, before physics takes over, and how many
    /// of them come before those that the shot itself makes.
    script: Names,
    shared: usize,
    /// Every object as it is at the start of the shot.
    first: Names,
    titled: bool,
}

/// The same light looks the same whenever it is built.
fn lamp_seed(i: usize) -> u64 {
    hash::combine64(3, i as u64)
}

fn trim_sec(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn is_sky(c: &Cmd) -> bool {
    matches!(c.head.as_str(), "sun" | "moon" | "sky")
}

/// Run all statements of a shot at scene time `t`.
fn lay_out<'c>(film: &'c Film, shot: usize, cache: &'c mut Cache, t: f32) -> (Builder<'c>, Moment) {
    cache.new_instant(t);
    let mut b = Builder::new(&film.lib, cache);
    b.errors.extend(hollow(&film.lib));
    b.env.clock = Clock { t, dur: film.shots[shot].dur };
    // Of all shots together, as they share what they have in common.
    b.flies = film.shots.iter().any(Shot::flies);
    let mut m = Moment::default();
    b.env.seed = 1;
    m.all = b.block(&film.shots[shot].common, None, &mut m.names);
    m.shared = m.names.values().count();
    let common = b.deferred.len();
    // The same words make the same things in every shot.
    b.env.seed = 2;
    let own = b.block(&film.shots[shot].body, None, &mut m.names);
    m.all.append(&own, 0);
    for (i, (c, at)) in std::mem::take(&mut b.deferred).into_iter().enumerate() {
        // Things that all shots share stay where they are when one of these
        // has the sun lower: it shines in at the window.
        m.outdoors |= is_sky(&c) && (i < common || m.shared == 0);
        match c.head.as_str() {
            "camera" => m.camera = Some(c),
            "light" => m.lights.push((c, at)),
            "sun" | "moon" | "sky" | "haze" | "wind" => m.air.push((c, at)),
            "look" => {
                let others = std::mem::take(&mut b.env.timed);
                if let Err(e) = b.look(&c, &mut m.look) {
                    b.errors.push(e);
                }
                m.fades |= std::mem::replace(&mut b.env.timed, others);
            }
            "title" => m.titles.push((c, at)),
            "sound" => m.silent = true,
            w if b.is_set(w) => m.place = Some((c, at)),
            _ => {}
        }
    }
    if m.all.ground(0.0, 0.0).is_some() && !m.air.iter().any(|a| is_sky(&a.0)) {
        // Land lies under some sky.
        let sky = Cmd { head: "sky".into(), args: vec![], body: vec![], bind: None };
        m.air.push((sky, Span::default()));
    }
    m.outdoors |= m.all.ground(0.0, 0.0).is_some();
    m.names.name_parts();
    (b, m)
}

/// The camera as its statement has it at the builder's time.
fn rehung(b: &mut Builder, rig: &Rig, camera: &Option<(Cmd, Aabb)>, names: &Names) -> crate::error::Result<Rig> {
    Ok(match camera {
        Some((c, things)) => rig.with(b.view(c, names)?, names, *things),
        None => rig.clone(),
    })
}

/// Fail with what went wrong so far, in reading order.
fn checked(b: &mut Builder) -> Fallible<()> {
    let mut e = std::mem::take(&mut b.errors);
    e.sort_by_key(|e| (e.span.file, e.span.line, e.span.col));
    if e.is_empty() { Ok(()) } else { Err(e) }
}

/// Play out whatever moves by physics in a shot, returning the laid-out first instant.
fn rehearse(film: &Film, shot: usize, cache: &mut Cache) -> Fallible<(Physics, Laid)> {
    let Shot { start, dur, .. } = film.shots[shot];
    let mut bakes = std::mem::take(&mut cache.bakes);
    let coarse = cache.coarse;
    let (mut b, first) = lay_out(film, shot, cache, start);
    let wind = b.wind(&first.air).unwrap_or_default();
    checked(&mut b)?;
    let timed = b.env.timed || first.fades;
    let laid = Laid {
        moment: first,
        env: std::mem::take(&mut b.env),
        standing: std::mem::take(&mut b.standing),
        things: b.things,
        rounds: b.rounds,
        refused: b.refused,
        busy: std::mem::take(&mut b.busy),
        flies: b.flies,
    };
    let air = Air { wind, indoors: laid.moment.setting().is_some() };
    let physics = Physics::new(&laid.moment.all, timed, start + dur, air, &mut bakes, |t| {
        let (mut b, m) = lay_out(film, shot, cache, t);
        checked(&mut b)?;
        Ok(m.all)
    });
    cache.bakes = bakes;
    // A sketch shows neither steam nor smoke, and they take long to work out.
    physics.map(|p| (if coarse { p.clear() } else { p }, laid))
}

/// Let `items` move to where they are in `later`, the end of the exposure.
fn expose(items: &mut [Item], later: &[Item]) {
    // Objects keep their identity, so the two instants pair up by id.
    let alike = items.len() == later.len() && items.iter().zip(later).all(|(x, y)| x.id == y.id);
    let places: HashMap<u64, usize> = if alike { HashMap::new() } else { later.iter().enumerate().map(|(i, y)| (y.id, i)).collect() };
    let mut bent: HashMap<[*const Shape; 2], Option<Arc<Shape>>> = HashMap::new();
    for (i, x) in items.iter_mut().enumerate() {
        let Some(i) = (if alike { Some(i) } else { places.get(&x.id).copied() }) else { continue };
        let y = &later[i];
        x.xf[1] = y.xf[1];
        if !Arc::ptr_eq(&x.shape, &y.shape) {
            let pair = [&x.shape, &y.shape].map(Arc::as_ptr);
            let shape = bent.entry(pair).or_insert_with(|| x.shape.towards_shape(&y.shape).map(Arc::new));
            x.shape = shape.as_ref().unwrap_or(&x.shape).clone();
        }
    }
}

impl Stage<'_> {
    /// Evaluate everything at `t` seconds into the shot. Liquids take long to
    /// work out and are only there if an `exposure` begins then, in seconds.
    fn instant(&mut self, t: f32, exposure: Option<f32>) -> Fallible<Instant> {
        let start = self.film.shots[self.shot].start;
        let (mut b, mut m) = lay_out(self.film, self.shot, &mut self.cache, start + t);
        let (fades, has_vistas) = (m.fades, !m.all.vistas.is_empty());
        self.physics.perform(start + t, exposure, &mut m.all, &mut m.names);
        let flies = self.film.shots[self.shot].flies();
        let mut wind = Wind::default();
        let grown = b.wind(&m.air).and_then(|w| {
            wind = w;
            let w = if flies { Wind { speed: Some(0.0), ..w } } else { w };
            b.grow(&mut m.all, &Conditions { view: &self.viewpoint, wind: w, exposure, names: &m.names })
        });
        grown.unwrap_or_else(|e| b.errors.push(e));
        let rig = rehung(&mut b, &self.rig, &self.camera, &self.first).map_err(|e| vec![e])?;
        for (i, (c, at)) in m.lights.iter().enumerate() {
            b.env.seed = lamp_seed(i);
            match b.light(c, *at, &self.subject, self.fits.get(i).cloned(), None, &m.names) {
                Ok((g, _)) => m.all.append(&g, 0x6c69 + i as u64),
                Err(e) => b.errors.push(e),
            }
        }
        for (i, s) in self.place.iter().flat_map(|p| &p.shades).enumerate() {
            match b.shade(s) {
                Ok(g) => m.all.append(&g, 0x7368 + i as u64),
                Err(e) => b.errors.push(e),
            }
        }
        let mut scene = Scene { time: b.env.clock.t, look: m.look, ..Scene::default() };
        match b.air(&m.air, self.place.is_some()) {
            Ok((env, haze)) => (scene.env, scene.haze) = (env.unwrap_or_default(), haze),
            Err(e) => b.errors.push(e),
        }
        checked(&mut b)?;
        let timed = b.env.timed;
        if let Some(p) = &self.place {
            m.all.append(&p.near, 0x7365_74);
            scene.env = p.env.clone();
            scene.haze = scene.haze.or(p.haze);
        }
        traces::wiped(&mut m.all);
        if scene.look.white == 0.0 {
            scene.look.white = match &scene.env {
                // In a room all of which is real, the sky is what the window shows.
                _ if self.roofed() => 0.0,
                Env::Sky(sky) if sky.moon => MOONLIGHT,
                Env::Sky(_) => DAYLIGHT,
                _ => 0.0,
            };
        }
        Ok(Instant { scene: m.all.into_scene(scene), timed, fades, has_vistas, wind, names: m.names, rig })
    }

    /// What is heard, in shot time: what the film asks for, and what follows
    /// from the things that happen in it.
    pub fn sounds(&self) -> Vec<Cue> {
        let Shot { start, dur, card, .. } = self.film.shots[self.shot];
        let mut all = self.written.clone();
        if card {
            // Rain and music begin under the lettering, events wait for their
            // picture.
            all.retain(|c| c.voice.lasts() && c.from <= 0.0 && c.until.is_none());
        } else if !self.silent {
            let asked = |c: &Cue| self.written.iter().any(|w| w.voice.replaces(&c.voice));
            all.extend(self.physics.heard(start, start + dur).iter().filter(|c| !asked(c)).map(|c| self.rig.hear(c)));
            if !all.iter().any(|c| c.voice.fills()) {
                all.extend(self.air.iter().cloned());
            }
        }
        all
    }

    /// Whether the shot shows light on its way. Then nothing else may move in it:
    /// it is over before anything could.
    pub fn flight(&mut self) -> Fallible<Option<Flight>> {
        let Some((flight, span)) = self.film.shots[self.shot].flight else { return Ok(None) };
        let last = self.film.frames(self.shot) - 1;
        let first = self.scene(0)?;
        // What is written with the time in it may be back where it was in the middle and at
        // the end.
        let timed = self.instant(0.0, None)?.timed || !self.events()?.is_empty();
        let frames: Vec<usize> = if timed { (1..=last).collect() } else { vec![last / 2, last] };
        for f in frames {
            if let Some(stir) = first.stirs(&self.scene(f)?) {
                let what = self.stirring(stir, f)?;
                return Err(vec![Error::new(span, format!("light on its way needs a shot in which all stands still, and here {what}"))]);
            }
        }
        Ok(Some(flight))
    }

    /// That in words, if it is so in frame `f`.
    fn stirring(&mut self, stir: Stir, f: usize) -> Fallible<String> {
        Ok(match stir {
            Stir::Smoke => "flames, smoke or steam are never still".into(),
            Stir::Camera => "the camera moves".into(),
            Stir::Light => "the light changes".into(),
            Stir::Things => {
                let mut names: Vec<String> = self.events()?.into_iter().map(|e| e.name).collect();
                names.dedup();
                if names.is_empty() {
                    // What nobody would call an event may be over by then.
                    let [first, now] = [0.0, f as f32 / self.film.fps].map(|t| self.instant(t, None).map(|i| i.names));
                    let (first, now) = (first?, now?);
                    names = listed::numbered(&first).into_iter().filter(|l| l.shows()).map(|l| l.name).collect();
                    names.retain(|n| first.get(n).zip(now.get(n)).is_some_and(|(a, b)| a.bounds() != b.bounds()));
                }
                match &names[..] {
                    [] => "something changes".into(),
                    [one] => format!("{one} moves"),
                    [one, .., last] => format!("{one} and {last} move"),
                }
            }
        })
    }

    /// What the camera sees at the start and at the end of the shot, what
    /// lights it and what happens in it.
    pub fn survey(&mut self) -> Fallible<Survey> {
        self.survey_inner(true)
    }

    /// The same with only what `look` checks before drawing: framing, clashes,
    /// footing, lamps and whether the light stays steady. Outlines that touch,
    /// material colour names and window directions are left out.
    pub fn survey_for_look(&mut self) -> Fallible<Survey> {
        self.survey_inner(false)
    }

    fn survey_inner(&mut self, full: bool) -> Fallible<Survey> {
        let first_inst = self.instant(0.0, None)?;
        let static_shot = !first_inst.timed
            && !first_inst.fades
            && !self.has_sims
            && !first_inst.has_vistas
            && self.camera.is_none()
            && self.place.as_ref().is_none_or(|p| p.shades.is_empty())
            && first_inst.scene.haze.is_none()
            && first_inst.scene.volumes.is_empty()
            && !first_inst.scene.items.iter().any(|i| i.materials.iter().any(|m| m.program.reads(Input::Time)));
        if static_shot {
            return Ok(self.survey_static(first_inst, full));
        }
        let first = self.still_from(0.0, first_inst);
        let middle = (self.film.frames(self.shot) / 2) as f32 / self.film.fps;
        let end = self.still(self.film.shots[self.shot].dur)?;
        let stills = [first, self.still(middle)?, end];
        let [first, others @ ..] = &stills;
        let view = Picture::new(&first.scene, self.aspect());
        let all = gathered(&first.things);
        let sights = view.sights_with(&all, |_| full);
        let dropped: HashSet<&str> = self.acts().iter().filter(|a| a.falls()).map(|a| a.thing.name.as_str()).collect();
        // Where nothing moves one look will do. Where only the camera moves, the ray index is shared.
        let same_items = |a: &Scene, b: &Scene| {
            a.items.len() == b.items.len()
                && a.items.iter().zip(&b.items).all(|(x, y)| Arc::ptr_eq(&x.shape, &y.shape) && x.xf[0] == y.xf[0])
        };
        let later = if others[1].shows_what(first) {
            sights.clone()
        } else {
            let pic = if same_items(&first.scene, &others[1].scene) {
                Picture::sharing(&others[1].scene, self.aspect(), view.shared_world())
            } else {
                Picture::new(&others[1].scene, self.aspect())
            };
            pic.sights_with(&gathered(&others[1].things), |l| full && dropped.contains(l.name.as_str()))
        };
        // Halfway is only asked whether anything missed at the ends shows in the middle.
        let shown_at_ends = |name: &str| sights.iter().chain(&later).any(|s| s.name == name && s.shows());
        let halfway = if others[0].shows_what(first) {
            vec![]
        } else {
            let mid_all = gathered(&others[0].things);
            let missing: Vec<&Listed> = mid_all.iter().filter(|l| !shown_at_ends(&l.name)).collect();
            if missing.is_empty() {
                vec![]
            } else {
                let pic = if same_items(&first.scene, &others[0].scene) {
                    Picture::sharing(&others[0].scene, self.aspect(), view.shared_world())
                } else {
                    Picture::new(&others[0].scene, self.aspect())
                };
                pic.sights_of(missing)
            }
        };
        let seen: Vec<&Sight> = sights.iter().chain(&halfway).chain(&later).collect();
        let own = self.own();
        let missed = survey::missed(&all, &seen, &own, &view);
        let events = self.told(&stills, &own);

        let (first_names, camera) = (&stills[0].names, &stills[0].scene.camera);
        let set_up = self.fits.iter().map(|f| Lamp { name: f.fixture.name.clone(), from: Some(side(f.from)) });
        let lamps = set_up.chain(survey::shining(first_names).into_iter().map(|name| Lamp { name, from: None })).collect();
        let things = first_names.values().any(|n| !n.solid.group.pieces.is_empty() && n.solid.group.vistas.is_empty());
        let adrift = self.adrift(&stills[0], &seen);
        let lighting = if full {
            survey::lighting(&view, self.place.as_ref(), || survey::points(first_names, &self.rig.speaks_of(first_names)), lamps)
        } else {
            Lighting { sun: None, sky: None, place: None, lamps }
        };

        let collisions = survey::collisions(first_names);
        let touching = if full { outlines::touching(first_names, camera, self.aspect()) } else { vec![] };
        let buried_in = survey::buries(first_names, camera.xf[0].o);
        let steady = stills[1..].iter().all(|s| s.scene.is_lit_as(&stills[0].scene));
        drop(view);
        let (rules_kept, rules_broken) = if full && !self.film.shots[self.shot].rules.is_empty() {
            self.check_dynamic_rules(&stills, &sights, &later, middle, self.film.shots[self.shot].dur)?
        } else {
            (0, vec![])
        };

        Ok(Survey {
            things,
            lighting,
            steady,
            collisions,
            adrift,
            touching,
            buried_in,
            cramped: self.rig.cramped(),
            aimed: self.rig.aimed(),
            sights,
            later,
            missed,
            events,
            rules_kept,
            rules_broken,
            scene: stills.into_iter().next().expect("there are three").scene,
        })
    }

    /// Survey of a shot in which geometry, lights and materials do not change over time:
    /// laid out once and viewed from the three camera poses without copying the scene.
    fn survey_static(&self, mut inst: Instant, full: bool) -> Survey {
        let Shot { start, dur, .. } = self.film.shots[self.shot];
        let middle = (self.film.frames(self.shot) / 2) as f32 / self.film.fps;
        let cam0 = inst.rig.camera(0.0, &inst.rig, 0.0, [V3::ZERO; 2]);
        let cam_mid = inst.rig.camera(middle, &inst.rig, middle, [V3::ZERO; 2]);
        let cam_end = inst.rig.camera(dur, &inst.rig, dur, [V3::ZERO; 2]);
        let cam_moves = cam_end != cam0;
        inst.scene.camera = cam0.clone();
        let env_at = |t: f32| match &inst.scene.env {
            Env::Sky(s) if self.place.is_none() => Env::Sky(Sky { drift: inst.wind.aloft() * (1e-3 * (start + t)), ..s.clone() }),
            env => env.clone(),
        };
        let steady = env_at(middle).same(&inst.scene.env) && env_at(dur).same(&inst.scene.env);
        let own = self.own();
        let all = gathered_shown(&inst.names, !matches!(own, Own::All));
        let view = Picture::new(&inst.scene, self.aspect());
        let sights = view.sights_with(&all, |_| full);
        let later = if cam_end == cam0 && steady {
            sights.clone()
        } else {
            Picture::from_camera(&inst.scene, cam_end, self.aspect(), view.shared_world()).sights_with(&all, |_| false)
        };
        let shown_at_ends = |name: &str| sights.iter().chain(&later).any(|s| s.name == name && s.shows());
        let missing: Vec<&Listed> = all.iter().filter(|l| !shown_at_ends(&l.name)).collect();
        let halfway = if missing.is_empty() || (cam_mid == cam0 && steady) {
            vec![]
        } else {
            Picture::from_camera(&inst.scene, cam_mid, self.aspect(), view.shared_world()).sights_of(missing)
        };
        let seen: Vec<&Sight> = sights.iter().chain(&halfway).chain(&later).collect();
        let missed = survey::missed(&all, &seen, &own, &view);
        let set_up = self.fits.iter().map(|f| Lamp { name: f.fixture.name.clone(), from: Some(side(f.from)) });
        let lamps = set_up.chain(survey::shining(&inst.names).into_iter().map(|name| Lamp { name, from: None })).collect();
        let things = inst.names.values().any(|n| !n.solid.group.pieces.is_empty() && n.solid.group.vistas.is_empty());
        let adrift = self.adrift_names(&inst.names, &seen);
        let lighting = if full {
            survey::lighting(&view, self.place.as_ref(), || survey::points(&inst.names, &self.rig.speaks_of(&inst.names)), lamps)
        } else {
            Lighting { sun: None, sky: None, place: None, lamps }
        };
        let collisions = survey::collisions(&inst.names);
        let touching = if full { outlines::touching(&inst.names, &cam0, self.aspect()) } else { vec![] };
        let buried_in = survey::buries(&inst.names, cam0.xf[0].o);
        let (rules_kept, rules_broken) = if full && !self.film.shots[self.shot].rules.is_empty() {
            self.check_static_rules(&inst, &view, &sights, &later, cam_moves, dur)
        } else {
            (0, vec![])
        };
        drop(view);
        Survey {
            things,
            lighting,
            steady,
            collisions,
            adrift,
            touching,
            buried_in,
            cramped: self.rig.cramped(),
            aimed: self.rig.aimed(),
            sights,
            later,
            missed,
            events: vec![],
            rules_kept,
            rules_broken,
            scene: inst.scene,
        }
    }

    /// Check `must` rules on a shot whose geometry does not change over time.
    fn check_static_rules(&self, inst: &Instant, view: &Picture, sights: &[Sight], later: &[Sight], cam_moves: bool, dur: f32) -> (usize, Vec<String>) {
        let things = listed::shown(&inst.names);
        let (mut kept, mut broken) = (0usize, vec![]);
        for rule in &self.film.shots[self.shot].rules {
            if let Some(t) = rule.at {
                if t > dur + 1e-3 {
                    broken.push(format!("{}: {} s is past the end of the {} s shot", rule.text, trim_sec(t), trim_sec(dur)));
                    continue;
                }
                let res = if !rule.needs_sight() || !cam_moves || t < 1e-3 {
                    must::evaluate(rule, &MomentView { names: &inst.names, things: &things, place: self.place.as_ref(), picture: view, sights })
                } else {
                    let cam_t = inst.rig.camera(t, &inst.rig, t, [V3::ZERO; 2]);
                    let pic_t = Picture::from_camera(&inst.scene, cam_t, self.aspect(), view.shared_world());
                    let use_sights = if (t - dur).abs() < 1e-3 { later } else { &[] };
                    must::evaluate(rule, &MomentView { names: &inst.names, things: &things, place: self.place.as_ref(), picture: &pic_t, sights: use_sights })
                };
                match res {
                    Ok(()) => kept += 1,
                    Err(why) => broken.push(format!("{}: {why}", rule.text)),
                }
            } else if !rule.needs_sight() || !cam_moves {
                match must::evaluate(rule, &MomentView { names: &inst.names, things: &things, place: self.place.as_ref(), picture: view, sights }) {
                    Ok(()) => kept += 1,
                    Err(why) => broken.push(format!("{}: {why}", rule.text)),
                }
            } else {
                let mut failed = None;
                for &k in &[0.0f32, 0.25, 0.5, 0.75, 1.0] {
                    let t = dur * k;
                    let res = if k == 0.0 {
                        must::evaluate(rule, &MomentView { names: &inst.names, things: &things, place: self.place.as_ref(), picture: view, sights })
                    } else {
                        let cam_t = inst.rig.camera(t, &inst.rig, t, [V3::ZERO; 2]);
                        let pic_t = Picture::from_camera(&inst.scene, cam_t, self.aspect(), view.shared_world());
                        let use_sights = if k == 1.0 { later } else { &[] };
                        must::evaluate(rule, &MomentView { names: &inst.names, things: &things, place: self.place.as_ref(), picture: &pic_t, sights: use_sights })
                    };
                    if let Err(why) = res {
                        failed = Some((t, why));
                        break;
                    }
                }
                match failed {
                    None => kept += 1,
                    Some((t, why)) if t > 1e-3 => broken.push(format!("{}: at {} s, {why}", rule.text, trim_sec(t))),
                    Some((_, why)) => broken.push(format!("{}: {why}", rule.text)),
                }
            }
        }
        (kept, broken)
    }

    /// Check `must` rules on a shot where things or lights move over time.
    fn check_dynamic_rules(&mut self, stills: &[Still; 3], sights: &[Sight], later: &[Sight], middle: f32, dur: f32) -> Fallible<(usize, Vec<String>)> {
        let rules = self.film.shots[self.shot].rules.clone();
        // Collect any extra timestamps not already present in [0, middle, dur].
        let mut need_times: Vec<f32> = vec![];
        let known_at = |t: f32| t.abs() < 1e-3 || (t - middle).abs() < 1e-3 || (t - dur).abs() < 1e-3;
        let mut add_time = |t: f32| {
            if !known_at(t) && !need_times.iter().any(|&x| (x - t).abs() < 1e-3) {
                need_times.push(t);
            }
        };
        for rule in &rules {
            match rule.at {
                Some(t) if t <= dur + 1e-3 => add_time(t),
                Some(_) => {}
                None => {
                    add_time(dur * 0.25);
                    add_time(dur * 0.75);
                }
            }
        }
        let mut extra: Vec<(f32, Still)> = Vec::with_capacity(need_times.len());
        for t in need_times {
            extra.push((t, self.still(t)?));
        }
        let aspect = self.aspect();
        let place = self.place.as_ref();
        let eval_at = |rule: &Rule, t: f32| -> std::result::Result<(), String> {
            let (still, use_sights): (&Still, &[Sight]) = if t.abs() < 1e-3 {
                (&stills[0], sights)
            } else if (t - middle).abs() < 1e-3 {
                (&stills[1], &[])
            } else if (t - dur).abs() < 1e-3 {
                (&stills[2], later)
            } else {
                let s = extra.iter().find(|(x, _)| (*x - t).abs() < 1e-3).map(|(_, s)| s).expect("built above");
                (s, &[])
            };
            let pic = Picture::new(&still.scene, aspect);
            must::evaluate(rule, &MomentView { names: &still.names, things: &still.things, place, picture: &pic, sights: use_sights })
        };
        let (mut kept, mut broken) = (0usize, vec![]);
        for rule in &rules {
            if let Some(t) = rule.at {
                if t > dur + 1e-3 {
                    broken.push(format!("{}: {} s is past the end of the {} s shot", rule.text, trim_sec(t), trim_sec(dur)));
                    continue;
                }
                match eval_at(rule, t) {
                    Ok(()) => kept += 1,
                    Err(why) => broken.push(format!("{}: {why}", rule.text)),
                }
            } else {
                let times = [0.0, dur * 0.25, middle, dur * 0.75, dur];
                let mut failed = None;
                for &t in &times {
                    if let Err(why) = eval_at(rule, t) {
                        failed = Some((t, why));
                        break;
                    }
                }
                match failed {
                    None => kept += 1,
                    Some((t, why)) if t > 1e-3 => broken.push(format!("{}: at {} s, {why}", rule.text, trim_sec(t))),
                    Some((_, why)) => broken.push(format!("{}: {why}", rule.text)),
                }
            }
        }
        Ok((kept, broken))
    }

    /// What of all that is `seen` does not stand anywhere, when nothing falls.
    fn adrift_names(&self, names: &Names, seen: &[&Sight]) -> Vec<Adrift> {
        let mut many: HashMap<&str, usize> = HashMap::new();
        for n in names.values() {
            if listed::shows_named(n) {
                *many.entry(&n.name).or_default() += 1;
            }
        }
        let lies = |n: &Named| self.film.lib.mats.contains_key(&*n.kind) && !self.film.lib.defs.contains_key(&*n.kind);
        if !names.values().any(|n| is_judged_named(n) && many.get(&*n.name).copied().unwrap_or(0) <= SWARM && !lies(n)) {
            return vec![];
        }
        let things = listed::shown(names);
        self.adrift_things(&things, names, seen)
    }

    /// What of all that is `seen` does not stand anywhere. What falls is on its
    /// way.
    fn adrift(&self, now: &Still, seen: &[&Sight]) -> Vec<Adrift> {
        self.adrift_things(&now.things, &now.names, seen)
    }

    fn adrift_things(&self, things: &[Listed], names: &Names, seen: &[&Sight]) -> Vec<Adrift> {
        let mut many: HashMap<&str, usize> = HashMap::new();
        things.iter().for_each(|l| *many.entry(&l.it.name).or_default() += 1);
        let asked = |kind: &str| self.film.lib.defs.get(kind).is_none_or(|d| d.span.file == OWN);
        let shows = |l: &Listed| {
            seen.iter().any(|s| {
                s.shows() && (s.name == l.name || s.name.strip_prefix(&*l.it.name).is_some_and(|rest| rest.starts_with(" x")))
            })
        };
        let falls = |l: &Listed| self.acts().iter().any(|a| a.thing.name == l.name);
        // What is draped or poured lies as it fell.
        let lies = |l: &Listed| self.film.lib.mats.contains_key(&*l.it.kind) && !self.film.lib.defs.contains_key(&*l.it.kind);
        let kept: HashSet<&str> = things
            .iter()
            .filter(|l| is_judged_named(&l.it) && many[&*l.it.name] <= SWARM && shows(l) && !falls(l) && !lies(l))
            .map(|l| l.name.as_str())
            .collect();
        if kept.is_empty() {
            return vec![];
        }
        let place = self.place.as_ref();
        // Only pieces of the place that lie under or beside the things can hold them.
        let zone = things.iter().filter(|l| kept.contains(l.name.as_str())).fold(Aabb::EMPTY, |a, l| a.union(&l.it.solid.bounds));
        let pad = 0.02 * zone.size().max_comp() + 0.05;
        let floor = place.map(|p| {
            let mut pieces = vec![];
            let mut seen_piece: HashSet<(usize, [u32; 12])> = HashSet::new();
            for piece in p.near.pieces.iter().chain(&p.walls.group.pieces) {
                let b = piece.shape.bounds().transformed(&piece.xf);
                if b.hi.x < zone.lo.x - pad || b.lo.x > zone.hi.x + pad || b.hi.z < zone.lo.z - pad || b.lo.z > zone.hi.z + pad || b.lo.y > zone.hi.y + pad {
                    continue;
                }
                let mut xf = [0u32; 12];
                for (i, v) in [piece.xf.x, piece.xf.y, piece.xf.z, piece.xf.o].iter().enumerate() {
                    xf[i * 3] = if v.x == 0.0 { 0 } else { v.x.to_bits() };
                    xf[i * 3 + 1] = if v.y == 0.0 { 0 } else { v.y.to_bits() };
                    xf[i * 3 + 2] = if v.z == 0.0 { 0 } else { v.z.to_bits() };
                }
                if seen_piece.insert((Arc::as_ptr(&piece.shape) as usize, xf)) {
                    pieces.push(piece.clone());
                }
            }
            Solid::new(Group { pieces, ..Group::default() })
        });
        let stand = place.map(|p| Ground { name: "the table", solid: &p.stand, soft: false });
        let floor = floor.as_deref().map(|solid| Ground { name: "the floor", solid, soft: false });
        let land = names.values().filter(|n| !n.solid.group.vistas.is_empty()).map(|n| Ground { name: &n.name, solid: &n.solid, soft: true });
        let grounds: Vec<Ground> = stand.into_iter().chain(floor).filter(|g| !g.solid.group.is_empty()).chain(land).collect();
        let mut all = survey::adrift(things, &grounds, asked);
        all.retain(|a| kept.contains(a.name.as_str()));
        all
    }

    /// What falls, is poured, rises or moves.
    pub fn events(&mut self) -> Fallible<Vec<Event>> {
        let stills = self.stills()?;
        Ok(self.told(&stills, &self.own()))
    }

    /// What the camera sees `t` seconds into the shot.
    pub fn glimpse(&mut self, t: f32) -> Fallible<Glimpse> {
        let Still { scene, things, .. } = self.still(t)?;
        let sky = match &scene.env {
            Env::Backdrop(b) => &b.scene.env,
            env => env,
        };
        Ok(Glimpse {
            sights: Picture::new(&scene, self.aspect()).sights(&gathered(&things)),
            eye: scene.camera.xf[0].o,
            outdoors: matches!(scene.env, Env::Sky(_)) && !self.roofed(),
            daylight: matches!(sky, Env::Sky(s) if !s.moon && s.sun.y > 0.0),
        })
    }

    fn aspect(&self) -> f32 {
        self.film.w as f32 / self.film.h as f32
    }

    /// Does the shot take place in a room?
    fn roofed(&self) -> bool {
        self.place.as_ref().is_some_and(|p| p.roofed)
    }

    /// The start of the shot, its middle and its end. The middle is laid out
    /// last: it is what a meter asks for next, and what has just been built is
    /// still there.
    fn stills(&mut self) -> Fallible<[Still; 3]> {
        let middle = (self.film.frames(self.shot) / 2) as f32 / self.film.fps;
        let (start, end) = (self.still(0.0)?, self.still(self.film.shots[self.shot].dur)?);
        Ok([start, self.still(middle)?, end])
    }

    fn still(&mut self, t: f32) -> Fallible<Still> {
        let inst = self.instant(t, None)?;
        Ok(self.still_from(t, inst))
    }

    fn still_from(&self, t: f32, inst: Instant) -> Still {
        let Instant { mut scene, names, rig, .. } = inst;
        scene.camera = rig.camera(t, &rig, t, [rig.drift(&names, &self.first); 2]);
        let now = self.film.shots[self.shot].start + t;
        let there = |l: Listed| match self.acts().iter().find(|a| a.falls() && a.thing.name == l.name) {
            // Its name stands for the place where it lands.
            Some(a) if l.it.solid.group.set => {
                let solid = self.physics.fallen(a, now);
                Some(Listed { it: Named { whole: solid.clone(), solid, ..l.it }, ..l })
            }
            // Nor is a group without a name scenery if it falls.
            Some(_) => Some(l),
            None => l.shows().then_some(l),
        };
        let things = listed::numbered(&names).into_iter().filter_map(there).collect();
        Still { scene, names, things }
    }

    /// What the simulations do. They are played out to the end for that, so it
    /// is not worked out before somebody asks.
    fn acts(&self) -> &[Act] {
        let Shot { start, dur, .. } = self.film.shots[self.shot];
        self.acts.get_or_init(|| self.physics.acts(&listed::numbered(&self.script), start + dur))
    }

    /// The names of what the shot itself makes or its camera speaks of. The
    /// only shot of a film speaks of everything there is.
    fn own(&self) -> Own {
        if self.film.shots.iter().filter(|s| !s.card).count() < 2 {
            return Own::All;
        }
        let shared = self.shared;
        let spoken = self.rig.speaks_of(&self.first);
        let is_own = |(i, l): &(usize, Listed)| *i >= shared || spoken.iter().any(|n| Rc::ptr_eq(&n.solid, &l.it.solid));
        Own::Some(listed::numbered(&self.first).into_iter().enumerate().filter(is_own).map(|(_, l)| l.name).collect())
    }

    fn told(&self, stills: &[Still; 3], own: &Own) -> Vec<Event> {
        let Shot { start, dur, .. } = self.film.shots[self.shot];
        Story { acts: self.acts(), things: stills.each_ref().map(|s| &s.things[..]), own, start, dur }.events()
    }

    /// Release cached shot geometry once no more frames of this shot will be built.
    /// When `keep_shapes` is false (last shot of the run), static shape caches are
    /// dropped as well so they do not overlap denoising.
    pub fn release_shot(&mut self, keep_shapes: bool) {
        self.cache.new_shot();
        self.cache.forget_unused();
        self.script = Names::new();
        self.first = Names::new();
        if !keep_shapes {
            self.cache.shapes = crate::shape::Shapes::default();
        }
    }

    /// What the titles say.
    pub fn says(&mut self) -> Vec<String> {
        let start = self.film.shots[self.shot].start;
        let titles = lay_out(self.film, self.shot, &mut self.cache, start).1.titles;
        titles.iter().map(|(c, _)| title::says(c)).collect()
    }

    /// The lettering over the picture of `frame`.
    pub fn titles(&mut self, frame: usize) -> Fallible<Vec<Title>> {
        if !self.titled {
            return Ok(vec![]);
        }
        let t = frame as f32 / self.film.fps;
        let start = self.film.shots[self.shot].start;
        let (mut b, m) = lay_out(self.film, self.shot, &mut self.cache, start + t);
        let titles = b.titles(&m.titles, t, self.film.w as f32 / self.film.h as f32);
        checked(&mut b)?;
        Ok(titles)
    }

    /// How `frame` is developed. The white of the scene is that of its first
    /// picture.
    pub fn look(&mut self, frame: usize) -> Fallible<Look> {
        let start = self.film.shots[self.shot].start;
        let (mut b, m) = lay_out(self.film, self.shot, &mut self.cache, start + frame as f32 / self.film.fps);
        checked(&mut b)?;
        Ok(m.look)
    }

    /// The scene during the exposure of `frame`.
    pub fn scene(&mut self, frame: usize) -> Fallible<Scene> {
        let t = frame as f32 / self.film.fps;
        self.scene_between(t, t + SHUTTER / self.film.fps)
    }

    /// The scene during the exposure of `frame`, together with the table mapping
    /// its items back to the film's named things.
    pub fn scene_with_cast(&mut self, frame: usize) -> Fallible<(Scene, Cast)> {
        let t = frame as f32 / self.film.fps;
        let (scene, cast) = self.scene_between_cast(t, t + SHUTTER / self.film.fps, true)?;
        Ok((scene, cast.expect("cast was requested")))
    }

    pub fn scene_between(&mut self, open: f32, close: f32) -> Fallible<Scene> {
        Ok(self.scene_between_cast(open, close, false)?.0)
    }

    fn cast_of(&self, items: &[Item], names: &Names, now: f32) -> Cast {
        let place = self.place.as_ref().map(|p| p.name.clone());
        if !self.has_sims || !self.acts().iter().any(|a| a.falls()) {
            return Cast::from_names(items, names, place);
        }
        let there = |l: Listed| match self.acts().iter().find(|a| a.falls() && a.thing.name == l.name) {
            Some(a) if l.it.solid.group.set => {
                let solid = self.physics.fallen(a, now);
                Some(Listed { it: Named { whole: solid.clone(), solid, ..l.it }, ..l })
            }
            Some(_) => Some(l),
            None => l.shows().then_some(l),
        };
        let shown: Vec<Listed> = listed::numbered(names).into_iter().filter_map(there).collect();
        Cast::of(items, &gathered(&shown), place)
    }

    fn scene_between_cast(&mut self, open: f32, close: f32, want_cast: bool) -> Fallible<(Scene, Option<Cast>)> {
        let first = self.instant(open, Some(close - open))?;
        let start = self.film.shots[self.shot].start;
        let cast = want_cast.then(|| self.cast_of(&first.scene.items, &first.names, start + open));
        let static_shot = !first.timed
            && !first.fades
            && !self.has_sims
            && !first.has_vistas
            && self.camera.is_none()
            && self.place.as_ref().is_none_or(|p| p.shades.is_empty());
        if static_shot {
            let mut a = first.scene;
            if let Some(wind) = &self.breeze {
                stir(&mut a.items, wind, &self.viewpoint, [open, close].map(|t| start + t));
            }
            let drift = [self.rig.drift(&first.names, &self.first); 2];
            a.camera = first.rig.camera(open, &first.rig, close, drift);
            a.time = (a.time + (start + close)) * 0.5;
            return Ok((a, cast));
        }
        let last = self.instant(close, None)?;
        let (mut a, b) = (first.scene, last.scene);
        let b_time = b.time;
        expose(&mut a.items, &b.items);
        drop(b);
        self.cache.shapes.clear_heavy_passing();
        if let Some(wind) = &self.breeze {
            stir(&mut a.items, wind, &self.viewpoint, [open, close].map(|t| start + t));
        }
        let drift = [&first.names, &last.names].map(|n| self.rig.drift(n, &self.first));
        a.camera = first.rig.camera(open, &last.rig, close, drift);
        a.time = (a.time + b_time) * 0.5;
        a.exposure = close - open;
        Ok((a, cast))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_on_the_shot_line_and_outside() {
        let f = Film::compile("fade in 1s\nball 3\nshot 2s 50mm on ball fade out .5s\nshot 3s close on ball fade to black").unwrap();
        assert_eq!([f.shots[0].fade, f.shots[1].fade], [[1.0, 0.5], [0.0, 1.0]]);
        assert_eq!((f.fade(0, 0), f.fade(0, 30), f.fade(0, 47)), (0.0, 1.0, 0.0));
        assert_eq!((f.fade(1, 0), f.fade(1, 71)), (1.0, 0.0));
    }

    /// To lay out a film for every tick of a shot takes seconds, and steam goes around what stands near it at first.
    #[test]
    fn steam_does_not_ask_how_things_move() {
        let asked = |does: &str| {
            let film = Film::compile(&format!("cyl 2,9 at 0,0\n{does}\nshot 9s\n")).unwrap();
            let mut cache = Cache::default();
            let first = lay_out(&film, 0, &mut cache, 0.0).1.all;
            let (air, mut times) = (Air { wind: Wind::default(), indoors: true }, 0);
            Physics::new(&first, true, 9.0, air, &mut cache.bakes, |_| {
                times += 1;
                Ok(Group::default())
            })
            .unwrap();
            times
        };
        assert_eq!(asked("smoke on cyl"), 0);
        assert!(asked("smoke on cyl\ndrop box 1 on cyl from 20") > 500);
    }

    #[test]
    fn light_on_its_way() {
        let flight = |src: &str| {
            let f = Film::compile(src)?;
            let mut stage = f.stage(f.shots.len() - 1, Cache::default())?;
            stage.flight()
        };
        let told = |src: &str| flight(src).unwrap().unwrap();
        let still = "ball 3\nshot 1s 50mm on ball";
        assert_eq!(flight(still).unwrap(), None);
        assert_eq!(told(&format!("{still}\n  flight 2ns")), Flight { pace: 2.0, after: 0.0, off: false });
        assert_eq!(told(&format!("{still} flight 2ns off after .5s")), Flight { pace: 2.0, after: 0.5, off: true });
        // For the whole film, or as the shot has it.
        let off = Flight { pace: 1000.0, after: 0.5, off: true };
        assert_eq!(told(&format!("flight 1us off after .5s\n{still}")), off);
        assert_eq!(told(&format!("flight 1us off after .5s\n{still}\n  flight 2ns")).pace, 2.0);
        // The camera's look may change: that is no light.
        assert!(flight("flight 1ns\nball 3\nlook ev key(0,0, .2,1, .4,0)\nshot 1s 50mm on ball").unwrap().is_some());
        // It is over before the wind bends a stem or a hand trembles.
        assert!(flight("flight 1ns\nwind 9 left\ndaisy\nshot 1s 50mm on daisy").unwrap().is_some());
        // While it is, nothing else happens.
        let faults = [
            ("flight 1ns\nmug at 5*t\nshot 1s 50mm on 0,3,0", "mug moves"),
            ("flight 1ns\nball 3\nshot 1s 50mm on ball push in", "the camera moves"),
            ("flight 1ns\nball 3\nbulb 2 lumens 100+100*t at 0,20\nshot 1s 50mm on ball", "the light changes"),
            // Even if it is all over in the middle and at the end.
            ("flight 1ns\nmug at key(0,0, .2,0, .3,9, .4,0),0,0\nshot 1s 50mm on 0,3,0", "mug moves"),
            ("flight 1ns\nball 3\nbulb 2 lumens key(0,100, .2,100, .3,1, .4,100) at 0,20\nshot 1s 50mm on ball", "the light changes"),
            ("flight 1cm\nball 3", "flight 1ns off after 4s"),
            ("flight 1\nball 3", "flight 1ns off after 4s"),
            ("flight off\nball 3", "the time that one second shows"),
            ("flight 1ns off after\nball 3", "after takes the time in the shot"),
            ("flight 1ns off after ball\nball 3", "after takes the time in the shot"),
            ("flight 1ns 2ns\nball 3", "one time only"),
            ("flight 1ns after 1s after 2s\nball 3", "only once in a shot"),
            ("flight 1ns on off\nball 3", "not both"),
            ("flight 2s\nball 3", "from .000001ns to 100ms"),
            ("flight 0ns\nball 3", "from .000001ns to 100ms"),
        ];
        for (src, what) in faults {
            let e = flight(src).unwrap_err();
            assert!(e.len() == 1 && e[0].msg.contains(what) && e[0].span.line == 1, "{src}: {e:?}");
        }
    }

    #[test]
    fn a_shot_rests_while_nothing_moves() {
        let rests = |src: &str| {
            let f = Film::compile(src).unwrap();
            let mut stage = f.stage(0, Cache::default()).unwrap();
            let [a, b] = [2, 20].map(|n| stage.scene(n).unwrap());
            a.rests(&b)
        };
        assert!(rests("studio\nball 3\nshot 1s 50mm f8 from 0,20,60 on 0,3,0"));
        assert!(rests("ball 3\nshot 1s 50mm on ball"));
        assert!(rests("room\nball 3\nshot 1s 50mm on ball"));
        assert!(!rests("ball 3 at 5*t\nshot 1s 50mm on 0,3,0"));
        assert!(!rests("ball 3\nshot 1s 50mm on ball push in"));
    }

    /// One look does for all of a shot only if things, camera, flames and materials
    /// stay what they are.
    #[test]
    fn a_still_shows_what_another_does_while_nothing_moves() {
        let same = |things: &str, camera: &str| {
            let f = Film::compile(&format!("void\n{things}\nshot 1s 50mm {camera} on 0,3,0")).unwrap();
            let [start, _, end] = f.stage(0, Cache::default()).unwrap().stills().unwrap();
            end.shows_what(&start)
        };
        assert!(same("ball 3", "still") && same("ball 3 at t-t", "still"));
        assert!(!same("ball 3", "push in"));
        for moves in ["ball 3 at 5*t", "ball 3+t", "candle", "drop ball 1 from 9", "ball 3 matte color=rgb(t,.2,.2)"] {
            assert!(!same(moves, "still"), "{moves}");
        }
    }

    #[test]
    fn what_shots_share_stays_in_its_room_when_one_has_another_sun() {
        let of = |src: &str| {
            let f = Film::compile(src).unwrap();
            (0..f.shots.len()).map(|s| f.stage(s, Cache::default()).unwrap().place.map(|p| p.name)).collect::<Vec<_>>()
        };
        let room = Some("room".to_string());
        assert_eq!(of("mug\nshot 1s\nshot 1s\n  sun 18:10"), [room.clone(), room.clone()]);
        // A sky over the film, or over a shot with things of its own.
        assert_eq!(of("mug\nsun 18:10\nshot 1s"), [None]);
        assert_eq!(of("shot 1s\n  mug\nshot 1s\n  sun 18:10\n  mug"), [room, None]);
        assert_eq!(of("mug\nshot 1s\n  sun 18:10\n  ground grass"), [None]);
    }

    #[test]
    fn the_camera_is_set_for_the_light_outdoors() {
        let white = |air: &str| {
            let f = Film::compile(&format!("ball 3\n{air}\nshot 1s 50mm on ball")).unwrap();
            f.stage(0, Cache::default()).unwrap().scene(0).unwrap().look.white
        };
        assert_eq!([white("sun 20"), white("moon 20"), white("light soft")], [DAYLIGHT, MOONLIGHT, 0.0]);
    }

    /// Indoors it is set for the lamps, also where all of a room is real and the
    /// sky in its window is not part of a picture.
    #[test]
    fn fast_for_loop_matches_general_placement() {
        let a = Film::compile("void\nfor i 12\n  box .5,.4,.5 at i%4*1.2,floor(i/8),floor(i/4)%2*1.2\nshot 1s").unwrap();
        let b = Film::compile("void\nfor i 12\n  box .5,.4,.5 tilt 0 at i%4*1.2,floor(i/8),floor(i/4)%2*1.2\nshot 1s").unwrap();
        let [sa, sb] = [&a, &b].map(|f| f.stage(0, Cache::default()).unwrap().scene(0).unwrap());
        assert_eq!(sa.items.len(), 12);
        assert_eq!(sa.items.len(), sb.items.len());
        for (x, y) in sa.items.iter().zip(&sb.items) {
            assert_eq!((x.id, x.xf[0]), (y.id, y.xf[0]));
        }
        assert_eq!(sa.camera, sb.camera);
    }

    #[test]
    fn a_room_is_not_the_outdoors_however_much_of_it_is_real() {
        for stop in ["1.4", "16"] {
            let f = Film::compile(&format!("ball 3\nroom\nshot 1s 50mm f{stop} on ball")).unwrap();
            let mut stage = f.stage(0, Cache::default()).unwrap();
            let scene = stage.scene(0).unwrap();
            assert_eq!(matches!(scene.env, Env::Backdrop(_)), stop == "1.4", "f/{stop}");
            assert_eq!(scene.look.white, 0.0, "f/{stop}");
            let now = stage.glimpse(0.0).unwrap();
            assert!(now.daylight && !now.outdoors, "f/{stop}");
        }
    }

    #[test]
    fn look_survey_keeps_complaints_and_steady_without_touching_or_windows() {
        let f = Film::compile("a = box 10,16,4 at 0,0\nb = box 6,9,4 at 7.2,9\nshot 2s 85mm still on a medium around 0 level shift 0").unwrap();
        let full = f.stage(0, Cache::default()).unwrap().survey().unwrap();
        let look = f.stage(0, Cache::default()).unwrap().survey_for_look().unwrap();
        assert_eq!(look.things, full.things);
        assert_eq!(look.steady, full.steady);
        assert_eq!(look.collisions, full.collisions);
        assert_eq!(look.adrift, full.adrift);
        assert_eq!(look.buried_in, full.buried_in);
        assert_eq!(look.cramped, full.cramped);
        assert_eq!(look.aimed, full.aimed);
        assert_eq!(look.missed, full.missed);
        assert_eq!(look.sights.len(), full.sights.len());
        assert!(!full.touching.is_empty() && look.touching.is_empty());
        assert!(full.lighting.place.is_some() && look.lighting.place.is_none());
    }
}
