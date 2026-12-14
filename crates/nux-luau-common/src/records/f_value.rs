//! Faithful port of Luau's FastFlag value `FValue<T>`. Reference:
//! `luau/Common/include/Luau/Common.h` (the `FValue<T>` template, the
//! `LUAU_FASTFLAG*` macros, `FValueVersionSetter`) and the list walkers in
//! `luau/CLI/src/Flags.cpp`.
//!
//! Flags read as their `value` (the C++ `operator T()`, see [`FValue::get`]); a
//! per-type registry lets the host enumerate flags and set them / their
//! version by name.
//!
//! Deviations from C++ (documented, behavior-faithful):
//! - The per-`T` `static FValue<T>* list` is backed by a synchronized registry
//!   supplied by the [`FValueList`] trait for the instantiated types (`bool`, `i32`).
//! - Rust statics are const-initialized with no ctor side effects, so
//!   registration is the explicit [`FValue::register`], called once on a flag's
//!   `'static` instance. Reading a flag does NOT require registration.
//! - Global flag storage uses atomics (`AtomicBool` / `AtomicI32` / `AtomicU32`)
//!   so concurrent reads and writes across threads are data-race free.

use core::ffi::c_uint;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::Mutex;

// ---------------------------------------------------------------------------
// Thread-local flag overrides (test isolation)
// ---------------------------------------------------------------------------

/// Set true the first time a scoped override is pushed. Until then `get()` skips
/// the thread-local lookup entirely.
static OVERRIDES_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Has any thread-local override ever been installed in this process?
#[inline]
pub fn overrides_active() -> bool {
    OVERRIDES_ACTIVE.load(Ordering::Relaxed)
}

/// Atomic storage backing `FValue<T>` for the supported Luau flag value types.
pub trait FValueAtomic: Copy + Sized {
    type Atomic: Sync;

    fn load_atomic(atomic: &Self::Atomic) -> Self;
    fn store_atomic(atomic: &Self::Atomic, value: Self);
}

impl FValueAtomic for bool {
    type Atomic = AtomicBool;

    #[inline]
    fn load_atomic(atomic: &Self::Atomic) -> Self {
        atomic.load(Ordering::Relaxed)
    }

    #[inline]
    fn store_atomic(atomic: &Self::Atomic, value: Self) {
        atomic.store(value, Ordering::Relaxed);
    }
}

impl FValueAtomic for i32 {
    type Atomic = AtomicI32;

    #[inline]
    fn load_atomic(atomic: &Self::Atomic) -> Self {
        atomic.load(Ordering::Relaxed)
    }

    #[inline]
    fn store_atomic(atomic: &Self::Atomic, value: Self) {
        atomic.store(value, Ordering::Relaxed);
    }
}

/// Per-type thread-local override stacks, keyed by the flag's `'static` address.
/// A `Vec` (stack) so nested scopes restore correctly and the entry is removed
/// when the outermost scope ends (no stale leak across tests reusing a thread).
pub trait FValueOverridable: FValueAtomic {
    fn with_overrides<R>(
        f: impl FnOnce(&mut std::collections::HashMap<usize, Vec<Self>>) -> R,
    ) -> R;

    fn override_top(addr: usize) -> Option<Self> {
        Self::with_overrides(|m| m.get(&addr).and_then(|s| s.last().copied()))
    }
    fn override_push(addr: usize, value: Self) {
        OVERRIDES_ACTIVE.store(true, Ordering::Relaxed);
        Self::with_overrides(|m| m.entry(addr).or_default().push(value));
    }
    fn override_pop(addr: usize) {
        Self::with_overrides(|m| {
            if let Some(stack) = m.get_mut(&addr) {
                stack.pop();
                if stack.is_empty() {
                    m.remove(&addr);
                }
            }
        });
    }
}

thread_local! {
    static BOOL_OVERRIDES: core::cell::RefCell<std::collections::HashMap<usize, Vec<bool>>> =
        core::cell::RefCell::new(std::collections::HashMap::new());
    static INT_OVERRIDES: core::cell::RefCell<std::collections::HashMap<usize, Vec<i32>>> =
        core::cell::RefCell::new(std::collections::HashMap::new());
}

impl FValueOverridable for bool {
    fn with_overrides<R>(
        f: impl FnOnce(&mut std::collections::HashMap<usize, Vec<Self>>) -> R,
    ) -> R {
        BOOL_OVERRIDES.with(|c| f(&mut c.borrow_mut()))
    }
}

impl FValueOverridable for i32 {
    fn with_overrides<R>(
        f: impl FnOnce(&mut std::collections::HashMap<usize, Vec<Self>>) -> R,
    ) -> R {
        INT_OVERRIDES.with(|c| f(&mut c.borrow_mut()))
    }
}

impl<T: FValueOverridable> FValue<T> {
    /// Install a thread-local override for this flag (used by the test scope
    /// guard `ScopedFValue`). Visible only to the current thread until popped.
    pub fn push_test_override(&self, value: T) {
        T::override_push(self as *const FValue<T> as usize, value);
    }

    /// Remove the most recent thread-local override for this flag.
    pub fn pop_test_override(&self) {
        T::override_pop(self as *const FValue<T> as usize);
    }
}

pub struct FValue<T: FValueAtomic> {
    pub(crate) value: T::Atomic,
    pub(crate) dynamic: bool,
    pub(crate) name: &'static str,
    pub(crate) registered: AtomicBool,
    pub(crate) version: AtomicU32,
}

/// C++ `setLuauFlagsDefault(bool)` analog (CLI default-on behavior): walk the
/// bool-flag registry and set every non-Debug flag.
pub fn set_luau_bool_flags(value: bool) {
    let flags = match <bool as FValueList>::list().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    for flag in flags.iter() {
        if !flag.name.starts_with("Debug") {
            flag.set(value);
        }
    }
}

/// Supplies the per-type flag registry, replacing the inexpressible C++
/// `static FValue<T>* list`. Implemented for exactly the instantiated types.
pub trait FValueList: FValueAtomic + 'static {
    fn list() -> &'static Mutex<Vec<&'static FValue<Self>>>;
}

static FVALUE_LIST_BOOL: Mutex<Vec<&'static FValue<bool>>> = Mutex::new(Vec::new());
impl FValueList for bool {
    fn list() -> &'static Mutex<Vec<&'static FValue<bool>>> {
        &FVALUE_LIST_BOOL
    }
}

static FVALUE_LIST_INT: Mutex<Vec<&'static FValue<i32>>> = Mutex::new(Vec::new());
impl FValueList for i32 {
    fn list() -> &'static Mutex<Vec<&'static FValue<i32>>> {
        &FVALUE_LIST_INT
    }
}

impl<T: FValueAtomic> FValue<T> {
    /// Runtime flag set (the CLI/host path mutates the public `value` field).
    pub fn set(&self, value: T) {
        T::store_atomic(&self.value, value);
    }

    /// Current `version` (0 unless a `LUAU_FLAGVERSION` setter ran).
    pub fn version(&self) -> c_uint {
        self.version.load(Ordering::Relaxed)
    }

    pub(crate) fn set_version(&self, version: c_uint) {
        self.version.store(version, Ordering::Relaxed);
    }
}

impl<T: FValueList> FValue<T> {
    /// Register this `'static` flag in the per-type registry. Idempotent: calling
    /// it more than once on the same flag is a no-op.
    pub fn register(&'static self) {
        if self.registered.load(Ordering::Acquire) {
            return;
        }
        let mut flags = match T::list().lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if !self.registered.load(Ordering::Relaxed) {
            flags.push(self);
            self.registered.store(true, Ordering::Release);
        }
    }
}

impl<T: FValueList> FValue<T> {
    /// Walk the per-type `FValue<T>::list` and set every flag whose `name`
    /// matches to `value` (the C++ test harness `setFastValue<T>(name, value)`).
    pub fn set_value_by_name(name: &str, value: T) {
        let flags = match T::list().lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        for flag in flags.iter() {
            if flag.name == name {
                flag.set(value);
            }
        }
    }

    /// Walk the per-type `FValue<T>::list` and set every flag to `value` unless
    /// the host-supplied `skip` predicate (matched on the flag's UTF-8 name)
    /// returns true.
    pub fn set_all_unless(value: T, skip: impl Fn(&str) -> bool) {
        let snapshot = {
            let flags = match T::list().lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            flags.clone()
        };
        for flag in snapshot {
            if !skip(flag.name) {
                flag.set(value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FValue;

    static REENTRANT_FLAG: FValue<i32> = FValue::<i32>::new("TestReentrantFlag", 1, false);
    static CONCURRENT_FLAG: FValue<i32> = FValue::<i32>::new("TestConcurrentRegFlag", 0, false);

    #[test]
    fn set_all_unless_does_not_deadlock_when_predicate_sets_by_name() {
        REENTRANT_FLAG.register();
        FValue::<i32>::set_all_unless(99, |name| {
            if name == "TestReentrantFlag" {
                FValue::<i32>::set_value_by_name("TestReentrantFlag", 42);
                true
            } else {
                true
            }
        });
        assert_eq!(REENTRANT_FLAG.get(), 42);
    }

    #[test]
    fn concurrent_register_publishes_before_returning() {
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let mut handles = Vec::new();
        for i in 1..=4 {
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                CONCURRENT_FLAG.register();
                FValue::<i32>::set_value_by_name("TestConcurrentRegFlag", i);
            }));
        }
        for h in handles {
            h.join().expect("thread joined");
        }
        assert!(matches!(CONCURRENT_FLAG.get(), 1..=4));
    }
}
