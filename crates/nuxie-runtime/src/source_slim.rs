//! Slim public `source` facade compiled when `legacy-runtime` is disabled.
//!
//! Exposes the shared non-legacy utility modules (math, text shaping, color,
//! renderer path helpers, async work pool, clock, focus key enums, and scroll
//! event types) without compiling a single file from `mechanical_port/`.

pub use crate::async_work as r#async;
pub use crate::engine_clock;
/// Monotonic engine time in microseconds, also used for scripting deadlines.
pub use crate::engine_clock::now_micros as engine_now_micros;
/// Sets the monotonic clock for the whole engine on import-free Wasm hosts.
#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    not(feature = "js-host-seed")
))]
pub use crate::engine_clock::set_clock as set_engine_clock;

pub mod input {
    pub use crate::focus_keys as focusable;
}

pub use crate::layout;
pub use crate::logging_scripting_context;
pub use crate::renderer;
pub use crate::scroll_event;
pub use nux_kernels::math;

pub mod shapes {
    pub mod paint {
        pub use crate::blend_mode;
        pub use crate::color;
    }
}

pub mod text {
    pub use nux_kernels::text::font_hb;
    pub use nux_kernels::text::glyph_lookup;
    pub use nux_kernels::text::line_breaker;
    pub use nux_kernels::text::text_engine;
    pub use nux_kernels::text::utf;
}

pub use text::text_engine;
