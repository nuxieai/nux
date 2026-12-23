//! Monotonic engine time, independent of playback speed and frame advances.

pub fn now_micros() -> i64 {
    #[cfg(test)]
    if let Some(clock) = TEST_CLOCK.with(std::cell::Cell::get) {
        return clock();
    }
    platform_now_micros()
}

#[cfg(test)]
thread_local! {
    static TEST_CLOCK: std::cell::Cell<Option<fn() -> i64>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_test_clock<T>(clock: fn() -> i64, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<fn() -> i64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_CLOCK.with(|slot| slot.set(self.0));
        }
    }
    let _restore = Restore(TEST_CLOCK.with(|slot| slot.replace(Some(clock))));
    run()
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn platform_now_micros() -> i64 {
    // Only differences are consumed; an arbitrary steady epoch is equivalent
    // to C++ steady_clock::time_since_epoch().
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_micros() as i64
}

#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    feature = "js-host-seed"
))]
fn platform_now_micros() -> i64 {
    use wasm_bindgen::{JsCast, JsValue};

    // Same browser/worker host boundary used by the existing random seed,
    // but retain integer microseconds rather than reducing to a seed.
    let global = js_sys::global();
    let performance = js_sys::Reflect::get(&global, &JsValue::from_str("performance"))
        .unwrap_or_else(|error| wasm_bindgen::throw_val(error));
    let now = js_sys::Reflect::get(&performance, &JsValue::from_str("now"))
        .unwrap_or_else(|error| wasm_bindgen::throw_val(error))
        .dyn_into::<js_sys::Function>()
        .unwrap_or_else(|error| wasm_bindgen::throw_val(error));
    let milliseconds = now
        .call0(&performance)
        .unwrap_or_else(|error| wasm_bindgen::throw_val(error))
        .as_f64()
        .unwrap_or_else(|| wasm_bindgen::throw_str("performance.now() did not return a number"));
    (milliseconds * 1_000.0) as i64
}

/// Host entropy for per-VM hash seeds on `wasm32-unknown-unknown` builds that
/// have access to JS globals (`js-host-seed`). Reads 128 bits from
/// `globalThis.crypto.getRandomValues` when available, falling back to
/// `Math.random` mixed with monotonic time so fresh Wasm instances do not share
/// a predictable interner seed. Native targets return `None` so callers use OS
/// `RandomState`.
#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    feature = "js-host-seed"
))]
pub fn host_entropy_seed() -> Option<(u64, u64)> {
    use wasm_bindgen::{JsCast, JsValue};

    let global = js_sys::global();
    if let Ok(crypto) = js_sys::Reflect::get(&global, &JsValue::from_str("crypto"))
        && !crypto.is_undefined()
        && !crypto.is_null()
        && let Ok(get_random_values) =
            js_sys::Reflect::get(&crypto, &JsValue::from_str("getRandomValues"))
        && let Ok(func) = get_random_values.dyn_into::<js_sys::Function>()
    {
        let buf = js_sys::Uint8Array::new_with_length(16);
        if func.call1(&crypto, &buf).is_ok() {
            let mut bytes = [0u8; 16];
            buf.copy_to(&mut bytes);
            let (lo, hi) = bytes.split_at(8);
            if let (Ok(k0), Ok(k1)) = (<[u8; 8]>::try_from(lo), <[u8; 8]>::try_from(hi)) {
                return Some((u64::from_le_bytes(k0), u64::from_le_bytes(k1)));
            }
        }
    }

    let mix = |mut x: u64| -> u64 {
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    };
    let r0 = js_sys::Math::random().to_bits();
    let r1 = js_sys::Math::random().to_bits();
    // Keep the clock contribution optional so missing or throwing
    // `performance.now()` never aborts VM construction when `Math.random()` works.
    let t = (|| -> Option<i64> {
        let performance = js_sys::Reflect::get(&global, &JsValue::from_str("performance")).ok()?;
        if performance.is_undefined() || performance.is_null() {
            return None;
        }
        let now = js_sys::Reflect::get(&performance, &JsValue::from_str("now"))
            .ok()?
            .dyn_into::<js_sys::Function>()
            .ok()?;
        let milliseconds = now.call0(&performance).ok()?.as_f64()?;
        Some((milliseconds * 1_000.0) as i64)
    })()
    .unwrap_or(0) as u64;
    Some((
        mix(r0 ^ t.rotate_left(17)),
        mix(r1 ^ t.wrapping_mul(0x9e37_79b9_7f4a_7c15)),
    ))
}

/// Native and import-free Wasm builds return `None` (native uses OS-seeded
/// `RandomState`; import-free Wasm hosts can supply an explicit seed via
/// `Limits::hash_seed`).
#[cfg(not(all(
    target_arch = "wasm32",
    target_os = "unknown",
    feature = "js-host-seed"
)))]
pub fn host_entropy_seed() -> Option<(u64, u64)> {
    None
}

#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    not(feature = "js-host-seed")
))]
thread_local! {
    static HOST_CLOCK: std::cell::Cell<Option<fn() -> i64>> = const { std::cell::Cell::new(None) };
}

/// Install the monotonic microsecond clock for an import-free Wasm embedder.
///
/// Required before clock-driven runtime operations such as text-input
/// pointer-down, scroll physics, and Luau module execution. The callback must
/// use a consistent monotonic epoch for the entire lifetime of every runtime instance. This explicit boundary keeps cold publisher modules free
/// of JS imports without silently disabling the playback clock budget.
#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    not(feature = "js-host-seed")
))]
pub fn set_clock(clock: fn() -> i64) {
    HOST_CLOCK.with(|host_clock| host_clock.set(Some(clock)));
}

#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    not(feature = "js-host-seed")
))]
fn platform_now_micros() -> i64 {
    if let Some(clock) = HOST_CLOCK.with(std::cell::Cell::get) {
        return clock();
    }
    // Import-free Wasm embedders must install `source::set_engine_clock` before
    // clock-driven operations; silently returning 0 would disable playback and
    // Luau execution budgets. Trap directly via Wasm `unreachable` so the host
    // contract fails closed without panic formatting.
    core::arch::wasm32::unreachable()
}
