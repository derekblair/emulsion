//! One shot being filmed, from its statements to finished pictures.
//!
//! For light scenes the next frame is built while the current one is traced;
//! tracing and denoising run in turn on the same worker so their working sets
//! never overlap.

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
use em_render::{render as trace, Settings, ShotCache};
use em_scene::{Flight, Look, Scene, Title};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::mpsc::{sync_channel, Receiver, RecvError};
use std::sync::{Condvar, Mutex};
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
    pub fn film(&mut self, frames: Range<usize>, clock: &Clock, answer: &Answer, mut out: impl FnMut(usize, &[V3]) -> Result<(), Wrong> + Send) -> Result<(), Wrong> {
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
        let last_traced = traced.last().copied();
        let gate = (Mutex::new(false), Condvar::new());
        let gate_ref = &gate;
        thread::scope(|s| {
            let (build, built) = sync_channel::<(usize, Scene)>(1);
            let lab = s.spawn(move || {
                let mut lab = Lab {
                    clock,
                    exposure,
                    taken,
                    built,
                    gate: gate_ref,
                    pending_gate: false,
                    cache,
                    last_traced,
                    size: (w, h),
                    spp,
                    window: Window::new(all),
                    looks: HashMap::new(),
                };
                for (f, slate) in frames.zip(slates) {
                    let mut px = match shown.contains(&f) {
                        true => lab.picture(f, w, h),
                        false => Some(vec![V3::ZERO; w * h]),
                    };
                    let Some(px) = &mut px else { break };
                    clock.time("develop", || {
                        titles(px, w, h, &slate.letters);
                        fade(px, slate.fade);
                    });
                    out(f, px)?;
                }
                Ok(())
            });
            let total = traced.len();
            for (idx, f) in traced.into_iter().enumerate() {
                let scene = clock.time("scene", || stage.scene(f)).map_err(|e| source.report(e))?;
                let wait = scene.is_heavy() && idx + 1 < total;
                if wait {
                    *gate.0.lock().unwrap() = true;
                }
                if build.send((f, scene)).is_err() {
                    break;
                }
                if wait {
                    let mut busy = gate.0.lock().unwrap();
                    while *busy {
                        busy = gate.1.wait(busy).unwrap();
                    }
                }
            }
            drop(build);
            stage.release_shot(self.shot + 1 < film.shots.len());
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

/// Where frames are traced, cleaned and developed, in the order they come in.
struct Lab<'c> {
    clock: &'c Clock,
    /// None when nothing is to be seen.
    exposure: Option<Exposure>,
    /// Frames that were there before the film began. All others come in order.
    taken: Taken,
    built: Receiver<(usize, Scene)>,
    gate: &'c (Mutex<bool>, Condvar),
    pending_gate: bool,
    cache: ShotCache,
    last_traced: Option<usize>,
    size: (usize, usize),
    spp: f32,
    window: Window<Plate>,
    /// Looks of the frames in the window that are still to be developed.
    looks: HashMap<usize, Look>,
}

impl Drop for Lab<'_> {
    fn drop(&mut self) {
        let mut busy = self.gate.0.lock().unwrap();
        *busy = false;
        self.gate.1.notify_all();
    }
}

impl Lab<'_> {
    /// What the camera saw in frame `f`, or nothing if it has stopped before.
    fn picture(&mut self, f: usize, w: usize, h: usize) -> Option<Vec<V3>> {
        let Lab { clock, exposure, taken, built, gate, pending_gate, cache, last_traced, size, spp, window, looks } = self;
        let next = |f| -> Result<Plate, RecvError> {
            if let Some((plate, look)) = taken.remove(&f) {
                looks.insert(f, look);
                return Ok(plate);
            }
            if *pending_gate {
                *pending_gate = false;
                let mut busy = gate.0.lock().unwrap();
                if *busy {
                    *busy = false;
                    gate.1.notify_one();
                }
            }
            let (got, scene) = built.recv()?;
            debug_assert_eq!(got, f);
            let (raw, look) = {
                let raw = clock.time("trace", || trace(&scene, cache, &effort::settings(got, *size, *spp)));
                (raw, scene.look)
            };
            if *last_traced == Some(got) {
                *cache = ShotCache::new(None, 0);
            }
            let plate = clock.time("denoise", || Plate::new(&raw));
            drop(raw);
            *pending_gate = true;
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
