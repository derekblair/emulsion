//! What rays meet: surfaces, looked up together by material.

use super::MIDDLE;
use crate::bodies::{Crossing, Inside};
use crate::path::surface::{hair_bsdf, look_up, surface, Faces, Slots};
use crate::path::GROUP;
use crate::prepare::Prepared;
use em_base::{Fx8, Mx8, V3x8, LANES, V3};
use em_field::Machine;
use em_geo::Hit;
use em_scene::{Material, Slot};
use em_shade::{bsdf, Bsdf};
use std::array::from_fn;

/// Of gloss that sends on more than this hardly anything else is seen.
pub const METAL: f32 = 0.3;

/// Rays side by side, and what each has met.
#[derive(Default)]
pub struct Bunch {
    pub o: Vec<V3>,
    pub d: Vec<V3>,
    pub hit: Vec<Hit>,
    /// Way behind them when they set out, cm: how large a pixel has become.
    pub way: Vec<f32>,
    /// Clear bodies that they are inside of.
    pub inside: Vec<Inside>,
}

/// Up to eight of them at surfaces of one material.
pub struct Meeting<'m> {
    /// Spare lanes repeat the last ray; `lanes` leaves them out.
    pub idx: [u32; LANES],
    pub lanes: Mx8,
    pub m: &'m Material,
    pub faces: &'m Faces,
    pub over: Crossing,
    pub bsdf: Bsdf,
    /// The wide skirt around highlights of metal, and its share of them.
    pub skirt: Option<(bsdf::Bsdf, Fx8)>,
    slots: &'m Slots,
    group: usize,
    /// The ways of all rays.
    d: &'m [V3],
}

impl Bunch {
    pub fn len(&self) -> usize {
        self.d.len()
    }

    pub fn push(&mut self, o: V3, d: V3, way: f32, inside: Inside) {
        (self.o.push(o), self.d.push(d), self.way.push(way), self.inside.push(inside));
    }

    /// Look up all surfaces that these rays have met; `spread` is the growth of
    /// their footprint per cm.
    pub fn meet(&self, r: &Prepared, machine: &mut Machine, spread: f32, mut each: impl FnMut(&Meeting)) {
        let matter = &r.matter;
        let mut order: Vec<(u32, u32)> =
            (0..).zip(&self.hit).filter(|(_, h)| h.item != Hit::NONE).map(|(i, h)| (matter.material_at(h), i)).collect();
        if !order.is_sorted() {
            order.sort_unstable();
        }
        for same in order.chunk_by(|a, b| a.0 == b.0) {
            let m = &*matter.materials[same[0].0 as usize];
            for group in same.chunks(GROUP) {
                let idx = |k: usize| from_fn(|l| group[(k * LANES + l).min(group.len() - 1)].1);
                let count = group.len().div_ceil(LANES);
                let mut faces: Vec<Faces> = (0..count).map(|k| self.faces(r, &idx(k), spread)).collect();
                let slots = look_up(matter, machine, m, &mut faces);
                for (k, f) in faces.iter().enumerate() {
                    let idx = idx(k);
                    let over = Crossing::new(matter, m, f.item, f.outside, idx.map(|i| self.inside[i as usize]));
                    let d = V3x8::load_at(&self.d, &idx);
                    let mut of = surface(m, &slots, k);
                    let bsdf = if m.hair.is_some() {
                        hair_bsdf(m, &slots, k, Fx8::zero(), f, -d, over.eta)
                    } else {
                        Bsdf::new(&of, f.n, f.at.t, -d, over.eta)
                    };
                    let lanes = Mx8::first(group.len() - k * LANES);
                    let skirt = (m.drives(Slot::Haze) && (lanes & bsdf.albedo().1.max_comp().gt(Fx8::splat(METAL))).any()).then(|| {
                        of.pick_lobe(Fx8::zero());
                        (bsdf::Bsdf::new(&of, f.n, f.at.t, -d, over.eta), of.haze)
                    });
                    each(&Meeting { idx, lanes, m, faces: f, over, bsdf, skirt, slots: &slots, group: k, d: &self.d });
                }
            }
        }
    }

    fn faces(&self, r: &Prepared, idx: &[u32; LANES], spread: f32) -> Faces {
        let hits: [&Hit; LANES] = idx.map(|i| &self.hit[i as usize]);
        let way = Fx8::load_at(&self.way, idx) + Fx8::from_array(hits.map(|h| h.t));
        Faces::new(&r.matter, hits, V3x8::load_at(&self.d, idx), Fx8::splat(MIDDLE), way * spread)
    }
}

impl Meeting<'_> {
    /// Light that the surface sends out by itself.
    pub fn glow(&self) -> Option<V3x8> {
        let slot = |s: Slot| self.slots[s as usize][self.group];
        self.m.emits().then(|| V3x8::new(slot(Slot::EmitR), slot(Slot::EmitG), slot(Slot::EmitB)))
    }

    /// Where there is something at all: neither cut out nor owned by a body
    /// around it.
    pub fn solid(&self) -> Mx8 {
        let there = self.lanes & self.over.real;
        if self.m.drives(Slot::Opacity) { there & self.slots[Slot::Opacity as usize][self.group].ge(Fx8::splat(0.5)) } else { there }
    }

    /// Where it is a clear, smooth face that light goes on from in two ways.
    pub fn clear(&self) -> Mx8 {
        let bare = Mx8::splat(self.m.drives(Slot::Clear)) & self.bsdf.albedo().0.max_comp().lt(Fx8::splat(0.02));
        self.solid() & (self.bsdf.is_see_through() | bare)
    }

    /// The sides of the piece of the surface that is so many pixels wide to the viewer.
    pub fn area(&self, pixels: f32) -> [V3x8; 2] {
        let (d, n) = (V3x8::load_at(self.d, &self.idx), self.faces.ng);
        let across = d.cross(n);
        // Seen along the surface it has no such side: then any will do.
        let across = V3x8::select(across.len2().gt(Fx8::splat(1e-8)), across, self.faces.at.t).norm();
        let wide = self.faces.foot * (2.0 * pixels);
        [across * wide, n.cross(across) * (wide / d.dot(n).abs().max(Fx8::splat(0.02)))]
    }

    /// The side from which light counts; zero if it may come from all around.
    pub fn side(&self) -> V3x8 {
        if self.m.lets_light_through() { V3x8::zero() } else { self.faces.ng }
    }
}
