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

pub mod focus_keys;

pub use nux_kernels::{blend_mode, color, engine_clock, layout, renderer, scroll_event};
pub use nux_scripting::{async_work, logging_scripting_context};

/// Per-VM host entropy seed (`Some` on browser Wasm builds with `js-host-seed`).
pub use nux_kernels::host_entropy_seed;
/// Monotonic engine time in microseconds, also used for scripting deadlines.
pub use nux_kernels::engine_now_micros;

/// Sets the monotonic clock for the whole engine, including text input,
/// scrolling, and scripting deadlines on import-free Wasm hosts.
#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    not(feature = "js-host-seed")
))]
pub use nux_kernels::set_engine_clock;

#[path = "source_slim.rs"]
pub mod source;

#[path = "page_player_slim.rs"]
pub mod page_player;

pub mod video;

pub use nux_kernels::owner_token::HostOwnerToken;
pub use nux_scripting::async_work::work_pool::*;
pub use nux_scripting::async_work::work_task::*;
pub use nux_scripting::contract::*;
pub use nux_scripting::host_assets::*;

pub const GAMEPAD_BATCH_WIRE_VERSION: u32 = 2;
pub const GAMEPAD_BATCH_MAX_BUTTONS: u8 = 32;
pub const GAMEPAD_BATCH_MAX_AXES: u8 = 16;

pub use nux_render_api::{Mat2D, PersistentFactoryContext, Renderer};
