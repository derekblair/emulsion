//! Surface description: a compiled program feeding a fixed set of slots.

use em_base::V3;
use em_field::Program;
use em_geo::ripples::Ripples;
use std::sync::Arc;

/// Inputs of the surface model. Multi-component quantities take consecutive slots.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Slot {
    /// Diffuse albedo, or reflectance at normal incidence where metallic.
    ColorR,
    ColorG,
    ColorB,
    /// Perceptual roughness of the base interface, 0 mirror to 1 matte.
    Rough,
    /// Share of the highlight that belongs to a second, much wider lobe.
    Haze,
    Metal,
    /// Strength of the dielectric highlight; 1 is what the index of refraction implies.
    Spec,
    /// 0 isotropic to 1 strongly brushed along the u direction.
    Aniso,
    /// Clear varnish layer: weight and roughness.
    Coat,
    CoatRough,
    /// Soft grazing scatter from fibres or dust.
    Sheen,
    /// Fraction of the body that transmits light specularly (glass, liquid).
    Clear,
    /// Fraction of diffuse light that leaves on the far side (leaf, paper).
    Through,
    /// Fraction of diffuse light that scatters inside the body.
    Sss,
    /// 0 lets rays pass as if nothing were there.
    Opacity,
    /// Thickness in nanometres of an interference film; 0 for none.
    Film,
    /// Emitted radiance, cd/m^2.
    EmitR,
    EmitG,
    EmitB,
    /// Object-space gradient of the relief height (cm per cm).
    ReliefX,
    ReliefY,
    ReliefZ,
    /// Animal hair medulla radius ratio, 0 for human hair to ~0.75 for fur.
    Medulla,
}
pub const SLOTS: usize = 23;

impl Slot {
    /// Value used when a material does not set the slot.
    pub const DEFAULTS: [f32; SLOTS] = [
        0.5, 0.5, 0.5, // colour
        0.5, 0.0, 0.0, 1.0, 0.0, // rough, haze, metal, spec, aniso
        0.0, 0.1, // coat
        0.0, 0.0, 0.0, 0.0, // sheen, clear, through, sss
        1.0, 0.0, // opacity, film
        0.0, 0.0, 0.0, // emission
        0.0, 0.0, 0.0, // relief
        0.0, // medulla
    ];

    /// What a surface can physically be; a pattern may overshoot.
    pub fn range(self) -> (f32, f32) {
        match self {
            Slot::ReliefX | Slot::ReliefY | Slot::ReliefZ => (f32::NEG_INFINITY, f32::INFINITY),
            Slot::Film | Slot::EmitR | Slot::EmitG | Slot::EmitB | Slot::Spec => (0.0, f32::INFINITY),
            _ => (0.0, 1.0),
        }
    }
}

/// A homogeneous participating medium; coefficients per centimetre.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Medium {
    pub absorb: V3,
    pub scatter: V3,
    /// Henyey-Greenstein mean cosine.
    pub g: f32,
}

impl Medium {
    pub const VACUUM: Medium = Medium { absorb: V3::ZERO, scatter: V3::ZERO, g: 0.0 };
}

/// Whole-coat hair scattering parameters attached to a fur or hair material.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Hair {
    /// Cuticle scale tilt in radians (about 3 deg = 0.052 rad).
    pub shift: f32,
    /// Azimuthal roughness across the fibre cross-section.
    pub azimuth: f32,
    /// Default medulla-to-fibre radius ratio when `Slot::Medulla` is not driven.
    pub medulla: f32,
}

impl Default for Hair {
    fn default() -> Hair {
        Hair { shift: 0.052, azimuth: 0.32, medulla: 0.55 }
    }
}

#[derive(Clone, Debug)]
pub struct Material {
    pub name: String,
    pub program: Program,
    /// Which slot each program output drives.
    pub slots: Vec<Slot>,
    /// Index of refraction of the body for yellow light.
    pub ior: f32,
    /// How little it parts colours: Abbe's number, what the index exceeds that of
    /// air by, over the difference between blue and red light.
    pub abbe: f32,
    /// Metals: reflectance near the rim relative to a plain Schlick curve.
    pub rim: V3,
    /// Zero-thickness sheet: light crosses without refracting (window, bubble, leaf).
    pub thin: bool,
    /// What fills the object behind the surface, for clear materials.
    pub interior: Option<Medium>,
    /// Mean free path of subsurface light per channel, cm.
    pub sss_radius: V3,
    /// When closed clear objects overlap, the higher rank owns the shared
    /// volume (glass outranks the drink that slightly penetrates it).
    pub rank: u8,
    /// Gravity-capillary water ripples paired with a `sea` mesh, evaluated
    /// directly from exact local triangle spacing and directional pixel footprint.
    pub ripples: Option<Arc<Ripples>>,
    /// Cylindrical hair and animal-fur scattering model, when set.
    pub hair: Option<Hair>,
}

impl Default for Material {
    fn default() -> Self {
        Material {
            name: "default".into(),
            program: Program::default(),
            slots: vec![],
            ior: 1.5,
            abbe: Material::ABBE,
            rim: V3::ONE,
            thin: false,
            interior: None,
            sss_radius: V3::splat(0.1),
            rank: 0,
            ripples: None,
            hair: None,
        }
    }
}

impl Material {
    /// Abbe's number of water, and nearly that of most clear things.
    pub const ABBE: f32 = 56.0;

    /// How many times as long light takes to get through it as through nothing.
    /// That is more than its index: every pulse has many colours, and runs as
    /// their sum does. By Cauchy's formula, for yellow light: 1.35 for water and
    /// 1.54 for window glass.
    pub fn slows(&self) -> f32 {
        self.ior + 3.03 * (self.ior - 1.0) / self.abbe
    }

    pub fn drives(&self, s: Slot) -> bool {
        self.slots.contains(&s)
    }
    /// The same material in a space where axis `k` is called `to[k]`.
    pub fn turned(&self, to: [usize; 3]) -> Material {
        const RELIEF: [Slot; 3] = [Slot::ReliefX, Slot::ReliefY, Slot::ReliefZ];
        let slot = |s: &Slot| RELIEF.iter().position(|r| r == s).map_or(*s, |k| RELIEF[to[k]]);
        Material { program: self.program.turned(to), slots: self.slots.iter().map(slot).collect(), ..self.clone() }
    }
    /// Can light cross in a straight line, through a thin sheet or cut-outs?
    pub fn lets_light_by(&self) -> bool {
        (self.thin && self.drives(Slot::Clear)) || self.drives(Slot::Opacity)
    }
    /// Does light that falls on one side show on the other?
    pub fn lets_light_through(&self) -> bool {
        self.thin || self.drives(Slot::Clear) || self.drives(Slot::Through) || self.hair.is_some()
    }
    pub fn emits(&self) -> bool {
        self.drives(Slot::EmitR) || self.drives(Slot::EmitG) || self.drives(Slot::EmitB)
    }
}
