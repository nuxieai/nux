//! Pure UTF decoding, HarfRust/Skrifa font shaping, glyph lookup, and line
//! breaking kernels shared between `nux-engine` and `nux-runtime`.

pub mod font_hb;
pub mod glyph_lookup;
pub mod line_breaker;
pub mod text_engine;
pub mod utf;
