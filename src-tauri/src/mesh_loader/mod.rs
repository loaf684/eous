//! Mesh buffer decoding for the 3D preview.
//!
//! ZZMI mods ship split buffers (Position / Blend / Texcoord / IB) that the INI
//! describes with `[Resource*]` sections. When that description is missing or
//! incomplete we fall back to ZZZ's default layout and validate the guess
//! against the file sizes.

pub mod commands;
pub mod decode;
pub mod model;
pub mod optimize;
pub mod resources;
pub mod roles;
pub mod sync;
pub mod toggles;
pub mod variants;
