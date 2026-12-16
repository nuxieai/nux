use crate::functions::compile::compile_bytes_raw;
use crate::records::compile_options::CompileOptions;
use crate::records::lua_compile_options::LuaCompileOptions;
use core::ffi::c_char;
use nux_luau_ast::records::parse_options::ParseOptions;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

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

    let (source_bytes, opts) = unsafe {
        let opts = if !options.is_null() {
            let c_opts = &*options;
            CompileOptions {
                optimization_level: c_opts.optimization_level as core::ffi::c_int,
                debug_level: c_opts.debug_level as core::ffi::c_int,
                type_info_level: c_opts.type_info_level as core::ffi::c_int,
                coverage_level: c_opts.coverage_level as core::ffi::c_int,
                vector_lib: c_opts.vector_lib,
                vector_ctor: c_opts.vector_ctor,
                vector_type: c_opts.vector_type,
                vector_precision: c_opts.vector_precision as core::ffi::c_int,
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
        fn malloc(size: usize) -> *mut core::ffi::c_void;
    }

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
