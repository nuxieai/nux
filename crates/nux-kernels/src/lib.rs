//! Pure, runtime-agnostic math, geometry, path, hit-test, color, blend mode,
//! clock, layout alignment, scroll event, CSS-layout style/paint, and text
//! shaping kernels shared across `nux-engine`, `nux-scripting`, and `nux-runtime`.

pub mod blend_mode;
pub mod color;
pub mod css_layout;
pub mod engine_clock;
pub mod layout;
pub mod math;
pub mod owner_token;
pub mod renderer;
pub mod scroll_event;
pub mod text;

/// Per-VM host entropy seed (`Some` on browser Wasm builds with `js-host-seed`).
pub use engine_clock::host_entropy_seed;
/// Monotonic engine time in microseconds, also used for scripting deadlines.
pub use engine_clock::now_micros as engine_now_micros;

/// Sets the monotonic clock for import-free Wasm embedders.
#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    not(feature = "js-host-seed")
))]
pub use engine_clock::set_clock as set_engine_clock;
