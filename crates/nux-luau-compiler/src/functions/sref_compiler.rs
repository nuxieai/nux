use nux_luau_ast::records::ast_name::AstName;
use nux_luau_bytecode::records::string_ref::StringRef;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

/// Borrow the NUL-terminated byte slice backing `name` without allocating.
///
/// # Safety
/// If `name.value` is non-null, it must point to a valid, live, NUL-terminated
/// C string for the duration of this call.
#[inline]
pub unsafe fn with_ast_name_bytes<R>(name: AstName, f: impl FnOnce(&[u8]) -> R) -> R {
    LUAU_ASSERT!(!name.value.is_null());
    if name.value.is_null() {
        return f(&[]);
    }
    let bytes = core::ffi::CStr::from_ptr(name.value).to_bytes();
    f(bytes)
}

/// Copy `name`'s NUL-terminated bytes into an owned [`StringRef`].
///
/// # Safety
/// If `name.value` is non-null, it must point to a valid, live, NUL-terminated
/// C string for the duration of this call.
pub unsafe fn sref_ast_name(name: AstName) -> StringRef {
    LUAU_ASSERT!(!name.value.is_null());
    if name.value.is_null() {
        return StringRef::default();
    }
    with_ast_name_bytes(name, StringRef::from_bytes)
}
