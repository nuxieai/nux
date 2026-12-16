use crate::enums::type_constant_folding::Type;
use crate::records::constant::{CompileConstantSlot, ConstStrId, ConstantData};
use crate::type_aliases::compile_constant::CompileConstant;
use core::ffi::c_char;
use core::ffi::c_uint;

/// Legacy C-FFI setter mirroring `Luau::setCompileConstantString`.
///
/// `constant` must be the opaque `CompileConstant` passed to
/// `library_member_constant_cb`. When `0 < l <= u32::MAX` and `s` is non-null,
/// `s` must point to at least `l` readable bytes for the duration of this call;
/// the bytes are immediately copied into the compiler's `ConstStringPool` so
/// the callback need not keep `s` alive after returning.
pub fn set_compile_constant_string(constant: CompileConstant, s: *const c_char, l: usize) {
    let slot = constant as *mut CompileConstantSlot<'_, '_>;
    if slot.is_null() {
        return;
    }

    unsafe {
        let slot = &mut *slot;
        if matches!(slot.constant.data, ConstantData::StringLengthOverflow) {
            return;
        }
        if l > c_uint::MAX as usize {
            slot.constant.r#type = Type::Type_Unknown;
            slot.constant.data = ConstantData::StringLengthOverflow;
        } else if l == 0 {
            slot.constant.r#type = Type::Type_String;
            slot.constant.data = ConstantData::String(ConstStrId::EMPTY);
        } else if !s.is_null() {
            let bytes = core::slice::from_raw_parts(s.cast::<u8>(), l);
            match slot.const_strings.intern_bytes(bytes) {
                Some(id) => {
                    slot.constant.r#type = Type::Type_String;
                    slot.constant.data = ConstantData::String(id);
                }
                None => {
                    slot.constant.r#type = Type::Type_Unknown;
                    slot.constant.data = ConstantData::StringLengthOverflow;
                }
            }
        }
    }
}
