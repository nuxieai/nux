use crate::functions::cstring_builtin_folding_alt_b::cstring_c_char_usize;
use crate::records::constant::Constant;
use core::ffi::c_char;

#[allow(non_snake_case)]
pub fn cstring_c_char(v: *const c_char) -> Constant {
    let len = if v.is_null() {
        0
    } else {
        unsafe { core::ffi::CStr::from_ptr(v).to_bytes().len() }
    };
    cstring_c_char_usize(v, len)
}
