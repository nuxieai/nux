// Bionic's time.h defines CLOCKS_PER_SEC as 1000000, but the Rust libc crate
// does not expose the macro for Android (see NUXIE_PATCH.md).
#[cfg(target_os = "android")]
const BIONIC_CLOCKS_PER_SEC: f64 = 1_000_000.0;

pub(crate) fn get_clock_period() -> f64 {
    #[cfg(target_os = "android")]
    {
        1.0 / BIONIC_CLOCKS_PER_SEC
    }
    #[cfg(not(target_os = "android"))]
    {
        // `get_clock_timestamp` reports elapsed nanoseconds (or 0 on wasm32), so the
        // conversion factor to seconds is 1e-9.
        1e-9
    }
}
