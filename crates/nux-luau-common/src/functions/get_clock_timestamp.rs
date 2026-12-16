#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
use std::sync::OnceLock;
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
use std::time::Instant;

// The Rust libc crate omits Bionic's `clock` binding even though Android's
// time.h exports it. Preserve process CPU-time profiler clock semantics on Android
// (see NUXIE_PATCH.md).
#[cfg(target_os = "android")]
unsafe extern "C" {
    fn clock() -> libc::clock_t;
}

pub(crate) fn get_clock_timestamp() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        // `wasm32-unknown-unknown` has no clock source; the profiler clock is
        // frozen at 0. See `get_clock_period` for the matching no-op period.
        0.0
    }
    #[cfg(target_os = "android")]
    {
        unsafe { clock() as f64 }
    }
    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    {
        static EPOCH: OnceLock<Instant> = OnceLock::new();
        EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as f64
    }
}
