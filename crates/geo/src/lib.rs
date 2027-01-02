//! Geometry: triangle meshes, shape generators and the ray-tracing index.
//!
//! Everything the renderer intersects is a `Shape` (a mesh plus its BVH)
//! placed in a `World` by a transform. Generators only ever produce meshes.

pub mod beads;
pub mod bends;
pub mod bloom;
pub mod bvh;
mod coarser;
pub mod contact;
mod contact_strands;
pub mod dew;
pub mod drops;
mod few;
pub mod fill;
pub mod florets;
pub mod gears;
pub mod hollow;
pub mod hull;
mod lathe;
pub mod loft;
mod mend;
pub mod mesh;
pub mod nets;
mod plain;
pub mod plants;
pub mod profile;
pub mod relief;
pub mod ripples;
pub mod rocks;
pub mod runnels;
pub mod shapes;
mod sight;
mod springs;
pub mod strands;
pub mod sweep;
pub mod terrain;
pub mod threads;
pub mod tree;
pub mod waves;
mod weld;
mod whole;
pub mod world;

pub use bvh::{Bvh8, Lines, Ray, Rays};
pub use contact::Contact;
pub use few::Few;
pub use mesh::Mesh;
pub use plain::PlainWorld;
pub use relief::Sites;
pub use sight::Sight;
pub use springs::Spring;
pub use strands::{StrandMeta, Strands};
pub use world::{Hit, Met, Near, Packet, Placed, Shape, World};
