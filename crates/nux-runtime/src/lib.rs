//! Shared non-legacy Nuxie runtime utilities (math, text shaping, layout,
//! video playback state machines, async work pool, clock, scripting
//! host traits, and focus/scroll contracts).

#![deny(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unreachable,
        clippy::arithmetic_side_effects,
        clippy::unwrap_in_result
    )
)]

pub mod async_work;
pub mod blend_mode;
pub mod color;
pub mod engine_clock;
pub mod focus_keys;
pub mod layout;
pub mod logging_scripting_context;
pub mod renderer;
pub mod scroll_event;

/// Per-VM host entropy seed (`Some` on browser Wasm builds with `js-host-seed`).
pub use engine_clock::host_entropy_seed;
/// Monotonic engine time in microseconds, also used for scripting deadlines.
pub use engine_clock::now_micros as engine_now_micros;

/// Sets the monotonic clock for the whole engine, including text input,
/// scrolling, and scripting deadlines on import-free Wasm hosts.
#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    not(feature = "js-host-seed")
))]
pub use engine_clock::set_clock as set_engine_clock;

#[path = "source_slim.rs"]
pub mod source;

#[path = "page_player_slim.rs"]
pub mod page_player;

#[doc(hidden)]
pub mod script_borrow_check;

pub mod video;

#[path = "host_assets_slim.rs"]
mod host_assets;

#[path = "scripting_slim.rs"]
mod scripting;

pub use host_assets::*;
pub use nux_kernels::owner_token::HostOwnerToken;
pub use scripting::*;

pub use async_work::work_pool::*;
pub use async_work::work_task::*;

pub const GAMEPAD_BATCH_WIRE_VERSION: u32 = 2;
pub const GAMEPAD_BATCH_MAX_BUTTONS: u8 = 32;
pub const GAMEPAD_BATCH_MAX_AXES: u8 = 16;

pub use nux_render_api::{Mat2D, PersistentFactoryContext, Renderer};
