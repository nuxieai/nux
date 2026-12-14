//! `FValueVersionSetter::FValueVersionSetter(const char* name, unsigned version)`.
//! Reference: `luau/Common/include/Luau/Common.h`. Walks the `bool` and `int`
//! flag lists, stamping `version` onto every flag whose name matches, and asserts
//! at least one did (the `LUAU_FLAGVERSION` "must appear after the flag
//! definition" guard).

use core::ffi::c_uint;

use crate::records::f_value::FValueList;
use crate::records::f_value_version_setter::FValueVersionSetter;

impl FValueVersionSetter {
    pub fn new(name: &str, version: c_uint) -> Self {
        debug_assert!(version != 0, "LUAU_FLAGVERSION version cannot be 0");
        let mut found = false;

        let bool_flags = match <bool as FValueList>::list().lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        for flag in bool_flags.iter() {
            if flag.name == name {
                flag.set_version(version);
                found = true;
            }
        }
        drop(bool_flags);

        let int_flags = match <i32 as FValueList>::list().lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        for flag in int_flags.iter() {
            if flag.name == name {
                flag.set_version(version);
                found = true;
            }
        }
        drop(int_flags);

        debug_assert!(
            found,
            "LUAU_FLAGVERSION must appear after the flag definition in the same source file"
        );

        FValueVersionSetter
    }
}
