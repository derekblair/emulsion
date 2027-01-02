//! `em look`: a few moments of a film as one picture.

use crate::answer::{Answer, End, Wrong};
use crate::args::Args;
use crate::bench::go_near;
use crate::clock::Clock;
use crate::describe::Picture;
use crate::flight::Flown;
use crate::json::{object, rounded};
use crate::memory;
use crate::metering::{Metered, Moments, SKETCHED, TRACED};
use crate::phrase::short;
use crate::plain;
use crate::report::complaints;
use crate::source::Source;
use em_base::{hash, png::Png, Aabb};
use em_lang::grain::Grain;
use em_lang::{Cache, Error, Film, Stage};
use em_paint::View;
use em_post::photo::{self, Remark};
use em_post::{develop, last, meter, still, titles, to_bytes};
use em_render::sketch::{sketch, Lack};
use em_render::{render as trace, Frame, Settings, ShotCache};
use std::collections::HashSet;

/// Differences from photographs told per picture.
const REMARKS: usize = 3;

/// Width of a picture by itself, and of all that stand side by side.
pub const ALONE: usize = 960;
pub const ABREAST: usize = 1600;

/// Which moments of which shots to show: the middle of each, unless times are
/// given. Those count from the start of the film, or of the only shot.
pub fn moments(film: &Film, shots: Vec<usize>, times: Option<Vec<f32>>) -> Vec<(usize, Vec<f32>)> {
    let Some(times) = times else {
        return shots.into_iter().map(|s| (s, vec![film.shots[s].dur * 0.5])).collect();
    };
    if let [only] = shots[..] {
        return vec![(only, times)];
    }
    let within = |s: usize| {
        let (start, last) = (film.before(s), s + 1 == film.shots.len());
        let times = times.iter().map(|t| t.max(0.0)).filter(|t| *t >= start && (*t < film.before(s + 1) || last));
        (s, times.map(|t| t - start).collect::<Vec<_>>())
    };
    shots.into_iter().map(within).filter(|(_, times)| !times.is_empty()).collect()
}

/// Pictures of one size on one page, row by row.
struct Sheet {
    w: usize,
    h: usize,
    /// How many there will be, and how many side by side.
    count: usize,
    cols: usize,
    /// The bytes of each, and what it shows.
    pictures: Vec<(Vec<u8>, String)>,
    /// A line where there is none.
    black: Vec<u8>,
}

impl Sheet {
    fn new(count: usize, cols: usize, (w, h): (usize, usize)) -> Sheet {
        Sheet { w, h, count, cols, pictures: vec![], black: vec![0; w * 3] }
    }

    fn add(&mut self, rgb: Vec<u8>, shows: String) {
        self.pictures.push((rgb, shows));
    }

    fn size(&self) -> (usize, usize) {
        (self.cols * self.w, self.count.div_ceil(self.cols) * self.h)
    }

    /// Line `y` of the page, as the lines of the pictures that lie side by side there.
    fn line(&self, y: usize) -> impl Iterator<Item = &[u8]> {
        let (first, y, wide) = (y / self.h * self.cols, y % self.h, self.w * 3);
        (first..first + self.cols).map(move |k| self.pictures.get(k).map_or(&self.black[..], |(rgb, _)| &rgb[y * wide..][..wide]))
    }

    fn write(&self, path: &str) -> Result<(), String> {
        let (wide, high) = self.size();
        let write = || {
            let mut png = Png::new(std::fs::File::create(path)?, wide, high)?;
            (0..high).try_for_each(|y| png.row(self.line(y)))?;
            png.end()
        };
        write().map_err(|e| format!("{path}: {e}"))
    }

    /// Its size, and what stands where.
    fn told(&self) -> String {
        let (wide, high) = self.size();
        let order = if self.pictures.len() > 1 { "row by row " } else { "" };
        let shows: Vec<&str> = self.pictures.iter().map(|p| &p.1[..]).collect();
        format!("{wide}x{high} shows {order}{}", shows.join(", "))
    }
}

/// How pictures are made: drawn as sketches, or traced with so many paths per pixel.
#[derive(Copy, Clone, PartialEq)]
enum Way {
    Sketch,
    Trace(f32),
}

/// Paths per pixel of a picture that stands in for a sketch.
const INSTEAD: f32 = 0.25;

/// What is to be seen of a shot.
struct Order<'a> {
    film: &'a Film,
    shot: usize,
    /// Some of its frames, as pictures of this size, or `part` of each.
    frames: Vec<usize>,
    size: (usize, usize),
    part: &'a [f32],
    raw: bool,
    /// The number of a reference, if these are to be such.
    exact: Option<f32>,
    /// Is the light the same all along the shot?
    steady: bool,
    /// Describe the rendered picture in words (only for a single filmed shot).
    describe: bool,
    /// True on the last shot of the run so static shapes can be freed before denoising.
    last_shot: bool,
}

/// A picture, what sets it apart from photographs, and its description in words when asked.
struct Shown {
    rgb: Vec<u8>,
    remarks: Vec<Remark>,
    picture: Option<Picture>,
}

impl Order<'_> {
    /// The pictures, or what they have that cannot be shown this way.
    fn fill(&self, stage: &mut Stage, way: Way, answer: &Answer) -> Result<Result<Vec<Shown>, Lack>, Vec<Error>> {
        let (w, h) = self.size;
        let (spp, see) = match way {
            Way::Sketch => (1.0, &SKETCHED),
            Way::Trace(spp) => (spp, &TRACED),
        };
        let mut cache = ShotCache::new(Some(still), ((w * h * self.frames.len()) as f32 * spp) as u64);
        let mut letters = self.frames.iter().map(|f| stage.titles(*f)).collect::<Result<Vec<_>, _>>()?;
        let free = letters.iter().flatten().any(|t| t.is_free());
        // A lone steady sketch meters its own frame, so the other moments are never built.
        let quick_alone = way == Way::Sketch
            && self.frames.len() == 1
            && self.part.is_empty()
            && self.steady
            && !self.film.shots[self.shot].flies()
            && !free;
        let (metered, mut middle) = if quick_alone {
            (None, None)
        } else {
            let mut to_meter = if self.describe { Moments::new_with_cast(stage, self.film.frames(self.shot))? } else { Moments::new(stage, self.film.frames(self.shot))? };
            // Where one picture of a shot tells the meter all, that may be the one
            // asked for. For a sketch it is enough that the light stays the same.
            let tells = if way == Way::Sketch { self.steady } else { to_meter.show_in_any((w * h) as f32 * spp) };
            let alone = self.frames.len() == 1 && self.part.is_empty() && tells && !self.film.shots[self.shot].flies();
            let metered = if alone && !free {
                None
            } else {
                match Metered::by(&mut to_meter, stage, w as f32 / h as f32, free, &mut cache, see)? {
                    Ok(metered) => {
                        metered.settle(letters.iter_mut().flatten());
                        Some(metered.exposure)
                    }
                    Err(lack) => return Ok(Err(lack)),
                }
            };
            // Mostly the middle of the shot is what is asked for, and that is made.
            let middle = Some(to_meter.middle()).filter(|m| self.frames.contains(&m.0));
            (metered, middle)
        };
        if self.exact.is_some() {
            cache = ShotCache::exact(Some(still));
        }
        let mut all = vec![];
        // Light on its way is traced once for all of them.
        let flight = stage.flight()?.filter(|_| way != Way::Sketch);
        let mut flown = None;
        if let Some(flight) = &flight {
            let mut scene = stage.scene(0)?;
            go_near(&mut scene.camera, self.part);
            let times: Vec<f32> = self.frames.iter().map(|f| *f as f32 / self.film.fps).collect();
            let seed = self.exact.map_or(0, |n| hash::combine(n as u32, 0)).wrapping_add(1);
            let set = Settings { w, h, seed, ..Settings::default() }.with_paths(spp.max(1.0));
            let mut cache = ShotCache::exact(Some(still));
            flown = Some(Flown::new(&scene, flight, &times, (self.film.frames(self.shot), self.film.fps), &mut cache, &set, &Clock::default(), answer));
        }
        for (k, (&f, letters)) in self.frames.iter().zip(letters).enumerate() {
            let made = middle.take_if(|m| m.0 == f);
            let (mut scene, cast) = match made {
                Some((_, Some(s), c)) if !self.describe || c.is_some() => (s, c),
                _ if self.describe => {
                    let (s, c) = stage.scene_with_cast(f)?;
                    (s, Some(c))
                }
                _ => (stage.scene(f)?, None),
            };
            go_near(&mut scene.camera, self.part);
            let seed = self.exact.map_or(0, |n| hash::combine(n as u32, 0)).wrapping_add(f as u32 + 1);
            let set = Settings { w, h, seed, exact: self.exact.is_some(), ..Settings::default() }.with_paths(spp);
            let (camera, look) = (scene.camera.clone(), scene.look.clone());
            let exposed = |seen: &Frame| metered.unwrap_or_else(|| meter(std::slice::from_ref(seen), &look));
            let (light, exposure, item, item_step, blur) = if way == Way::Sketch {
                match sketch(&scene, &mut cache, &set) {
                    Ok(s) => (s.px, exposed(&s.small), if self.describe { s.item } else { vec![] }, s.item_step, if self.describe { s.blur } else { vec![] }),
                    Err(lack) => return Ok(Err(lack)),
                }
            } else if let Some(flown) = &mut flown {
                let light = flown.picture(k, self.raw || self.exact.is_some(), &Clock::default());
                let (item, blur) = if self.describe {
                    let (it, bl) = flown.items();
                    (it.to_vec(), bl.to_vec())
                } else {
                    (vec![], vec![])
                };
                (light, metered.expect("has been metered with all lamps on"), item, 1, blur)
            } else {
                if k + 1 == self.frames.len() {
                    stage.release_shot(!self.last_shot);
                }
                let mut raw = trace(&scene, &mut cache, &set);
                let exposure = exposed(&raw);
                drop(scene);
                if k + 1 == self.frames.len() {
                    cache = ShotCache::new(None, 0);
                }
                if self.raw || self.exact.is_some() {
                    let (item, blur) = if self.describe { (std::mem::take(&mut raw.item), std::mem::take(&mut raw.guides.blur)) } else { (vec![], vec![]) };
                    (raw.into_beauty(), exposure, item, 1, blur)
                } else {
                    let (item, blur) = if self.describe { (std::mem::take(&mut raw.item), raw.guides.blur.clone()) } else { (vec![], vec![]) };
                    raw.item = vec![];
                    raw.pos = vec![];
                    (last(raw), exposure, item, 1, blur)
                }
            };
            let mut px = develop(light, w, h, &exposure, &camera, &look, f as u32);
            let mut rgb = to_bytes(&px, f as u32);
            let (remarks, picture) = if let Some(cast) = cast.filter(|_| self.describe) {
                let (remarks, whole) = photo::unlike_and_whole(&rgb, w, h, way == Way::Sketch, &item, item_step);
                let pic = Picture::of(&rgb, w, h, &camera, &cast, &item, item_step, &blur, &whole);
                (remarks, Some(pic))
            } else {
                (photo::unlike(&rgb, w, h, way == Way::Sketch), None)
            };
            if !letters.is_empty() {
                titles(&mut px, w, h, &letters);
                rgb = to_bytes(&px, f as u32);
            }
            all.push(Shown { rgb, remarks, picture });
        }
        Ok(Ok(all))
    }
}

pub fn look(args: &Args, answer: &Answer) -> Result<End, Wrong> {
    let source = Source::open(args)?;
    let film = &source.film;
    let moments = moments(film, source.shots(args)?, args.list("at"));
    if plain::is_asked(args) {
        return plain::look(args, answer, &source, moments);
    }
    let count = moments.iter().map(|m| m.1.len()).sum::<usize>();
    let cols = (count as f32).sqrt().ceil() as usize;
    let default = if count == 1 { ALONE } else { ABREAST / cols };
    let size = args.size((default, default * film.h / film.w));
    memory::holds(size.0, size.1, memory::ALONE)?;
    let part = args.list("zoom").unwrap_or_default();
    let quick = args.on("quick");
    if let Some(other) = ["spp", "raw", "exact"].into_iter().find(|o| quick && args.on(o)) {
        return Err(format!("--quick finds its own way to a picture: leave out --{other}").into());
    }
    let mut sheet = Sheet::new(count, cols, size);
    let mut single_picture: Option<Picture> = None;
    let mut advised = HashSet::new();
    let mut cache = Cache::default();
    cache.coarse = quick;
    // A stage for sketches has rougher shapes and neither steam nor smoke. What has
    // to be traced after all is built anew, and shares nothing with it.
    let mut whole = Cache::default();
    let shots_total = moments.len();
    for (shot_idx, (s, moments)) in moments.into_iter().enumerate() {
        if film.proofread_first(s) {
            let faults = film.proofread_shot(s);
            if !faults.is_empty() {
                return Err(if film.shots.len() == 1 { source.report_mended(faults) } else { source.report(faults) });
            }
        }
        let frames = film.frames(s);
        // Times are told as they are asked for.
        let from = if args.on("shot") { 0.0 } else { film.before(s) };
        let mut stage = if quick {
            let (w, h, part) = (size.0, size.1, &part);
            film.stage_for_sketch(s, std::mem::take(&mut cache), move |cams| {
                let views: Vec<View> = cams
                    .iter()
                    .map(|c| {
                        let mut c = c.clone();
                        go_near(&mut c, part);
                        View::of(&c)
                    })
                    .collect();
                move |b: &Aabb| views.iter().map(|v| v.leeway(b, w, h)).fold(f32::INFINITY, f32::min)
            })
            .map_err(|e| source.report(e))?
        } else {
            film.stage(s, std::mem::take(&mut cache)).map_err(|e| source.report(e))?
        };
        // A card has nothing in it that was filmed.
        let filmed = !film.shots[s].card;
        let steady = {
            let survey = stage.survey_for_look().map_err(|e| source.report(e))?;
            for c in complaints(&survey).iter().filter(|_| filmed) {
                answer.remark(format!("! shot {}: {c}", s + 1));
            }
            survey.steady
        };
        let mut frames: Vec<usize> = moments.iter().map(|t| ((t * film.fps) as usize).min(frames - 1)).collect();
        if film.shots[s].flies() {
            // Light that has come is added up, picture after picture.
            frames.sort_unstable();
        }
        let order = Order { film, shot: s, frames, size, part: &part, raw: args.on("raw"), exact: args.num("exact"), steady, describe: count == 1 && filmed, last_shot: shot_idx + 1 == shots_total };
        let first = if quick { Way::Sketch } else { Way::Trace(args.num("spp").expect("has a default")) };
        let shown = match order.fill(&mut stage, first, answer).map_err(|e| source.report(e))? {
            Ok(shown) => {
                if quick && film.shots[s].flies() {
                    answer.remark(format!("  shot {}: a sketch knows no light on its way, and shows all of it", s + 1));
                }
                shown
            }
            Err(lack) => {
                answer.remark(format!("  shot {}: traced with a quarter path per pixel, as a sketch cannot show {lack}", s + 1));
                let mut stage = film.stage(s, std::mem::take(&mut whole)).map_err(|e| source.report(e))?;
                let shown = order.fill(&mut stage, Way::Trace(INSTEAD), answer).map_err(|e| source.report(e))?;
                whole = std::mem::take(&mut stage.cache);
                shown.expect("a traced picture lacks nothing")
            }
        };
        for (f, shown) in order.frames.iter().zip(shown) {
            let t = from + *f as f32 / film.fps;
            let moment = format!("shot {} at {} s", s + 1, short(t));
            answer.item("pictures", object([("shot", (s + 1).into()), ("seconds", rounded(t))]));
            for r in shown.remarks.iter().take(REMARKS).filter(|_| filmed) {
                // What to make of it is told once. Only what is a mistake for
                // certain is marked as one.
                let new = advised.insert(r.advice.clone());
                answer.remark(format!("{} {moment}: {}", if r.grave { "!" } else { " " }, if new { r.to_string() } else { r.seen.clone() }));
            }
            sheet.add(shown.rgb, moment);
            if shown.picture.is_some() {
                single_picture = shown.picture;
            }
        }
        cache = std::mem::take(&mut stage.cache);
        cache.grain = Grain::default();
    }
    let out = args.get("o").expect("has a default");
    sheet.write(out)?;
    answer.file(out);
    let (wide, high) = sheet.size();
    answer.fact("width", wide);
    answer.fact("height", high);
    let mut line = format!("{out} {} of the {}", sheet.told(), if args.on("shot") { "shot" } else { "film" });
    if let Some(pic) = &single_picture {
        pic.emit_data(answer);
        for extra in pic.lines() {
            line.push('\n');
            line.push_str(&extra);
        }
    }
    answer.line(line);
    Ok(End::Good)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_looked_up_in_their_shots() {
        let film = Film::compile("void\nshot 2s\nshot 3s").unwrap();
        let of = |shots: &[usize], times: &[f32]| moments(&film, shots.to_vec(), (!times.is_empty()).then(|| times.to_vec()));
        assert_eq!(of(&[0, 1], &[]), [(0, vec![1.0]), (1, vec![1.5])]);
        assert_eq!(of(&[0, 1], &[4.0, 0.5, 2.0]), [(0, vec![0.5]), (1, vec![2.0, 0.0])]);
        assert_eq!(of(&[1], &[0.5]), [(1, vec![0.5])]);
        // What lies before the film or after it is its first or last picture.
        assert_eq!(of(&[0, 1], &[-1.0, 9.0]), [(0, vec![0.0]), (1, vec![7.0])]);
    }

    /// What a sketch cannot show looks as if nobody had asked for a sketch: round
    /// things are as round, and what steams does.
    #[test]
    fn what_no_sketch_can_show_is_traced_as_ever() {
        let dir = std::env::temp_dir().join(format!("em-instead-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let film = dir.join("mist.em");
        std::fs::write(&film, "ground sand\nhaze 3m\nball 30 red at 0,30,0\nshot 1s 50mm f8 from 0,60,300 to 0,30,0 still").unwrap();
        let of = |way: &[&str], name: &str| {
            let out = dir.join(name);
            let words = ["look", film.to_str().unwrap(), "--size", "96x54", "-o", out.to_str().unwrap()];
            look(&Args::parse(words.iter().chain(way).map(|w| w.to_string())).unwrap(), &Answer::to(&|_| ())).unwrap();
            std::fs::read(out).unwrap()
        };
        let same = of(&["--quick"], "quick.png") == of(&["--spp", "0.25"], "traced.png");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(same);
    }

    /// A part of a sketch that is looked at from near shows what a large one shows there.
    #[test]
    fn a_part_of_a_sketch_is_a_part_of_a_large_one() {
        let film = Film::compile("studio\nball 5 red\nmug at -14,0\nshot 1s 50mm f8 on ball up 20 still").unwrap();
        let mut stage = film.stage(0, Cache::default()).unwrap();
        let of = |scene: &em_scene::Scene, w: usize| sketch(scene, &mut ShotCache::default(), &Settings { w, h: w / 2, ..Settings::default() }).unwrap().px;
        let mut scene = stage.scene(0).unwrap();
        let large = of(&scene, 576);
        go_near(&mut scene.camera, &[3.0]);
        let near = of(&scene, 192);
        // By squares of eight pixels: each picture has places of its own.
        let light = |px: &[em_base::V3], w: usize, (x, y): (usize, usize)| {
            (0..64).map(|i| px[(y + i / 8) * w + x + i % 8].luma()).sum::<f32>()
        };
        let off = |aside: usize| {
            let one = |i: usize| {
                let (x, y) = (i % 24 * 8, i / 24 * 8);
                (light(&near, 192, (x, y)) / light(&large, 576, (x + aside, y + 96))).ln().abs()
            };
            (0..24 * 12).map(one).sum::<f32>() / (24.0 * 12.0)
        };
        let (there, beside) = (off(192), off(192 + 8));
        println!("{there:.3} {beside:.3}");
        assert!(there < 0.15 && there < 0.6 * beside, "{there}, and {beside} beside it");
    }

    #[test]
    fn a_sheet_tells_what_stands_where() {
        let mut sheet = Sheet::new(3, 2, (4, 2));
        for k in 1..4u8 {
            sheet.add(vec![k; 4 * 2 * 3], format!("shot {k}"));
        }
        assert_eq!(sheet.told(), "8x4 shows row by row shot 1, shot 2, shot 3");
        let at = |x: usize, y: usize| sheet.line(y).flatten().copied().nth(x * 3).unwrap();
        assert_eq!([at(0, 0), at(3, 1), at(4, 0), at(7, 1), at(0, 2), at(3, 3), at(4, 2)], [1, 1, 2, 2, 3, 3, 0]);
    }
}
