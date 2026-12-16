use core::ffi::c_char;
use nux_luau_ast::records::ast_array::AstArray;
use nux_luau_bytecode::records::string_ref::StringRef;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

/// Copy `data`'s bytes into an owned [`StringRef`].
///
/// # Safety
/// If `data` is non-empty and `data.begin()` is non-null, `data.begin()` must
/// be valid for reads of `data.len()` bytes for the duration of this call.
pub unsafe fn sref_ast_array_c_char_mut(data: AstArray<c_char>) -> StringRef {
    LUAU_ASSERT!(!data.begin().is_null() || data.is_empty());
    if data.is_empty() || data.begin().is_null() {
        return StringRef::from_bytes(&[]);
    }
    let bytes = core::slice::from_raw_parts(data.begin().cast::<u8>(), data.len());
    StringRef::from_bytes(bytes)
}
