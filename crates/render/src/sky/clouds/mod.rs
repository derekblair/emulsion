//! Clouds: heaps with flat bases, a sheet torn into veils, streaks of ice high
//! above them, and the even grey deck of a dull day. Lengths are in kilometres.

mod deck;
mod heaps;
mod ice;
mod light;
mod march;
mod noise;
mod sheet;

use super::air::Air;
use super::canvas::{Layer, Paint, Tile, LEVELS, ROUND, SIDE};
use deck::Deck;
use em_base::{v3, Fx8, V3x8, V3};
use em_scene::Sky;
use heaps::{Heaps, HeapsBase};
use ice::Ice;
use light::Lamps;
use march::{march, shade, sunlit, trace, Droplets, Trace, LIT};
use sheet::Sheet;
use std::f32::consts::PI;
use std::sync::{Arc, OnceLock, RwLock};

const EARTH: f32 = 6360.0;
/// Beyond this distance the air hides everything.
const FAR: f32 = 140.0;
/// Height at which rising air begins to form heaps.
const BASE: f32 = 1.1;
/// Places of the sky that differ by less than this share are alike.
const ALIKE: f32 = 0.02;

/// Cached sun-independent trace and side-ambient depths for one corner of a
/// heap layer. `met.is_nan()` marks an unpopulated corner.
#[derive(Copy, Clone)]
struct HeapsSlot {
    met: f32,
    ts: [f32; LIT],
    /// `[amb0_pos, amb0_neg, amb1_pos, amb1_neg]` along `Lamps::side()`, or
    /// `NAN` when not yet stored for `TileData::side_key`.
    side: [f32; 4],
}

impl HeapsSlot {
    const UNSET: HeapsSlot = HeapsSlot { met: f32::NAN, ts: [0.0; LIT], side: [f32::NAN; 4] };
}

#[derive(Copy, Clone)]
struct IceSlot {
    tau: f32,
    middle: f32,
}

impl IceSlot {
    const UNSET: IceSlot = IceSlot { tau: f32::NAN, middle: 0.0 };
}

#[derive(Copy, Clone)]
struct DeckSlot {
    far: f32,
    thru: [f32; 3],
}

impl DeckSlot {
    const UNSET: DeckSlot = DeckSlot { far: f32::NAN, thru: [0.0; 3] };
}

struct TileData {
    heaps: Vec<Vec<HeapsSlot>>,
    side_key: Option<[u32; 3]>,
    ice: Vec<IceSlot>,
    deck: Vec<DeckSlot>,
}

struct TileGeo {
    data: RwLock<TileData>,
}

impl TileGeo {
    fn new(heaps: usize, has_ice: bool, has_deck: bool) -> TileGeo {
        let n = ACROSS * ACROSS;
        TileGeo {
            data: RwLock::new(TileData {
                heaps: (0..heaps).map(|_| vec![HeapsSlot::UNSET; n]).collect(),
                side_key: None,
                ice: if has_ice { vec![IceSlot::UNSET; n] } else { vec![] },
                deck: if has_deck { vec![DeckSlot::UNSET; n] } else { vec![] },
            }),
        }
    }
}

/// Sun-independent cloud geometry shared across frames of a shot while weather
/// stays fixed and the sun moves. Every cached quantity is bit-identical to
/// computing it fresh for a frame, so frame output never depends on render order.
pub struct WeatherCache {
    key: [u32; 4],
    heaps: Vec<Arc<HeapsBase>>,
    has_ice: bool,
    has_deck: bool,
    tiles: [OnceLock<Vec<OnceLock<TileGeo>>>; LEVELS],
}

impl WeatherCache {
    fn key(sky: &Sky) -> [u32; 4] {
        [sky.cumulus, sky.broken, sky.cirrus, sky.overcast].map(f32::to_bits)
    }

    fn new(sky: &Sky) -> Arc<WeatherCache> {
        let mut heaps = vec![];
        if sky.cumulus > 0.0 {
            heaps.push(HeapsBase::new(BASE, 1.7, 0.75, sky.cumulus, FAR));
        }
        if sky.broken > 0.0 {
            heaps.push(HeapsBase::new(2.3, 1.2, 0.35, sky.broken, FAR));
        }
        Arc::new(WeatherCache {
            key: Self::key(sky),
            heaps,
            has_ice: sky.cirrus > 0.0,
            has_deck: sky.overcast > 0.0,
            tiles: std::array::from_fn(|_| OnceLock::new()),
        })
    }

    fn tile(&self, level: usize, idx: usize) -> &TileGeo {
        let level_tiles = self.tiles[level].get_or_init(|| {
            let across = (ROUND << level) / SIDE;
            (0..across * across / 4).map(|_| OnceLock::new()).collect()
        });
        level_tiles[idx].get_or_init(|| TileGeo::new(self.heaps.len(), self.has_ice, self.has_deck))
    }
}

pub struct Clouds {
    air: Arc<Air>,
    sun: V3,
    /// Layers of droplets, the lowest first, with optional index into `weather.heaps`.
    layers: Vec<(Box<dyn Droplets>, Lamps, Option<usize>)>,
    ice: Option<Ice>,
    /// The deck, and which share of all that is above it hides.
    deck: Deck,
    share: f32,
    /// Shared sun-independent cloud layout and per-tile geometry cache.
    weather: Arc<WeatherCache>,
    /// Populate per-tile sun-independent geometry only when a moving sun is
    /// actually reusing a prior frame's weather; static-sun shots skip it.
    reuse: bool,
    /// Its luminance at the zenith.
    pub grey: V3,
    /// Height of the lowest of them all.
    pub low: f32,
}

/// Distance along a ray from the ground until it is `h` above the round earth.
fn reach(sin: Fx8, h: f32) -> Fx8 {
    let b = sin * EARTH;
    (b * b + (2.0 * EARTH * h + h * h)).sqrt() - b
}

/// Position on a ray, heights measured from the curved ground.
fn at(d: V3x8, t: Fx8) -> V3x8 {
    let flat = d.x * d.x + d.z * d.z;
    V3x8::new(d.x * t, d.y * t + t * t * flat * (0.5 / EARTH), d.z * t)
}

fn bits3(v: V3) -> [u32; 3] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
}

impl Clouds {
    /// Painter for the clouds of `sky`, or none on a clear day.
    #[cfg(test)]
    pub fn new(sky: &Sky, air: Arc<Air>) -> Option<Clouds> {
        Self::from_previous(sky, air, None)
    }

    /// Painter for the clouds of `sky`, reusing sun-independent heap layouts
    /// and tile geometry from `prev` when the weather has not changed.
    pub fn from_previous(sky: &Sky, air: Arc<Air>, prev: Option<&Clouds>) -> Option<Clouds> {
        if sky.overcast.max(sky.cumulus).max(sky.broken).max(sky.torn).max(sky.cirrus) <= 0.0 {
            return None;
        }
        let reuse = prev.is_some_and(|p| p.weather.key == WeatherCache::key(sky));
        let weather = prev
            .filter(|p| p.weather.key == WeatherCache::key(sky))
            .map(|p| p.weather.clone())
            .unwrap_or_else(|| WeatherCache::new(sky));
        let ground = sky.ground * (air.dome + air.direct * sky.sun.y.max(0.0)) * (1.0 / PI);
        let mut layers: Vec<(Box<dyn Droplets>, Lamps, Option<usize>)> = vec![];
        let mut heap_idx = 0usize;
        if sky.cumulus > 0.0 {
            let cloud = Box::new(Heaps::from_base(&weather.heaps[heap_idx], sky.sun));
            layers.push((cloud, Lamps::new(&air, sky.sun, 1.44, ground), Some(heap_idx)));
            heap_idx += 1;
        }
        if sky.broken > 0.0 {
            let cloud = Box::new(Heaps::from_base(&weather.heaps[heap_idx], sky.sun));
            layers.push((cloud, Lamps::new(&air, sky.sun, 2.54, ground), Some(heap_idx)));
        }
        if sky.torn > 0.0 {
            layers.push((Box::new(Sheet::new(sky.torn, sky.sun)), Lamps::new(&air, sky.sun, sheet::MIDDLE, ground), None));
        }
        // An overcast sky passes about a third of the light, as measured.
        let grey = (air.dome.luma() + air.direct.luma() * sky.sun.y.max(0.0)) * 0.35 / (PI * 7.0 / 9.0);
        let ice = (sky.cirrus > 0.0).then(|| Ice::new(sky.cirrus, sky.sun, &air));
        let grey = v3(0.97, 1.0, 1.05) * grey;
        let highest = if sky.overcast > 0.0 { deck::HIGH } else { ice::HIGH };
        let low = layers.iter().map(|(cloud, _, _)| cloud.span()[0]).fold(highest, f32::min);
        Some(Clouds { sun: sky.sun, layers, ice, deck: Deck::new(grey), share: sky.overcast, weather, reuse, grey, low, air })
    }

    /// Share of the sun or moon's light that passes all cloud layers apart
    /// from an overcast deck, along `d` resolved to `step` radians.
    pub fn pass(&self, d: V3x8, step: f32) -> Fx8 {
        let mut pass = Fx8::one();
        for (cloud, _, _) in &self.layers {
            pass = pass * march::pass(&**cloud, d, step);
        }
        if let Some(ice) = &self.ice {
            pass = pass * ice.pass(d, step);
        }
        d.y.gt(Fx8::zero()).select(pass, Fx8::one())
    }

    fn look(&self, d: V3x8, step: f32) -> (V3x8, Fx8) {
        let mut out = V3x8::zero();
        let mut pass = Fx8::one();
        // Light of a layer at distance `t` on its way through the air, of
        // which the sun shines on the first `sunlit` km.
        let mut behind_air = |light: V3x8, share: Fx8, t: Fx8, sunlit: Fx8| {
            if !share.gt(Fx8::zero()).any() {
                out += light;
                return;
            }
            let (gain, thru) = self.air.shaded8(d, t, sunlit, share);
            out += gain * share + thru * light;
        };
        for (cloud, lamps, _) in &self.layers {
            let met = march(&**cloud, d, step, lamps);
            behind_air(met.light * pass, pass * met.pass.inv(), met.far, sunlit(cloud.size(), met.far, d.dot(V3x8::splat(self.sun))));
            pass = pass * met.pass;
        }
        if let Some(ice) = &self.ice {
            let (light, thru, t) = ice.look(d, step);
            let share = pass * (Fx8::one() - thru);
            behind_air(light * share, share, t, t);
            pass = pass * thru;
        }
        if self.share > 0.0 {
            out += self.deck.look(d, step, &self.air) * (pass * self.share);
            pass = pass * (1.0 - self.share);
        }
        (out, pass)
    }
}

/// Corners from one row of a tile to the next.
const ACROSS: usize = SIDE + 1;

/// Every other corner of a tile, and those between them.
fn corners() -> (Vec<usize>, Vec<usize>) {
    (0..ACROSS * ACROSS).partition(|k| (k % ACROSS) % 2 + (k / ACROSS) % 2 == 0)
}

impl Clouds {
    /// Look at some corners of a tile without consulting the cross-frame cache.
    fn see(&self, dirs: &[V3], step: f32, corners: &[usize], out: &mut [Layer]) {
        for c in corners.chunks(8) {
            let (light, pass) = self.look(V3x8::from_lanes(|i| dirs[c[i.min(c.len() - 1)]]), step);
            for (i, &k) in c.iter().enumerate() {
                out[k] = Layer { light: light.lane(i), pass: pass.lane(i) };
            }
        }
    }

    /// Look at `corners` of a tile, reusing sun-independent heap traces, side
    /// ambient depths, cirrus optical depths and deck geometry cached in `geo`.
    fn see_cached(&self, geo: &TileGeo, dirs: &[V3], step: f32, corners: &[usize], out: &mut [Layer]) {
        let side_bits = self.layers.iter().find_map(|(_, l, slot)| slot.map(|_| bits3(l.side())));
        let mut hits = Vec::new();
        let mut misses = Vec::new();
        {
            let data = geo.data.read().unwrap();
            let side_ok = side_bits.is_some() && data.side_key == side_bits;
            for &k in corners {
                let d = dirs[k];
                let mut all_hit = true;
                for (cloud, _, slot) in &self.layers {
                    if let Some(hi) = *slot {
                        if !cloud.matches_uncut(d) || data.heaps[hi][k].met.is_nan() {
                            all_hit = false;
                            break;
                        }
                    }
                }
                if all_hit && self.ice.is_some() && data.ice[k].tau.is_nan() {
                    all_hit = false;
                }
                if all_hit && self.share > 0.0 && data.deck[k].far.is_nan() {
                    all_hit = false;
                }
                if all_hit {
                    hits.push(k);
                } else {
                    misses.push(k);
                }
            }
            for c in hits.chunks(8) {
                let lane_k: [usize; 8] = std::array::from_fn(|i| c[i.min(c.len() - 1)]);
                let d = V3x8::from_lanes(|i| dirs[lane_k[i]]);
                let mut out8 = V3x8::zero();
                let mut pass = Fx8::one();
                let mut behind_air = |light: V3x8, share: Fx8, t: Fx8, sunlit: Fx8| {
                    if !share.gt(Fx8::zero()).any() {
                        out8 += light;
                        return;
                    }
                    let (gain, thru) = self.air.shaded8(d, t, sunlit, share);
                    out8 += gain * share + thru * light;
                };
                for (cloud, lamps, slot) in &self.layers {
                    let met = if let Some(hi) = *slot {
                        let slots = &data.heaps[hi];
                        let tr = Trace {
                            met: Fx8::from_array(lane_k.map(|k| slots[k].met)),
                            ts: std::array::from_fn(|j| Fx8::from_array(lane_k.map(|k| slots[k].ts[j]))),
                        };
                        let cached_side = (side_ok && lane_k.iter().all(|&k| !slots[k].side[0].is_nan())).then(|| {
                            [
                                [Fx8::from_array(lane_k.map(|k| slots[k].side[0])), Fx8::from_array(lane_k.map(|k| slots[k].side[1]))],
                                [Fx8::from_array(lane_k.map(|k| slots[k].side[2])), Fx8::from_array(lane_k.map(|k| slots[k].side[3]))],
                            ]
                        });
                        shade(&**cloud, d, step, lamps, &tr, cached_side).0
                    } else {
                        march(&**cloud, d, step, lamps)
                    };
                    behind_air(met.light * pass, pass * met.pass.inv(), met.far, sunlit(cloud.size(), met.far, d.dot(V3x8::splat(self.sun))));
                    pass = pass * met.pass;
                }
                if let Some(ice) = &self.ice {
                    let tau = Fx8::from_array(lane_k.map(|k| data.ice[k].tau));
                    let middle = Fx8::from_array(lane_k.map(|k| data.ice[k].middle));
                    let (light, thru, t) = ice.shade(d, tau, middle);
                    let share = pass * (Fx8::one() - thru);
                    behind_air(light * share, share, t, t);
                    pass = pass * thru;
                }
                if self.share > 0.0 {
                    let far = Fx8::from_array(lane_k.map(|k| data.deck[k].far));
                    let thru = V3x8::from_lanes(|i| {
                        let [x, y, z] = data.deck[lane_k[i]].thru;
                        v3(x, y, z)
                    });
                    out8 += self.deck.shade(d, far, thru, &self.air) * (pass * self.share);
                    pass = pass * (1.0 - self.share);
                }
                for (i, &k) in c.iter().enumerate() {
                    out[k] = Layer { light: out8.lane(i), pass: pass.lane(i) };
                }
            }
        }
        if misses.is_empty() {
            return;
        }
        let mut pend_heaps: Vec<Vec<(usize, HeapsSlot)>> = (0..self.weather.heaps.len()).map(|_| Vec::new()).collect();
        let mut pend_ice: Vec<(usize, IceSlot)> = Vec::new();
        let mut pend_deck: Vec<(usize, DeckSlot)> = Vec::new();
        for c in misses.chunks(8) {
            let lane_k: [usize; 8] = std::array::from_fn(|i| c[i.min(c.len() - 1)]);
            let d = V3x8::from_lanes(|i| dirs[lane_k[i]]);
            let mut out8 = V3x8::zero();
            let mut pass = Fx8::one();
            let mut behind_air = |light: V3x8, share: Fx8, t: Fx8, sunlit: Fx8| {
                if !share.gt(Fx8::zero()).any() {
                    out8 += light;
                    return;
                }
                let (gain, thru) = self.air.shaded8(d, t, sunlit, share);
                out8 += gain * share + thru * light;
            };
            for (cloud, lamps, slot) in &self.layers {
                let met = if let Some(hi) = *slot {
                    let tr = trace(&**cloud, d, step, lamps.to_sun());
                    let (met, side) = shade(&**cloud, d, step, lamps, &tr, None);
                    for (i, &k) in c.iter().enumerate() {
                        if cloud.matches_uncut(dirs[k]) {
                            pend_heaps[hi].push((
                                k,
                                HeapsSlot {
                                    met: tr.met.lane(i),
                                    ts: std::array::from_fn(|j| tr.ts[j].lane(i)),
                                    side: [side[0][0].lane(i), side[0][1].lane(i), side[1][0].lane(i), side[1][1].lane(i)],
                                },
                            ));
                        }
                    }
                    met
                } else {
                    march(&**cloud, d, step, lamps)
                };
                behind_air(met.light * pass, pass * met.pass.inv(), met.far, sunlit(cloud.size(), met.far, d.dot(V3x8::splat(self.sun))));
                pass = pass * met.pass;
            }
            if let Some(ice) = &self.ice {
                let (tau, middle) = ice.depth(d, step);
                for (i, &k) in c.iter().enumerate() {
                    pend_ice.push((k, IceSlot { tau: tau.lane(i), middle: middle.lane(i) }));
                }
                let (light, thru, t) = ice.shade(d, tau, middle);
                let share = pass * (Fx8::one() - thru);
                behind_air(light * share, share, t, t);
                pass = pass * thru;
            }
            if self.share > 0.0 {
                let (far, thru) = Deck::geo(d, step);
                for (i, &k) in c.iter().enumerate() {
                    pend_deck.push((k, DeckSlot { far: far.lane(i), thru: thru.lane(i).to_array() }));
                }
                out8 += self.deck.shade(d, far, thru, &self.air) * (pass * self.share);
                pass = pass * (1.0 - self.share);
            }
            for (i, &k) in c.iter().enumerate() {
                out[k] = Layer { light: out8.lane(i), pass: pass.lane(i) };
            }
        }
        let mut data = geo.data.write().unwrap();
        if data.side_key.is_none() {
            data.side_key = side_bits;
        }
        let store_side = side_bits.is_some() && data.side_key == side_bits;
        for (hi, updates) in pend_heaps.into_iter().enumerate() {
            let slots = &mut data.heaps[hi];
            for (k, mut slot) in updates {
                if !store_side {
                    slot.side = [f32::NAN; 4];
                }
                slots[k] = slot;
            }
        }
        for (k, slot) in pend_ice {
            data.ice[k] = slot;
        }
        for (k, slot) in pend_deck {
            data.deck[k] = slot;
        }
    }

    /// Fill in what lies `between` corners that have been looked at, where these
    /// are alike. The others are left.
    fn fill(&self, dirs: &[V3], between: Vec<usize>, out: &mut [Layer]) -> Vec<usize> {
        let mut rest = Vec::new();
        let mut need = Vec::new();
        for k in between {
            let (dx, dy) = ((k % ACROSS) % 2, (k / ACROSS) % 2 * ACROSS);
            let near = [k - dx - dy, k + dx + dy, k - dx + dy, k + dx - dy].map(|k| out[k]);
            out[k] = Layer {
                light: (near[0].light + near[1].light + near[2].light + near[3].light) * 0.25,
                pass: (near[0].pass + near[1].pass + near[2].pass + near[3].pass) * 0.25,
            };
            let thick = near[0].pass.min(near[1].pass).min(near[2].pass).min(near[3].pass);
            let thin = near[0].pass.max(near[1].pass).max(near[2].pass).max(near[3].pass);
            if thin - thick > ALIKE {
                rest.push(k);
            } else if near[0] != near[1] || near[0] != near[2] || near[0] != near[3] {
                need.push((k, near));
            }
        }
        for chunk in need.chunks(8) {
            let d = V3x8::from_lanes(|l| dirs[chunk[l.min(chunk.len() - 1)].0]);
            let backs = self.air.sky8(d).to_lanes();
            for (i, &(k, near)) in chunk.iter().enumerate() {
                let back = backs[i];
                let l0 = (near[0].light + back * near[0].pass).luma();
                let l1 = (near[1].light + back * near[1].pass).luma();
                let l2 = (near[2].light + back * near[2].pass).luma();
                let l3 = (near[3].light + back * near[3].pass).luma();
                let dark = l0.min(l1).min(l2).min(l3);
                let bright = l0.max(l1).max(l2).max(l3);
                if bright - dark > ALIKE * bright {
                    rest.push(k);
                }
            }
        }
        // Preserve row-major order so adjacent corners stay packed in the same
        // eight-lane chunk during `see`.
        rest.sort_unstable();
        rest
    }
}

impl Paint for Arc<Clouds> {
    fn paint(&self, tile: &Tile) -> Vec<Layer> {
        (**self).paint(tile)
    }
    fn glance(&self, d: V3x8, width: f32) -> (V3x8, Fx8) {
        (**self).glance(d, width)
    }
}

impl Paint for Clouds {
    /// Most of a sky is smooth, and only edges need all of the corners. So every
    /// other one comes first, and those between them only where they differ.
    fn paint(&self, tile: &Tile) -> Vec<Layer> {
        let dirs = tile.directions();
        let mut out = vec![Layer::CLEAR; dirs.len()];
        let (first, between) = corners();
        if let Some((level, idx)) = self.reuse.then(|| tile.slot()).flatten() {
            let geo = self.weather.tile(level, idx);
            self.see_cached(geo, &dirs, tile.step(), &first, &mut out);
            let rest = self.fill(&dirs, between, &mut out);
            self.see_cached(geo, &dirs, tile.step(), &rest, &mut out);
        } else {
            self.see(&dirs, tile.step(), &first, &mut out);
            let rest = self.fill(&dirs, between, &mut out);
            self.see(&dirs, tile.step(), &rest, &mut out);
        }
        out
    }

    fn glance(&self, d: V3x8, width: f32) -> (V3x8, Fx8) {
        self.look(d, width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::v3;

    fn turned(up: f32, off: f32) -> V3 {
        let (e, a) = (up.to_radians(), off.to_radians());
        v3(e.cos() * a.sin(), e.sin(), -e.cos() * a.cos())
    }

    /// Light and share of passed light of a cloudy sky with the sun `up`
    /// degrees high, `off` degrees beside it and `high` above the horizon;
    /// and the light of the clear sky there.
    fn seen(up: f32, off: f32, high: f32) -> (f32, f32, f32) {
        let sky = Sky { sun: turned(up, 0.0), cumulus: 0.5, ..Sky::default() };
        let air = Arc::new(Air::new(sky.sun, V3::ONE, sky.haze, sky.ground));
        let d = turned(high, off);
        let clear = air.sky(d).luma();
        let (light, pass) = Clouds::new(&sky, air).expect("clouds").look(V3x8::splat(d), 0.001);
        (light.to_lanes()[0].luma(), pass.to_array()[0], clear)
    }

    /// Brightness of the thick clouds in a band of the sky, relative to the
    /// clear sky beside them.
    fn thick(up: f32, from: f32) -> f32 {
        let all = (0..60).map(|i| seen(up, from + (i % 12) as f32 * 1.5, 5.0 + (i / 12) as f32 * 2.0));
        let mut dense: Vec<f32> = all.filter(|s| s.1 < 0.02).map(|s| s.0 / s.2).collect();
        assert!(dense.len() > 8, "only {} views meet a cloud", dense.len());
        dense.sort_by(f32::total_cmp);
        dense[dense.len() / 2]
    }

    #[test]
    fn clouds_are_dark_against_a_low_sun_and_bright_opposite() {
        let (against, opposite) = (thick(4.0, 6.0), thick(8.0, 160.0));
        assert!(against < 0.7, "{against} of the sky beside them");
        assert!(opposite > 1.3, "{opposite} of the sky beside them");
    }

    #[test]
    fn the_sun_stays_clear() {
        for up in [3.0, 8.0, 20.0, 45.0, 70.0] {
            let (_, pass, _) = seen(up, 0.0, up);
            assert!(pass > 0.95, "only {pass} of the sun {up} degrees up gets through");
        }
    }

    /// Many corners of a tile need no look of their own, and nobody would see
    /// which.
    #[test]
    fn smooth_parts_are_painted_in_passing() {
        let sky = Sky { sun: turned(35.0, 0.0), cumulus: 0.4, cirrus: 0.35, ..Sky::default() };
        let air = Arc::new(Air::new(sky.sun, V3::ONE, sky.haze, sky.ground));
        let clouds = Clouds::new(&sky, air.clone()).expect("clouds");
        let (mut spared, mut off) = (0, vec![]);
        for col in [512, 1024, 3072, 5120] {
            let tile = Tile { round: 8192, col, row: 1600 };
            let (dirs, painted) = (tile.directions(), clouds.paint(&tile));
            let mut full = painted.clone();
            clouds.see(&dirs, tile.step(), &(0..dirs.len()).collect::<Vec<_>>(), &mut full);
            let between = corners().1;
            spared += between.len() - clouds.fill(&dirs, between, &mut full.clone()).len();
            let seen = |l: &Layer, d: V3| (l.light + air.sky(d) * l.pass).luma();
            off.extend(dirs.iter().zip(painted.iter().zip(&full)).map(|(d, (a, b))| (seen(a, *d) / seen(b, *d) - 1.0).abs()));
        }
        off.sort_by(f32::total_cmp);
        let worst = off[off.len() * 99 / 100];
        assert!(spared * 3 > off.len(), "only {spared} of {} corners are spared", off.len());
        assert!(worst < 0.025, "one in a hundred is off by {worst}");
    }

    /// Around the moon veils shine and what is thick is darker. Next to it veils
    /// are brighter by far, and bluish, with a brownish ring about that.
    #[test]
    fn a_torn_sheet_is_lit_from_behind() {
        let sky = Sky { sun: turned(10.0, 0.0), moon: true, torn: 0.5, ..Sky::default() };
        let air = Arc::new(Air::new(sky.sun, V3::ONE, sky.haze, sky.ground));
        let clouds = Clouds::new(&sky, air.clone()).expect("clouds");
        // What shows from so many degrees off: how much gets through, its light,
        // that of the clear sky there, and its share of blue over red.
        type Seen = (f32, f32, f32, f32);
        let ring = |off: f32| -> Vec<Seen> {
            let (a, b) = sky.sun.basis();
            let on = |k: usize| {
                let ((s, c), (t, u)) = (off.to_radians().sin_cos(), (k as f32 / 64.0 * 2.0 * PI).sin_cos());
                sky.sun * c + (a * t + b * u) * s
            };
            let look = |k: usize| {
                let (light, pass) = clouds.look(V3x8::splat(on(k)), 0.0004);
                let (light, pass) = (light.lane(0), pass.lane(0));
                let clear = air.sky(on(k));
                (pass, (light + clear * pass).luma(), clear.luma(), light.z / light.x.max(1e-9))
            };
            (0..64).map(look).collect()
        };
        let all: Vec<_> = (6..12).flat_map(|k| ring(k as f32)).collect();
        let mean = |of: &[&Seen], what: fn(&Seen) -> f32| of.iter().map(|s| what(s)).sum::<f32>() / of.len() as f32;
        let some = |from: f32, to: f32| all.iter().filter(|s| (from..to).contains(&s.0)).collect::<Vec<_>>();
        let (veils, thick) = (some(0.3, 0.7), some(0.0, 0.02));
        assert!(veils.len() > 20 && thick.len() > 20, "{} veils, {} thick ones", veils.len(), thick.len());
        let (bright, dark) = (mean(&veils, |s| s.1 / s.2), mean(&thick, |s| s.1 / s.2));
        assert!(bright > 1.2 && bright > 1.3 * dark, "veils {bright}, thick ones {dark} of the sky");
        let (near, far) = (ring(0.6), ring(5.0));
        let bright = mean(&veils, |s| s.1);
        let of = |ring: &[Seen], what| mean(&ring.iter().filter(|s| (0.1..0.8).contains(&s.0)).collect::<Vec<_>>(), what);
        let (lining, veil) = (of(&near, |s| s.1), of(&far, |s| s.1));
        assert!(lining > 3.0 * bright && lining > 2.0 * veil, "lining {lining}, veils {veil} and {bright}");
        let (inner, outer) = (of(&near, |s| s.3), of(&far, |s| s.3));
        assert!(inner > 1.3 * outer, "blue {inner} by the moon, {outer} around that");
    }

    #[test]
    fn static_sun_dome_leaves_weather_cache_unallocated() {
        let sky = Sky { sun: turned(25.0, 0.0), cumulus: 0.35, cirrus: 0.4, ..Sky::default() };
        let air = Arc::new(Air::new(sky.sun, V3::ONE, sky.haze, sky.ground));
        let clouds = Clouds::new(&sky, air).expect("clouds");
        let _ = clouds.paint(&Tile { round: 2048, col: 64, row: 128 });
        assert!(clouds.weather.tiles.iter().all(|l| l.get().is_none()));
    }
}
