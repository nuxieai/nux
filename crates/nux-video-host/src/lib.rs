//! Platform media players. Decoding and audio clocks belong to the platform;
//! scene composition belongs to the runtime's persistent renderer factory.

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
#[cfg(target_os = "android")]
pub mod android;
#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "tvos",
    target_os = "visionos"
))]
pub mod apple;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub mod browser;

#[cfg(not(target_arch = "wasm32"))]
pub mod source;

pub mod scene;

pub mod pool;

#[cfg(any(target_os = "android", test))]
mod audio;
