//! Readers for the file formats used by Emergency 3 and Emergency 4.
//!
//! Everything here is written from scratch by inspecting files from a legally
//! owned copy of the game. No original code or assets are included.

pub mod e4m;
pub mod e4mod;
pub mod e4p;
pub mod eft;
pub mod emitter;
pub mod modinfo;
pub mod mpeg;
pub mod muscle;
pub mod packed;
pub mod terrain;
pub mod unit;
pub mod v3o;
pub mod vmo;

pub use packed::{is_packed, pack, unpack, unpack_if_packed};
pub use v3o::Model;
