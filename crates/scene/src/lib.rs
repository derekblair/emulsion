//! The scene description that connects the language to the renderer.
//!
//! Pure data: `em-lang` produces one `Scene` per frame, `em-render` consumes
//! it, neither knows about the other. Light is photometric: radiance colours
//! are linear Rec.709 whose luma is in cd/m^2, so the sun, a candle and a
//! computer screen can be entered at their measured values.

pub mod camera;
pub mod cloud;
pub mod flight;
pub mod light;
pub mod make;
pub mod material;
pub mod sound;
pub mod thing;
pub mod title;
pub mod water;

pub use camera::{Camera, Look, Response};
pub use cloud::{Density, Volume};
pub use flight::Flight;
pub use light::{Backdrop, Env, Haze, Light, LightShape, Sky};
pub use make::{Iris, Make};
pub use material::{Hair, Material, Medium, Slot, SLOTS};
pub use sound::Cue;
pub use thing::Thing;
pub use title::{Free, Title};
pub use water::Water;

use em_base::Xf;
use em_field::Input;
use em_geo::Shape;
use std::sync::Arc;

/// One placed object.
#[derive(Clone)]
pub struct Item {
    pub shape: Arc<Shape>,
    /// Object-to-world at shutter open and close.
    pub xf: [Xf; 2],
    /// Material per mesh slot; the last entry repeats for higher slots.
    pub materials: Vec<Arc<Material>>,
    /// Identity that is stable from frame to frame, for motion tracking.
    pub id: u64,
    /// Set when this object is the visible body of `Scene::lights[i]`.
    pub light: Option<u32>,
    /// Shadow rays ignore the object.
    pub no_shadow: bool,
    /// Seen in reflections and by its light, but not by the camera itself
    /// (studio lights standing in the picture).
    pub off_camera: bool,
}

/// Everything needed to render one frame.
#[derive(Clone, Default)]
pub struct Scene {
    pub items: Vec<Item>,
    pub lights: Vec<Light>,
    pub env: Env,
    pub haze: Option<Haze>,
    pub volumes: Vec<Volume>,
    pub waters: Vec<Water>,
    pub camera: Camera,
    pub look: Look,
    /// Seconds since the shot began, at mid-shutter.
    pub time: f32,
    /// Shutter duration in seconds (`0.0` for still frames).
    pub exposure: f32,
}

impl Scene {
    /// Its lights, and after them a lamp for every flame.
    pub fn lamps(&self) -> Vec<Light> {
        self.lights.iter().cloned().chain(self.volumes.iter().filter_map(|v| v.glow(self.time))).collect()
    }

    /// Whether nothing in this instant has volumes or time-varying materials.
    pub fn is_quiet(&self) -> bool {
        self.volumes.is_empty() && !self.items.iter().any(Item::changes)
    }

    /// Whether any single shape in the scene is large enough that holding
    /// multiple frames at once would spend substantial memory.
    pub fn is_heavy(&self) -> bool {
        self.items.iter().any(|i| i.shape.mesh.tri.len() > 100_000)
    }

    /// Whether a picture of the scene as it is `later` would be the same one:
    /// nothing has moved or changed, but for a camera that trembles a little.
    pub fn rests(&self, later: &Scene) -> bool {
        let alike = |(a, b): (&Item, &Item)| a.same(b);
        self.is_quiet()
            && later.is_quiet()
            && self.items.len() == later.items.len()
            && self.items.iter().zip(&later.items).all(alike)
            && self.waters == later.waters
            && self.camera.all_but(&later.camera)
            && self.is_lit_as(later)
    }

    /// What keeps light from being shown on its way through it, if nothing else
    /// may happen until `later`. How the picture is developed may change, and
    /// clouds and wisps may drift: nobody sees them do so.
    pub fn stirs(&self, later: &Scene) -> Option<Stir> {
        let env = |a: &Env, b: &Env| match (a, b) {
            (Env::Sky(a), Env::Sky(b)) => Sky { drift: a.drift, ..b.clone() } == *a,
            _ => a.same(b),
        };
        let haze = |a: Haze, b: Haze| a == Haze { drift: a.drift, ..b };
        let changed = |a: &[Item], b: &[Item]| a.len() != b.len() || !a.iter().zip(b).all(|(a, b)| a.same(b));
        if !self.volumes.is_empty() || !later.volumes.is_empty() {
            Some(Stir::Smoke)
        } else if !self.camera.all_but(&later.camera) {
            Some(Stir::Camera)
        } else if self.items.iter().chain(&later.items).any(Item::changes) || changed(&self.items, &later.items) || self.waters != later.waters {
            Some(Stir::Things)
        } else if self.lights != later.lights || !env(&self.env, &later.env) || self.haze.zip(later.haze).is_none_or(|(a, b)| !haze(a, b)) && self.haze != later.haze {
            Some(Stir::Light)
        } else {
            None
        }
    }

    /// Whether it gets the same light `later`, and is shown the same way: only things
    /// and the camera move.
    pub fn is_lit_as(&self, later: &Scene) -> bool {
        self.lights == later.lights
            && self.volumes.len() == later.volumes.len()
            && self.env.same(&later.env)
            && (self.haze, &self.look) == (later.haze, &later.look)
    }
}

/// What does not stand still.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Stir {
    /// Flames too.
    Smoke,
    Camera,
    Things,
    Light,
}

impl Item {
    /// Whether its material is one that is told the time.
    fn changes(&self) -> bool {
        self.materials.iter().any(|m| m.program.reads(Input::Time) || m.ripples.is_some())
    }

    fn same(&self, other: &Item) -> bool {
        let made = |a: &[Arc<Material>], b: &[Arc<Material>]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b));
        let told = |i: &Item| (i.id, i.xf, i.light, i.no_shadow, i.off_camera);
        Arc::ptr_eq(&self.shape, &other.shape) && told(self) == told(other) && made(&self.materials, &other.materials)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::V3;
    use em_field::Graph;

    fn thing() -> Item {
        let made = Arc::new(Material::default());
        Item { shape: Arc::new(Shape::new(em_geo::Mesh::default())), xf: [Xf::ID; 2], materials: vec![made], id: 1, light: None, no_shadow: false, off_camera: false }
    }

    #[test]
    fn a_scene_rests_until_something_in_it_changes() {
        let first = Scene { items: vec![thing()], lights: vec![], ..Scene::default() };
        let mut later = Scene { time: 2.0, ..first.clone() };
        assert!(first.rests(&later), "only the time has passed");
        later.items[0].xf[1] = Xf::translate(V3::X);
        assert!(!first.rests(&later), "a thing moves");
        let mut later = first.clone();
        later.camera.xf = first.camera.xf.map(|x| Xf::translate(V3::X * 0.2) * x);
        assert!(first.rests(&later), "the camera only trembles, two millimetres in a metre");
        later.camera.xf = first.camera.xf.map(|x| Xf::translate(V3::X * 5.0) * x);
        assert!(!first.rests(&later), "the camera moves");
        let mut later = first.clone();
        later.env = Env::Uniform(V3::ONE);
        assert!(!first.rests(&later), "it gets light");
        // The wind has clouds to carry, or nothing.
        let sky = |broken: f32, drift: V3| Env::Sky(Sky { broken, drift, ..Sky::default() });
        for (broken, rests) in [(0.0, true), (0.5, false)] {
            let [now, later] = [V3::ZERO, V3::X].map(|drift| Scene { env: sky(broken, drift), ..first.clone() });
            assert_eq!(now.rests(&later), rests, "{broken} of the sky is clouds");
        }
        // A material that is told the time may look different at any moment.
        let mut g = Graph::default();
        let t = g.input(Input::Time);
        let glows = Material { program: g.compile(&[t]), ..Material::default() };
        let mut first = first;
        first.items[0].materials = vec![Arc::new(glows)];
        assert!(!first.rests(&first.clone()));
    }
}
