//! The exposure of a shot, and where on it there is room for titles. Both are
//! told by three small pictures along its length, or by one if nothing moves.

use em_base::V3;
use em_lang::{Cast, Error, Stage};
use em_post::expose::is_told;
use em_post::{meter, still, Exposure, Page};
use em_render::sketch::{glimpse, Lack};
use em_render::{render as trace, Frame, Settings, ShotCache};
use em_scene::{Look, Scene, Title};
use std::cell::OnceCell;

/// How they are taken, what somebody sees of them, and how wide they are.
pub struct See {
    take: fn(&Scene, &mut ShotCache, &Settings) -> Result<Frame, Lack>,
    shown: fn(&Frame) -> Vec<V3>,
    wide: usize,
}

pub const TRACED: See = See { take: |scene, cache, set| Ok(trace(scene, cache, set)), shown: still, wide: 192 };
/// A sketch has one place for four pixels, and no noise that has to be taken out.
pub const SKETCHED: See = See { take: glimpse, shown: Frame::beauty, wide: 384 };

/// Their paths per pixel. The meter goes by hundreds of patches, so noise hardly
/// matters to it: with so few paths it reads within some hundredths of a stop what it
/// reads with 64.
const PATHS: f32 = 2.0;
/// Where in the shot they are taken.
const MOMENTS: [f32; 3] = [0.1, 0.5, 0.9];
/// Paths from which on a picture tells the meter as much as a small one would.
const ENOUGH: f32 = 20_000.0;

/// What there is to meter of a shot: one moment tells it all where nothing
/// moves.
pub struct Moments {
    /// Their frames, and the scenes of some of them: always that of the middle
    /// one.
    at: [usize; 3],
    made: [Option<Scene>; 3],
    middle_look: Look,
    middle_cast: Option<Cast>,
    rests: bool,
}

impl Moments {
    /// Of a shot of so many `frames`.
    pub fn new(stage: &mut Stage, frames: usize) -> Result<Moments, Vec<Error>> {
        Moments::build(stage, frames, false)
    }

    /// The same, keeping the middle frame's named-thing table when a single
    /// picture will be described in words.
    pub fn new_with_cast(stage: &mut Stage, frames: usize) -> Result<Moments, Vec<Error>> {
        Moments::build(stage, frames, true)
    }

    fn build(stage: &mut Stage, frames: usize, with_cast: bool) -> Result<Moments, Vec<Error>> {
        let at = MOMENTS.map(|k| (frames as f32 * k) as usize);
        let (middle, middle_cast) = if with_cast {
            let (s, c) = stage.scene_with_cast(at[1])?;
            (s, Some(c))
        } else {
            (stage.scene(at[1])?, None)
        };
        let middle_look = middle.look.clone();
        if is_told(&middle_look) || !middle.is_quiet() {
            return Ok(Moments { at, made: [None, Some(middle), None], middle_look, middle_cast, rests: false });
        }
        let first = stage.scene(at[0])?;
        let last = if first.rests(&middle) { Some(stage.scene(at[2])?) } else { None };
        let rests = last.as_ref().is_some_and(|l| first.rests(l));
        Ok(Moments { at, made: [Some(first), Some(middle), last], middle_look, middle_cast, rests })
    }

    /// Would any picture of so many `paths` in all tell the meter enough?
    pub fn show_in_any(&self, paths: f32) -> bool {
        self.rests && paths >= ENOUGH
    }

    /// The frame in the middle of the shot, its scene if kept, and its cast if requested.
    pub fn middle(self) -> (usize, Option<Scene>, Option<Cast>) {
        let [_, middle, _] = self.made;
        (self.at[1], middle, self.middle_cast)
    }
}

pub struct Metered {
    pub exposure: Exposure,
    seen: Vec<Frame>,
    shown: fn(&Frame) -> Vec<V3>,
    look: Look,
    page: OnceCell<Page>,
}

impl Metered {
    /// Meter a shot of so many `frames`. Some of its titles may be `free` to
    /// hang where there is room.
    pub fn new(stage: &mut Stage, frames: usize, aspect: f32, free: bool, cache: &mut ShotCache) -> Result<Metered, Vec<Error>> {
        let metered = Metered::by(&mut Moments::new(stage, frames)?, stage, aspect, free, cache, &TRACED)?;
        Ok(metered.expect("a traced picture lacks nothing"))
    }

    /// Meter some `moments` of the shot on this `stage`, if they can be taken this way.
    /// The scene of the middle one is still there afterwards.
    pub fn by(moments: &mut Moments, stage: &mut Stage, aspect: f32, free: bool, cache: &mut ShotCache, see: &See) -> Result<Result<Metered, Lack>, Vec<Error>> {
        let set = Settings { w: see.wide, h: (see.wide as f32 / aspect) as usize & !1, seed: 7, ..Settings::default() }.with_paths(PATHS);
        let look = moments.middle_look.clone();
        let count = match is_told(&look) {
            true if !free => 0,
            _ if moments.rests => 1,
            _ => moments.at.len(),
        };
        let mut seen = vec![];
        for k in 0..count {
            let scene = moments.made[k].take().map_or_else(|| stage.scene(moments.at[k]), Ok)?;
            match (see.take)(&scene, cache, &set) {
                Ok(frame) => seen.push(frame),
                Err(lack) => return Ok(Err(lack)),
            }
            if k == 1 {
                moments.made[1] = Some(scene);
            }
        }
        Ok(Ok(Metered { exposure: meter(&seen, &look), seen, shown: see.shown, look, page: OnceCell::new() }))
    }

    /// Hang those titles that may hang anywhere where there is room for them.
    pub fn settle<'t>(&self, titles: impl Iterator<Item = &'t mut Title>) {
        for t in titles.filter(|t| t.is_free()) {
            self.page.get_or_init(|| Page::new(&self.seen, self.shown, &self.exposure, &self.look)).settle(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Source;
    use em_lang::Cache;

    /// The light in a place does not depend on how far the lens is stopped down.
    /// What is sharp then is real and no longer part of a picture around it, and
    /// each time something may get between a lamp and what it lights.
    #[test]
    fn a_small_stop_puts_out_no_lamps() {
        let words = em_lang::Film::compile("").unwrap();
        let words = words.words();
        let (_, places) = words.iter().find(|(about, _)| about.contains("places")).expect("places");
        let light = |place: &str, stop: &str| {
            let source = Source::of(&format!("{place}\nball 3 red\nshot 1s 50mm f{stop} on ball up 15 fill 30% still"));
            let mut stage = source.film.stage(0, Cache::default()).unwrap();
            let mut moments = Moments::new(&mut stage, 24).unwrap();
            let seen = Metered::by(&mut moments, &mut stage, 16.0 / 9.0, false, &mut ShotCache::default(), &TRACED).unwrap().unwrap().seen;
            let px = &seen[0].beauty();
            px.iter().map(|l| l.luma()).sum::<f32>() / px.len() as f32
        };
        for place in places {
            let [open, closed] = ["2.8", "16"].map(|stop| light(place, stop));
            assert!(open > 0.0 && (closed / open).log2().abs() < 0.4, "{place}: {open} at f/2.8, {closed} at f/16");
        }
        assert!(places.len() > 10, "{places:?}");
    }

    /// Titles hang where there is room for them, be it traced pictures or sketches that
    /// tell of it.
    #[test]
    fn a_sketch_leaves_a_title_the_same_room() {
        for film in ["studio\nball 9 red\nshot 1s 50mm f8 on ball low still", "table oak\nmug white\nshot 1s 50mm f4 on mug still"] {
            let source = Source::of(&format!("{film}\n  title \"MORNING\""));
            let settled = |see: &See, coarse: bool| {
                let mut cache = Cache::default();
                cache.coarse = coarse;
                let mut stage = source.film.stage(0, cache).unwrap();
                let mut titles = stage.titles(12).unwrap();
                let mut moments = Moments::new(&mut stage, 24).unwrap();
                let metered = Metered::by(&mut moments, &mut stage, 16.0 / 9.0, true, &mut ShotCache::default(), see).unwrap().unwrap();
                metered.settle(titles.iter_mut());
                (titles[0].anchor, titles[0].color)
            };
            let (traced, sketched) = (settled(&TRACED, false), settled(&SKETCHED, true));
            assert!((traced.0[1] - sketched.0[1]).abs() < 0.11 && traced.1 == sketched.1, "{film}: {traced:?} {sketched:?}");
        }
    }

    /// Once a shot has been metered the scene of its middle is still there, and is
    /// the one that the stage would make. Where the film says how to expose and what
    /// is white there is nothing to look at.
    #[test]
    fn the_middle_is_handed_on() {
        for (look, pictures) in [("", 3), ("look ev100 3 white 5000K", 0)] {
            let source = Source::of(&format!("ball 5 red\nlight left\nvoid\n{look}\nshot .5s orbit 20"));
            let mut stage = source.film.stage(0, Cache::default()).unwrap();
            let mut moments = Moments::new(&mut stage, 12).unwrap();
            let metered = Metered::by(&mut moments, &mut stage, 16.0 / 9.0, false, &mut ShotCache::default(), &TRACED).unwrap().unwrap();
            assert_eq!(metered.seen.len(), pictures, "{look}");
            let (frame, middle, _) = moments.middle();
            let middle = middle.expect("middle scene kept");
            let (same, other) = (stage.scene(frame).unwrap(), stage.scene(frame + 1).unwrap());
            assert!(frame == 6 && middle.rests(&same) && !middle.rests(&other), "{look}");
        }
    }
}
