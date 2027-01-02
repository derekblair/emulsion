//! Light-surface interaction: the layered surface model, hair scattering, and its parts.

pub mod bsdf;
pub mod diffuse;
pub mod fresnel;
pub mod fuzz;
pub mod hair;
pub mod microfacet;
mod model;
pub mod tables;

pub use bsdf::{Eval, Outline, Sample, Surface};
pub use hair::{HairBsdf, HairSurface};
pub use model::Bsdf;
pub use tables::Tables;
