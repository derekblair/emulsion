//! Things that light passes in a straight line: window panes, cut-out leaves,
//! sheer cloth. A shadow ray does not end at them, it only loses light.

use crate::matter::{Matter, Sight};
use crate::path::surface::{look_up, surface, Faces};
use crate::path::GROUP;
use em_base::{Fx8, V3x8, LANES, V3};
use em_field::Machine;
use em_geo::{Hit, Lines, Placed, Ray, World};
use em_scene::{Material, Slot};
use em_shade::bsdf::Bsdf;
use std::array::from_fn;

/// Layers that light may cross; hardly any is left after more.
pub const MOST: usize = 12;

pub struct Veils {
    /// The veils alone, and which item of the scene each of them is, in order.
    world: World,
    items: Vec<u32>,
}

impl Veils {
    pub fn new(veils: impl Iterator<Item = (u32, Placed)>) -> Veils {
        let (items, placed): (Vec<u32>, Vec<Placed>) = veils.unzip();
        Veils { world: World::new(placed), items }
    }

    pub fn has(&self, item: u32) -> bool {
        self.items.binary_search(&item).is_ok()
    }

    /// May any of them be in the way of some of these lines?
    pub fn between(&self, all: &Lines) -> bool {
        self.world.between(all, 0, |_| true).is_none()
    }

    /// Dim lines of sight through `m` by the veils they cross.
    pub fn dim(&self, m: &Matter, machine: &mut Machine, sights: &mut [&mut Sight]) {
        if self.items.is_empty() {
            return;
        }
        let mut live: Vec<(Ray, usize)> =
            (0..sights.len()).filter(|&i| !sights[i].is_dark()).map(|i| (sights[i].ray, i)).collect();
        for layer in 0..=MOST {
            let mut met: Vec<(u32, Hit, Ray, usize)> = vec![];
            for &(ray, i) in &live {
                let h = self.world.hit(ray, sights[i].s);
                if h.item != Hit::NONE {
                    let h = Hit { item: self.items[h.item as usize], ..h };
                    met.push((m.material_at(&h), h, ray, i));
                }
            }
            if layer == MOST {
                met.iter().for_each(|&(.., i)| sights[i].left = V3::ZERO);
                return;
            }
            met.sort_unstable_by_key(|&(mat, .., i)| (mat, i));
            live.clear();
            for same in met.chunk_by(|a, b| a.0 == b.0) {
                for part in same.chunks(GROUP) {
                    let looks = part.chunks(LANES).map(|part| {
                        let at = |l: usize| &part[l.min(part.len() - 1)];
                        let d = V3x8::from_lanes(|l| at(l).2.d);
                        let s = Fx8::from_array(from_fn(|l| sights[at(l).3].s));
                        (Faces::new(m, from_fn(|l| &at(l).1), d, s, Fx8::zero()), d)
                    });
                    let (mut faces, d): (Vec<Faces>, Vec<V3x8>) = looks.unzip();
                    let passed = let_by(m, machine, &m.materials[part[0].0 as usize], &mut faces, &d);
                    for (&(_, h, ray, i), left) in part.iter().zip(passed) {
                        sights[i].left = sights[i].left * left;
                        if !sights[i].is_dark() {
                            // Start behind this layer.
                            live.push((Ray { tmin: h.t * 1.000_01 + 1e-3, ..ray }, i));
                        }
                    }
                }
            }
        }
    }
}

/// Shares of light that surfaces of material `m` let by in the directions `d`.
fn let_by(matter: &Matter, machine: &mut Machine, m: &Material, faces: &mut [Faces], d: &[V3x8]) -> Vec<V3> {
    let slots = look_up(matter, machine, m, faces);
    let group = |(g, (f, d)): (usize, (&Faces, &V3x8))| {
        let solid = slots[Slot::Opacity as usize][g];
        let face = surface(m, &slots, g);
        let bsdf = Bsdf::new(&face, f.n, f.at.t, -*d, Fx8::splat(m.ior));
        // What a smear on the pane scatters does not go straight on.
        let across = if m.thin { bsdf.mirror_shares().1 * face.haze.inv() } else { V3x8::zero() };
        (V3x8::gray(solid.inv()) + across * solid).to_lanes()
    };
    faces.iter().zip(d).enumerate().flat_map(group).collect()
}
