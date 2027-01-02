//! One shot being filmed, from its statements to finished pictures.
//!
//! Three things happen at once: the scene of one frame is built while the
//! frame before it is traced and the ones before that are cleaned and
//! developed. So whatever one of them cannot spread over all threads keeps
//! no thread waiting. Large pictures go through them one after another
//! instead, so that what each needs is never in memory together.

use crate::answer::{Answer, Wrong};
use crate::clock::Clock;
use crate::effort::{self, Taken};
use crate::flight::{Flown, PATHS};
use crate::metering::Metered;
use crate::source::Source;
use crate::window::Window;
use em_base::V3;
use em_lang::{Cache, Stage};
use em_post::denoise::REACH;
use em_post::{denoise, develop, fade, still, titles, Exposure, Plate};
use em_render::{render as trace, Frame, Settings, ShotCache};
use em_scene::{Flight, Look, Scene, Title};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::mpsc::sync_channel;
use std::thread;

pub struct Take<'a> {
    source: &'a Source,
    shot: usize,
    pub stage: Stage<'a>,
    size: (usize, usize),
    /// Paths per pixel; as many as the shot needs if it is not said.
    spp: Option<f32>,
}

/// Paths by which the surroundings of a shot are measured out, for one of the
/// fewest that it gets. Most shots need no more than those, but what lies behind
/// and shows in everything that shines is worth more care.
const CARE: f32 = 8.0;
/// Pixels of a picture up to which the frames of the trial may wait in memory for as
/// long as it takes the film to come to them. Larger ones have to be among the next.
const SMALL: usize = 600_000;
/// Pixels of a picture from which memory counts for more than threads that wait.
const LARGE: usize = 1_500_000;

/// What lies over the picture of a frame.
struct Slate {
    letters: Vec<Title>,
    fade: f32,
}

impl<'a> Take<'a> {
    /// Set up a shot; `cache` holds what others have already built.
    pub fn new(source: &'a Source, shot: usize, cache: Cache, size: (usize, usize), spp: Option<f32>) -> Result<Take<'a>, Wrong> {
        let stage = source.film.stage(shot, cache).map_err(|e| source.report(e))?;
        Ok(Take { source, shot, stage, size, spp })
    }

    /// Film `frames` and hand each finished picture, as code values, to `out`.
    pub fn film(&mut self, frames: Range<usize>, clock: &Clock, answer: &Answer, out: impl FnMut(usize, &[V3]) -> Result<(), Wrong> + Send) -> Result<(), Wrong> {
        if let Some(flight) = self.stage.flight().map_err(|e| self.source.report(e))? {
            return self.fly(&flight, frames, clock, answer, out);
        }
        let Take { source, stage, size: (w, h), spp, .. } = self;
        let (w, h, spp, film) = (*w, *h, *spp, &source.film);
        let all = film.frames(self.shot);
        let slate = |f| Ok(Slate { letters: stage.titles(f)?, fade: film.fade(self.shot, f) });
        let mut slates = frames.clone().map(slate).collect::<Result<Vec<_>, _>>().map_err(|e| source.report(e))?;
        // Under a black card there is nothing to render. Any other picture is
        // cleaned with the help of the frames around it.
        let hidden = |f: usize| slates[f - frames.start].letters.iter().any(Title::covers);
        let shown: Vec<usize> = frames.clone().filter(|f| !hidden(*f)).collect();
        let mut traced: Vec<usize> = (0..all).filter(|f| shown.iter().any(|s| s.abs_diff(*f) <= REACH)).collect();
        let expected = spp.unwrap_or_else(|| CARE * effort::fewest(w, h));
        let mut cache = ShotCache::new(Some(still), ((w * h * all) as f32 * expected) as u64);
        let free = slates.iter().flat_map(|s| &s.letters).any(Title::is_free);
        let mut prepare = || {
            let metered = Metered::new(stage, all, w as f32 / h as f32, free, &mut cache)?;
            let tell = |n: &f32| answer.progress(format!("shot {}: {n} paths per pixel", self.shot + 1));
            let needed = || effort::needed(stage, all, (w, h), &metered.exposure, &mut cache).inspect(|(n, _)| tell(n));
            Ok((spp.map_or_else(needed, |n| Ok((n, Taken::new())))?, metered))
        };
        let prepared = clock.time("prepare", || (!shown.is_empty()).then(&mut prepare).transpose());
        let (tried, metered) = prepared.map_err(|e| source.report(e))?.unzip();
        if let Some(m) = &metered {
            m.settle(slates.iter_mut().flat_map(|s| &mut s.letters));
        }
        let exposure = metered.map(|m| m.exposure);
        let (spp, mut taken) = tried.unwrap_or((1.0, Taken::new()));
        let soon = taken.keys().next() <= traced.first().map(|f| f + REACH).as_ref();
        taken.retain(|f, _| traced.contains(f) && (soon || w * h <= SMALL));
        traced.retain(|f| !taken.contains_key(f));
        let shoot = move |f, scene: Scene, cache: &mut ShotCache| (clock.time("trace", || trace(&scene, cache, &effort::settings(f, (w, h), spp))), scene.look);
        let (window, looks) = (Window::new(all), HashMap::new());
        let cards = frames.zip(slates).map(|(f, slate)| (f, slate, shown.contains(&f)));
        if w * h >= LARGE {
            let (last, mut wrong) = (traced.last().copied(), None);
            let mut traced = traced.into_iter();
            let exposed = || {
                let f = traced.next()?;
                let scene = clock.time("scene", || stage.scene(f)).map_err(|e| wrong = Some(source.report(e))).ok()?;
                if last != Some(f) {
                    return Some(shoot(f, scene, &mut cache));
                }
                stage.release_shot(self.shot + 1 < film.shots.len());
                Some(shoot(f, scene, &mut std::mem::take(&mut cache)))
            };
            let done = Lab { clock, exposure, taken, exposed, window, looks }.develop(cards, (w, h), out);
            return wrong.map_or(done, Err);
        }
        thread::scope(|s| {
            let (build, built) = sync_channel(1);
            let (expose, exposed) = sync_channel(0);
            s.spawn(move || {
                for (f, scene) in built {
                    if expose.send(shoot(f, scene, &mut cache)).is_err() {
                        break;
                    }
                }
            });
            let lab = s.spawn(move || Lab { clock, exposure, taken, exposed: || exposed.recv().ok(), window, looks }.develop(cards, (w, h), out));
            for f in traced {
                let scene = clock.time("scene", || stage.scene(f)).map_err(|e| source.report(e))?;
                if build.send((f, scene)).is_err() {
                    break;
                }
            }
            drop(build);
            lab.join().expect("pictures are finished without panicking")
        })
    }

    /// The same for a shot of light on its way. All its pictures are sums over the
    /// same paths, which are the same too if only some `frames` are asked for.
    fn fly(&mut self, flight: &Flight, frames: Range<usize>, clock: &Clock, answer: &Answer, mut out: impl FnMut(usize, &[V3]) -> Result<(), Wrong>) -> Result<(), Wrong> {
        let Take { source, stage, size: (w, h), spp, .. } = self;
        let (w, h, film) = (*w, *h, &source.film);
        let all = film.frames(self.shot);
        let mut letters = frames.clone().map(|f| stage.titles(f)).collect::<Result<Vec<_>, _>>().map_err(|e| source.report(e))?;
        let free = letters.iter().flatten().any(Title::is_free);
        // The meter reads the light that there is when all of it has come.
        let metered = Metered::new(stage, all, w as f32 / h as f32, free, &mut ShotCache::new(Some(still), 0)).map_err(|e| source.report(e))?;
        metered.settle(letters.iter_mut().flatten());
        let scene = stage.scene(0).map_err(|e| source.report(e))?;
        let times: Vec<f32> = frames.clone().map(|f| f as f32 / film.fps).collect();
        let set = Settings { w, h, seed: 1, ..Settings::default() }.with_paths(spp.unwrap_or(PATHS).max(1.0));
        Flown::has_room(w * h, times.len())?;
        let mut flown = Flown::new(&scene, flight, &times, (all, film.fps), &mut ShotCache::exact(Some(still)), &set, clock, answer);
        for (k, (f, letters)) in frames.zip(letters).enumerate() {
            let look = clock.time("scene", || stage.look(f)).map_err(|e| source.report(e))?;
            let light = flown.picture(k, false, clock);
            let px = clock.time("develop", || {
                let mut px = develop(light, w, h, &metered.exposure, &scene.camera, &look, f as u32);
                titles(&mut px, w, h, &letters);
                fade(&mut px, film.fade(self.shot, f));
                px
            });
            out(f, &px)?;
        }
        Ok(())
    }
}

/// Where frames are cleaned and developed, in the order they come in.
struct Lab<'c, E> {
    clock: &'c Clock,
    /// None when nothing is to be seen.
    exposure: Option<Exposure>,
    /// Frames that were there before the film began. All others come in order.
    taken: Taken,
    /// The next frame that was traced, or nothing if there will be none.
    exposed: E,
    window: Window<Plate>,
    /// Looks of the frames in the window that are still to be developed.
    looks: HashMap<usize, Look>,
}

impl<E: FnMut() -> Option<(Frame, Look)>> Lab<'_, E> {
    /// Hand every frame to `out`, those black that are not `shown`, until the camera stops.
    fn develop(mut self, cards: impl Iterator<Item = (usize, Slate, bool)>, (w, h): (usize, usize), mut out: impl FnMut(usize, &[V3]) -> Result<(), Wrong>) -> Result<(), Wrong> {
        for (f, slate, shown) in cards {
            let mut px = if shown { self.picture(f, w, h) } else { Some(vec![V3::ZERO; w * h]) };
            let Some(px) = &mut px else { break };
            self.clock.time("develop", || {
                titles(px, w, h, &slate.letters);
                fade(px, slate.fade);
            });
            out(f, px)?;
        }
        Ok(())
    }

    /// What the camera saw in frame `f`, or nothing if it has stopped before.
    fn picture(&mut self, f: usize, w: usize, h: usize) -> Option<Vec<V3>> {
        let Lab { clock, exposure, taken, exposed, window, looks } = self;
        let next = |f| -> Result<Plate, ()> {
            let ready = |(raw, look): (Frame, Look)| (clock.time("denoise", || Plate::new(&raw)), look);
            let (plate, look) = taken.remove(&f).or_else(|| exposed().map(ready)).ok_or(())?;
            looks.insert(f, look);
            Ok(plate)
        };
        let (plates, mid) = window.around(f, next).ok()?;
        let look = looks.remove(&f).expect("came with its frame");
        let px = clock.time("denoise", || denoise(plates, mid));
        let exposure = (*exposure)?;
        Some(clock.time("develop", || develop(px, w, h, &exposure, &plates[mid].camera, &look, f as u32)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A film is the same whether its frames were taken for it or to find out how many
    /// paths it needs, and the latter are not taken again.
    #[test]
    fn frames_of_the_trial_are_those_of_the_film() {
        let source = Source::of("ball 5 red\nbox 60 1 60 at 0,-1,0\nlight left\nvoid\nshot .5s orbit 20");
        let size = (64, 36);
        let film = |frames: Range<usize>, spp: Option<f32>| {
            let (mut take, mut seen) = (Take::new(&source, 0, Cache::default(), size, spp).unwrap(), vec![]);
            let shoot = |_, px: &[V3]| {
                seen.push(px.to_vec());
                Ok(())
            };
            take.film(frames, &Clock::default(), &Answer::to(&|_| ()), shoot).unwrap();
            seen
        };
        let few = effort::fewest(size.0, size.1);
        let whole = film(0..12, Some(few));
        assert!(whole.len() == 12 && whole[2] != whole[9]);
        assert!(whole == film(0..12, None));
        assert!(whole[5..7] == film(5..7, None)[..]);

        let (mut stage, mut cache) = (source.film.stage(0, Cache::default()).unwrap(), ShotCache::default());
        let metered = Metered::new(&mut stage, 12, 16.0 / 9.0, false, &mut cache).unwrap();
        let (spp, taken) = effort::needed(&mut stage, 12, size, &metered.exposure, &mut cache).unwrap();
        assert!(spp == few && taken.keys().copied().eq(2..11), "{spp} {:?}", taken.keys());
    }

    /// Lamps that are to go on or off when a film says so: until then nothing changes, and
    /// from then on it gets lighter or darker, until all there is has come or gone. Some of
    /// its pictures by themselves are those of the whole film.
    #[test]
    fn lamps_go_on_and_off_when_the_film_says_so() {
        let film = |flight: &str, frames: Range<usize>| {
            let source = Source::of(&format!("box 60 1 60 at 0,-1,0\nbox 60 1 60 at 0,60,0\nbulb 4 lumens 500 at 0,40,0\nsky night\nlook ev100 5\ncamera 24mm f16 from 0,30,70 to 0,10,0\nshot 1s\n  flight {flight}"));
            let (mut take, mut seen) = (Take::new(&source, 0, Cache::default(), (32, 18), Some(32.0)).unwrap(), vec![]);
            let shoot = |_, px: &[V3]| {
                seen.push(px.iter().fold(0.0, |s, c| s + c.luma()) / px.len() as f32);
                Ok(())
            };
            take.film(frames, &Clock::default(), &Answer::to(&|_| ()), shoot).unwrap();
            seen
        };
        for (off, word) in [(false, "on"), (true, "off")] {
            let seen = film(&format!("8ns {word} after .5s"), 0..24);
            println!("{word}: {seen:?}");
            // Grain is another in every picture.
            let still = seen[..12].iter().all(|v| (v - seen[0]).abs() < 0.01 * seen[0].max(0.02));
            assert!(still, "the lamps go {word} too soon: {seen:?}");
            let [before, after] = [seen[6], seen[23]];
            assert!(if off { after < 0.1 * before } else { before < 0.1 * after }, "{word}: {before} before, {after} after");
            let last = film(&format!("8ns {word} after .5s"), 13..16);
            assert!(last.iter().zip(&seen[13..]).all(|(a, b)| (a - b).abs() < 1e-3 * after.max(before)), "{last:?} by themselves, {:?} in the film", &seen[13..16]);
        }
    }
}
