//! `FValue<T>::operator T() const` — reads the flag's current value. Reference:
//! `luau/Common/include/Luau/Common.h` (`LUAU_FORCEINLINE operator T()`).

use crate::records::f_value::{overrides_active, FValue, FValueAtomic, FValueOverridable};

impl<T: FValueOverridable> FValue<T> {
    pub fn get(&self) -> T {
        // Fast path: no test has ever installed an override -> read the global.
        // A test that installs a `ScopedFastFlag`/`ScopedFastInt` flips
        // `OVERRIDES_ACTIVE`, and its per-thread override then shadows the
        // global for that thread only (so parallel tests don't interfere).
        if overrides_active() {
            if let Some(v) = T::override_top(self as *const FValue<T> as usize) {
                return v;
            }
        }
        T::load_atomic(&self.value)
    }
}
