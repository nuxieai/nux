//! Isolated legacy C-FFI bridge for `nux-luau-compiler`.
//!
//! All `unsafe` code in this crate lives inside this module so the compiler
//! core (AST lowering, constant folding, type mapping, codegen) stays 100%
//! safe under crate-wide `#![deny(unsafe_code)]`.

use alloc::borrow::Cow;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_uint, c_void, CStr};
use nux_luau_ast::records::parse_options::ParseOptions;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_bytecode::records::bytecode_encoder::BytecodeEncoder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

use crate::enums::type_constant_folding::Type;
use crate::functions::compile::compile_bytes_raw;
use crate::records::compile_options::{CompileOptions, ResolvedCompileOptions};
use crate::records::constant::{CompileConstantSlot, ConstStrId, ConstantData};
use crate::records::lua_compile_options::LuaCompileOptions;
use crate::type_aliases::compile_constant::CompileConstant;

/// C-FFI callback returning a `LuauBytecodeType` tag for `library.member`.
pub type LibraryMemberTypeCallback =
    Option<unsafe extern "C" fn(library: *const c_char, member: *const c_char) -> c_int>;

/// C-FFI callback populating an opaque `CompileConstant` slot for `library.member`.
pub type LibraryMemberConstantCallback = Option<
    unsafe extern "C" fn(
        library: *const c_char,
        member: *const c_char,
        constant: *mut CompileConstant,
    ),
>;

/// Provide a NUL-terminated `*const c_char` view of `bytes` to a legacy FFI
/// callback without heap allocation for short identifiers.
#[inline]
fn with_c_str_bytes<R>(bytes: &[u8], f: impl FnOnce(*const c_char) -> R) -> R {
    if bytes.len() < 64 {
        let mut buf = [0u8; 64];
        if let Some(dst) = buf.get_mut(..bytes.len()) {
            dst.copy_from_slice(bytes);
        }
        f(buf.as_ptr().cast::<c_char>())
    } else {
        let mut buf = Vec::with_capacity(bytes.len().saturating_add(1));
        buf.extend_from_slice(bytes);
        buf.push(0);
        f(buf.as_ptr().cast::<c_char>())
    }
}

/// Invoke the optional C-FFI library-member type callback with NUL-terminated
/// `library` and `member` names.
#[inline]
pub(crate) fn invoke_library_member_type_cb(
    cb: LibraryMemberTypeCallback,
    library: &[u8],
    member: &[u8],
) -> Option<c_int> {
    let cb = cb?;
    Some(with_c_str_bytes(library, |lib_ptr| {
        with_c_str_bytes(member, |mem_ptr| {
            // SAFETY: `lib_ptr` and `mem_ptr` point to live NUL-terminated C
            // strings for the duration of the callback; callers of
            // `CompileOptions` guarantee `cb` is a valid C function pointer.
            unsafe { cb(lib_ptr, mem_ptr) }
        })
    }))
}

/// Invoke the optional C-FFI library-member constant callback, exposing `slot`
/// as an opaque `CompileConstant` target for `set_compile_constant_*`.
#[inline]
pub(crate) fn invoke_library_member_constant_cb(
    cb: LibraryMemberConstantCallback,
    library: &[u8],
    member: &[u8],
    slot: &mut CompileConstantSlot<'_, '_>,
) {
    let Some(cb) = cb else {
        return;
    };
    let constant_ptr = (slot as *mut CompileConstantSlot<'_, '_>).cast::<CompileConstant>();
    with_c_str_bytes(library, |lib_ptr| {
        with_c_str_bytes(member, |mem_ptr| {
            // SAFETY: `lib_ptr` and `mem_ptr` are live NUL-terminated C strings
            // and `constant_ptr` points to a live `CompileConstantSlot` for the
            // duration of the callback; callers of `CompileOptions` guarantee
            // `cb` is a valid C function pointer.
            unsafe { cb(lib_ptr, mem_ptr, constant_ptr) };
        });
    });
}

/// Decode raw C-string pointers and NULL-terminated pointer arrays from
/// [`CompileOptions`] into an owned [`ResolvedCompileOptions`].
pub(crate) fn resolve_raw_compile_options(
    raw: &CompileOptions,
    optimization_level: i32,
    type_info_level: i32,
) -> ResolvedCompileOptions<'static> {
    macro_rules! read_opt_cstr {
        ($ptr:expr) => {{
            let p: *const c_char = $ptr;
            if p.is_null() {
                None
            } else {
                Some(Cow::Owned(CStr::from_ptr(p).to_string_lossy().into_owned()))
            }
        }};
    }

    macro_rules! read_cstr_list {
        ($ptr:expr) => {{
            let mut cur: *const *const c_char = $ptr;
            if cur.is_null() {
                Cow::Borrowed(&[][..])
            } else {
                let mut out = Vec::new();
                while !(*cur).is_null() {
                    out.push(CStr::from_ptr(*cur).to_string_lossy().into_owned());
                    cur = cur.add(1);
                }
                Cow::Owned(out)
            }
        }};
    }

    let need_opt1 = optimization_level >= 1;
    let need_opt2 = optimization_level >= 2;
    let need_types = type_info_level >= 1 || optimization_level >= 2;

    // SAFETY: Legacy/FFI callers of `CompileOptions` guarantee that every
    // non-null C-string pointer and NULL-terminated pointer array read at the
    // active compilation levels is valid for reads for the duration of
    // compilation. Fields unused at the effective optimization / type-info
    // levels are not dereferenced.
    let (
        vector_lib,
        vector_ctor,
        vector_type,
        mutable_globals,
        userdata_types,
        libraries_with_known_members,
        disabled_builtins,
    ) = unsafe {
        let vector_ctor = if need_opt1 {
            read_opt_cstr!(raw.vector_ctor)
        } else {
            None
        };
        let vector_lib = if vector_ctor.is_some() {
            read_opt_cstr!(raw.vector_lib)
        } else {
            None
        };
        let vector_type = if need_types {
            read_opt_cstr!(raw.vector_type)
        } else {
            None
        };
        let mutable_globals = read_cstr_list!(raw.mutable_globals);
        let userdata_types = read_cstr_list!(raw.userdata_types);
        let libraries_with_known_members = if need_opt2 {
            read_cstr_list!(raw.libraries_with_known_members)
        } else {
            Cow::Borrowed(&[][..])
        };
        let disabled_builtins = if need_opt1 {
            read_cstr_list!(raw.disabled_builtins)
        } else {
            Cow::Borrowed(&[][..])
        };
        (
            vector_lib,
            vector_ctor,
            vector_type,
            mutable_globals,
            userdata_types,
            libraries_with_known_members,
            disabled_builtins,
        )
    };

    ResolvedCompileOptions {
        optimization_level,
        debug_level: raw.debug_level,
        type_info_level,
        coverage_level: raw.coverage_level,
        vector_lib,
        vector_ctor,
        vector_type,
        vector_precision: raw.vector_precision,
        mutable_globals,
        userdata_types,
        libraries_with_known_members,
        library_member_type_cb: raw.library_member_type_cb,
        library_member_constant_cb: raw.library_member_constant_cb,
        disabled_builtins,
    }
}

/// Legacy raw-pointer encoder bridge used by `compile` and `compile_bytes`.
///
/// Defers forming an `&mut dyn BytecodeEncoder` until
/// `BytecodeBuilder::end_function` actually invokes `encode`, matching the
/// pre-existing behavior where syntax or early compile errors never touch the
/// encoder pointer.
pub(crate) struct LazyRawEncoder(pub(crate) *mut dyn BytecodeEncoder);

impl BytecodeEncoder for LazyRawEncoder {
    fn encode(&mut self, data: &mut [u32]) {
        if !self.0.is_null() {
            // SAFETY: Legacy callers of `compile` / `compile_bytes` supply
            // either null or a valid, exclusively accessible `BytecodeEncoder`
            // for the duration of compilation.
            unsafe {
                (*self.0).encode(data);
            }
        }
    }
}

#[allow(clippy::not_unsafe_ptr_arg_deref)]
fn set_compile_constant_value(constant: CompileConstant, ty: Type, data: ConstantData) {
    let slot = constant.cast::<CompileConstantSlot<'_, '_>>();
    if slot.is_null() {
        return;
    }

    // SAFETY: `constant` is the opaque `CompileConstantSlot` pointer passed
    // into `library_member_constant_cb` for the duration of that callback.
    unsafe {
        let target = &mut (*slot).constant;
        if matches!(target.data, ConstantData::StringLengthOverflow) {
            return;
        }
        target.r#type = ty;
        target.data = data;
    }
}

/// Legacy C-FFI setter mirroring `Luau::setCompileConstantNil`.
pub fn set_compile_constant_nil(constant: CompileConstant) {
    set_compile_constant_value(constant, Type::Type_Nil, ConstantData::None);
}

/// Legacy C-FFI setter mirroring `Luau::setCompileConstantBoolean`.
pub fn set_compile_constant_boolean(constant: CompileConstant, b: bool) {
    set_compile_constant_value(constant, Type::Type_Boolean, ConstantData::Boolean(b));
}

/// Legacy C-FFI setter mirroring `Luau::setCompileConstantNumber`.
pub fn set_compile_constant_number(constant: CompileConstant, n: f64) {
    set_compile_constant_value(constant, Type::Type_Number, ConstantData::Number(n));
}

/// Legacy C-FFI setter mirroring `Luau::setCompileConstantInteger64`.
pub fn set_compile_constant_integer_64(constant: CompileConstant, l: i64) {
    set_compile_constant_value(constant, Type::Type_Integer, ConstantData::Integer64(l));
}

/// Legacy C-FFI setter mirroring `Luau::setCompileConstantVector`.
pub fn set_compile_constant_vector(constant: CompileConstant, x: f32, y: f32, z: f32, w: f32) {
    set_compile_constant_value(
        constant,
        Type::Type_Vectorf,
        ConstantData::Vectorf([x, y, z, w]),
    );
}

/// Legacy C-FFI setter mirroring `Luau::setCompileConstantVectorD`.
pub fn set_compile_constant_vectord(constant: CompileConstant, x: f64, y: f64, z: f64, w: f64) {
    set_compile_constant_value(
        constant,
        Type::Type_Vectord,
        ConstantData::Vectord([x, y, z, w]),
    );
}

/// Legacy C-FFI setter mirroring `Luau::setCompileConstantString`.
///
/// `constant` must be the opaque `CompileConstant` passed to
/// `library_member_constant_cb`. When `0 < l <= u32::MAX` and `s` is non-null,
/// `s` must point to at least `l` readable bytes for the duration of this call;
/// the bytes are immediately copied into the compiler's `ConstStringPool` so
/// the callback need not keep `s` alive after returning.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn set_compile_constant_string(constant: CompileConstant, s: *const c_char, l: usize) {
    let slot = constant.cast::<CompileConstantSlot<'_, '_>>();
    if slot.is_null() {
        return;
    }

    // SAFETY: `constant` is the live `CompileConstantSlot` passed to
    // `library_member_constant_cb`, and when `0 < l <= u32::MAX` and `s` is
    // non-null, the caller guarantees `s` is readable for `l` bytes.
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

/// Legacy C-ABI compiler entrypoint mirroring `luau_compile`.
///
/// Compiles `source[..size]` into a `malloc`-allocated bytecode buffer whose
/// length is written to `*outsize`. Callers own the returned buffer and release
/// it with `free`. Prefer [`crate::compile_source`] / [`crate::compile_source_bytes`]
/// in Rust code.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn luau_compile(
    source: *const c_char,
    size: usize,
    options: *mut LuaCompileOptions,
    outsize: *mut usize,
) -> *mut c_char {
    LUAU_ASSERT!(!outsize.is_null());
    if outsize.is_null() {
        return core::ptr::null_mut();
    }

    // SAFETY: Callers of `luau_compile` pass either null or a valid
    // `LuaCompileOptions`, and when `size > 0`, a `source` buffer readable for
    // `size` bytes for the duration of this call.
    let (source_bytes, opts) = unsafe {
        let opts = if !options.is_null() {
            let c_opts = &*options;
            CompileOptions {
                optimization_level: c_opts.optimization_level as c_int,
                debug_level: c_opts.debug_level as c_int,
                type_info_level: c_opts.type_info_level as c_int,
                coverage_level: c_opts.coverage_level as c_int,
                vector_lib: c_opts.vector_lib,
                vector_ctor: c_opts.vector_ctor,
                vector_type: c_opts.vector_type,
                vector_precision: c_opts.vector_precision as c_int,
                mutable_globals: c_opts.mutable_globals,
                userdata_types: c_opts.userdata_types,
                libraries_with_known_members: c_opts.libraries_with_known_members,
                library_member_type_cb: c_opts.library_member_type_cb,
                library_member_constant_cb: c_opts.library_member_constant_cb,
                disabled_builtins: c_opts.disabled_builtins,
            }
        } else {
            CompileOptions::default()
        };

        let source_bytes = if size == 0 {
            &[][..]
        } else if source.is_null() {
            return core::ptr::null_mut();
        } else {
            core::slice::from_raw_parts(source.cast::<u8>(), size)
        };
        (source_bytes, opts)
    };

    #[cfg(panic = "unwind")]
    let bytecode = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        compile_bytes_raw(source_bytes, &opts, &ParseOptions::default(), None)
    })) {
        Ok(Ok(bc)) => bc,
        Ok(Err(error)) => BytecodeBuilder::get_error(&error),
        Err(_) => BytecodeBuilder::get_error(":0: compilation failed"),
    };

    #[cfg(not(panic = "unwind"))]
    let bytecode = match compile_bytes_raw(source_bytes, &opts, &ParseOptions::default(), None) {
        Ok(bc) => bc,
        Err(error) => BytecodeBuilder::get_error(&error),
    };

    extern "C" {
        fn malloc(size: usize) -> *mut c_void;
    }

    // SAFETY: `malloc(bytecode.len())` returns null or a fresh writable buffer
    // of at least `bytecode.len()` bytes; `outsize` was verified non-null and
    // callers guarantee it is valid for writing a `usize`.
    unsafe {
        let copy = malloc(bytecode.len()).cast::<c_char>();
        if copy.is_null() {
            return core::ptr::null_mut();
        }
        core::ptr::copy_nonoverlapping(bytecode.as_ptr().cast::<c_char>(), copy, bytecode.len());
        *outsize = bytecode.len();
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::compile::{compile_source, SafeCompileOptions};

    #[test]
    fn compile_source_produces_valid_bytecode_matching_luau_compile() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let source = "local x = 1 + 2\nreturn x * 3\n";
        let safe_bc = compile_source(source, &SafeCompileOptions::default())
            .expect("valid Luau should compile");
        assert!(
            safe_bc.first().is_some_and(|&ver| ver >= 3),
            "expected bytecode version header >= 3, got {:?}",
            safe_bc.first()
        );

        let mut out_len = 0usize;
        let ptr = luau_compile(
            source.as_ptr().cast(),
            source.len(),
            core::ptr::null_mut(),
            &mut out_len,
        );
        assert!(!ptr.is_null());
        extern "C" {
            fn free(p: *mut c_void);
        }
        let ffi_bc = unsafe {
            let bytes = core::slice::from_raw_parts(ptr.cast::<u8>(), out_len).to_vec();
            free(ptr.cast());
            bytes
        };
        assert_eq!(safe_bc, ffi_bc);
    }

    #[test]
    fn library_member_constant_cb_copies_stack_string_with_embedded_nuls() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        unsafe extern "C" fn string_cb(
            _library: *const c_char,
            member: *const c_char,
            constant: *mut CompileConstant,
        ) {
            let raw = constant as CompileConstant;
            if CStr::from_ptr(member) == c"empty" {
                set_compile_constant_string(raw, core::ptr::null(), 0);
                return;
            }
            let mut stack_buf = *b"hi\0there";
            set_compile_constant_string(raw, stack_buf.as_ptr().cast::<c_char>(), stack_buf.len());
            // Overwrite the caller buffer immediately to prove ConstStringPool copied it.
            stack_buf.fill(b'Z');
            core::hint::black_box(&stack_buf);
        }

        let libs = [c"custom".as_ptr(), core::ptr::null()];
        let opts = CompileOptions {
            optimization_level: 2,
            libraries_with_known_members: libs.as_ptr(),
            library_member_constant_cb: Some(string_cb),
            ..CompileOptions::default()
        };

        let bc = compile_bytes_raw(
            b"return custom.msg .. custom.empty, #custom.msg\n",
            &opts,
            &ParseOptions::default(),
            None,
        )
        .expect("custom string constant callback should compile");
        assert!(
            bc.windows(b"hi\0there".len()).any(|w| w == b"hi\0there"),
            "folded bytecode must preserve copied bytes including embedded NUL"
        );
        assert!(
            !bc.windows(8).any(|w| w == b"ZZZZZZZZ"),
            "folded bytecode must not observe overwritten stack buffer"
        );
    }
}
