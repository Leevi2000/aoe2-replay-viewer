//! Decoders for Age of Empires II: Definitive Edition art assets.
//!
//! Currently: [`sld`], a structural parser for the DE sprite format. Pixel
//! decode (DXT1/DXT4) and the DRS container reader are planned next steps.

#![forbid(unsafe_code)]

pub mod dxt;
pub mod palette;
pub mod sld;
pub mod sprites;
