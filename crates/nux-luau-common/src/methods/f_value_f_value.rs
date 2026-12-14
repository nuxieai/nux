//! `FValue<T>::FValue(const char* name, T def, bool dynamic)`. Reference:
//! `luau/Common/include/Luau/Common.h`.
//!
//! Field init only — a `const fn` so flags can be `static`. The C++ ctor's
//! `list = this` side effect is [`FValue::register`] (see the deviation note in
//! [`crate::records::f_value`]).

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32};

use crate::records::f_value::FValue;

impl FValue<bool> {
    pub const fn new(name: &'static str, def: bool, dynamic: bool) -> Self {
        FValue {
            value: AtomicBool::new(def),
            dynamic,
            name,
            registered: AtomicBool::new(false),
            version: AtomicU32::new(0),
        }
    }
}

impl FValue<i32> {
    pub const fn new(name: &'static str, def: i32, dynamic: bool) -> Self {
        FValue {
            value: AtomicI32::new(def),
            dynamic,
            name,
            registered: AtomicBool::new(false),
            version: AtomicU32::new(0),
        }
    }
}
