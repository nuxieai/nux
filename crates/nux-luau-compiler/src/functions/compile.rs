use alloc::string::String;
use alloc::vec::Vec;
use nux_luau_ast::records::allocator::Allocator;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::parse_options::ParseOptions;
use nux_luau_ast::records::parse_result::ParseResult;
use nux_luau_ast::records::parser::Parser;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_bytecode::records::bytecode_encoder::BytecodeEncoder;
use nux_luau_common::functions::format::format;
use nux_luau_common::macros::luau_timetrace_scope::LUAU_TIMETRACE_SCOPE;

use crate::functions::compile_or_throw_compiler::compile_or_throw_bytecode_builder_parse_result_ast_name_table_compile_options;
use crate::records::compile_error::CompileError;
use crate::records::compile_options::CompileOptions;

pub(crate) fn compile_bytes_raw(
    source: &[u8],
    options: &CompileOptions,
    parse_options: &ParseOptions,
    encoder: Option<*mut dyn BytecodeEncoder>,
) -> Result<Vec<u8>, String> {
    LUAU_TIMETRACE_SCOPE!("compile", "Compiler");

    let mut allocator = Allocator::allocator();
    let mut names = AstNameTable::new(&mut allocator);
    let result: ParseResult = Parser::parse_bytes(
        source,
        source.len(),
        &mut names,
        &mut allocator,
        parse_options.clone(),
    );

    if let Some(parse_error) = result.errors.first() {
        let line = parse_error.get_location().begin.line.saturating_add(1);
        let error = format!(":{line}: {}", parse_error.what());
        return Err(error);
    }

    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut bcb = BytecodeBuilder::new(encoder);
        compile_or_throw_bytecode_builder_parse_result_ast_name_table_compile_options(
            &mut bcb, &result, &mut names, options,
        );
        bcb.get_bytecode().to_vec()
    })) {
        Ok(bytecode) => Ok(bytecode),
        Err(payload) => match payload.downcast::<CompileError>() {
            // C++ `catch (CompileError& e)`: the panic payload IS the thrown
            // CompileError; recover its location/message rather than raising anew.
            Ok(compile_error) => {
                let line = compile_error.get_location().begin.line.saturating_add(1);
                let error = format!(":{line}: {}", compile_error.message);
                Err(error)
            }
            Err(other) => std::panic::resume_unwind(other),
        },
    }
}

pub fn compile(
    source: &String,
    options: &CompileOptions,
    parse_options: &ParseOptions,
    encoder: *mut dyn BytecodeEncoder,
) -> Vec<u8> {
    compile_bytes(source.as_bytes(), options, parse_options, encoder)
}

/// [`compile`] over raw source bytes. C++ `Luau::compile` takes a
/// `std::string`, which is bytes: a source may hold non-UTF-8 bytes in its
/// string literals (Latin-1 conformance scripts do).
pub fn compile_bytes(
    source: &[u8],
    options: &CompileOptions,
    parse_options: &ParseOptions,
    encoder: *mut dyn BytecodeEncoder,
) -> Vec<u8> {
    match compile_bytes_raw(source, options, parse_options, Some(encoder)) {
        Ok(bytecode) => bytecode,
        Err(error) => BytecodeBuilder::get_error(&error),
    }
}

/// Pointer-free compilation options for [`compile_source`] and
/// [`compile_source_bytes`].
///
/// Mirrors [`CompileOptions`] without raw C string pointers or FFI callbacks so
/// safe Rust callers cannot pass dangling or non-NUL-terminated pointers.
#[cfg(panic = "unwind")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeCompileOptions {
    pub optimization_level: i32,
    pub debug_level: i32,
    pub type_info_level: i32,
    pub coverage_level: i32,
    pub vector_lib: Option<String>,
    pub vector_ctor: Option<String>,
    pub vector_type: Option<String>,
    pub vector_precision: i32,
    pub mutable_globals: Vec<String>,
    pub userdata_types: Vec<String>,
    pub libraries_with_known_members: Vec<String>,
    pub disabled_builtins: Vec<String>,
}

#[cfg(panic = "unwind")]
impl Default for SafeCompileOptions {
    fn default() -> Self {
        Self {
            optimization_level: 1,
            debug_level: 1,
            type_info_level: 0,
            coverage_level: 0,
            vector_lib: None,
            vector_ctor: None,
            vector_type: None,
            vector_precision: 0,
            mutable_globals: Vec::new(),
            userdata_types: Vec::new(),
            libraries_with_known_members: Vec::new(),
            disabled_builtins: Vec::new(),
        }
    }
}

#[cfg(panic = "unwind")]
fn to_optional_cstring(
    field: &str,
    value: Option<&str>,
) -> Result<Option<alloc::ffi::CString>, String> {
    match value {
        Some(s) => alloc::ffi::CString::new(s)
            .map(Some)
            .map_err(|_| format!("invalid compile option `{field}`: contains interior NUL byte")),
        None => Ok(None),
    }
}

#[cfg(panic = "unwind")]
struct NullTerminatedCStrings {
    _storage: Vec<alloc::ffi::CString>,
    ptrs: Vec<*const core::ffi::c_char>,
}

#[cfg(panic = "unwind")]
impl NullTerminatedCStrings {
    fn build(field: &str, values: &[String]) -> Result<Option<Self>, String> {
        if values.is_empty() {
            return Ok(None);
        }
        let mut storage = Vec::with_capacity(values.len());
        for value in values {
            let cstr = alloc::ffi::CString::new(value.as_str()).map_err(|_| {
                format!("invalid compile option `{field}`: contains interior NUL byte")
            })?;
            storage.push(cstr);
        }
        let mut ptrs = Vec::with_capacity(storage.len().saturating_add(1));
        for cstr in &storage {
            ptrs.push(cstr.as_ptr());
        }
        ptrs.push(core::ptr::null());
        Ok(Some(Self {
            _storage: storage,
            ptrs,
        }))
    }

    fn as_ptr(list: Option<&Self>) -> *const *const core::ffi::c_char {
        match list {
            Some(inner) => inner.ptrs.as_ptr(),
            None => core::ptr::null(),
        }
    }
}

/// Structured error returned by [`compile_source_bytes_checked`].
#[cfg(panic = "unwind")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileSourceError {
    /// Expected parse, compile, or option-validation diagnostic.
    Diagnostic(String),
    /// Unexpected internal panic recovered at the compiler unwind boundary.
    InternalPanic,
}

#[cfg(panic = "unwind")]
impl CompileSourceError {
    pub fn into_message(self) -> String {
        match self {
            Self::Diagnostic(message) => message,
            Self::InternalPanic => String::from(":0: compilation failed"),
        }
    }
}

/// Compile Luau source bytes into raw Luau bytecode, distinguishing expected
/// parse/compile diagnostics from recovered internal compiler panics.
///
/// Available only in `panic = "unwind"` builds because the ported compiler
/// signals `CompileError` via unwinding and recovers it with `catch_unwind`.
#[cfg(panic = "unwind")]
pub fn compile_source_bytes_checked(
    source: &[u8],
    options: &SafeCompileOptions,
) -> Result<Vec<u8>, CompileSourceError> {
    let vector_lib = to_optional_cstring("vector_lib", options.vector_lib.as_deref())
        .map_err(CompileSourceError::Diagnostic)?;
    let vector_ctor = to_optional_cstring("vector_ctor", options.vector_ctor.as_deref())
        .map_err(CompileSourceError::Diagnostic)?;
    let vector_type = to_optional_cstring("vector_type", options.vector_type.as_deref())
        .map_err(CompileSourceError::Diagnostic)?;
    let mutable_globals =
        NullTerminatedCStrings::build("mutable_globals", &options.mutable_globals)
            .map_err(CompileSourceError::Diagnostic)?;
    let userdata_types = NullTerminatedCStrings::build("userdata_types", &options.userdata_types)
        .map_err(CompileSourceError::Diagnostic)?;
    let libraries_with_known_members = NullTerminatedCStrings::build(
        "libraries_with_known_members",
        &options.libraries_with_known_members,
    )
    .map_err(CompileSourceError::Diagnostic)?;
    let disabled_builtins =
        NullTerminatedCStrings::build("disabled_builtins", &options.disabled_builtins)
            .map_err(CompileSourceError::Diagnostic)?;

    let raw_options = CompileOptions {
        optimization_level: options.optimization_level as core::ffi::c_int,
        debug_level: options.debug_level as core::ffi::c_int,
        type_info_level: options.type_info_level as core::ffi::c_int,
        coverage_level: options.coverage_level as core::ffi::c_int,
        vector_lib: vector_lib
            .as_ref()
            .map_or(core::ptr::null(), |s| s.as_ptr()),
        vector_ctor: vector_ctor
            .as_ref()
            .map_or(core::ptr::null(), |s| s.as_ptr()),
        vector_type: vector_type
            .as_ref()
            .map_or(core::ptr::null(), |s| s.as_ptr()),
        vector_precision: options.vector_precision as core::ffi::c_int,
        mutable_globals: NullTerminatedCStrings::as_ptr(mutable_globals.as_ref()),
        userdata_types: NullTerminatedCStrings::as_ptr(userdata_types.as_ref()),
        libraries_with_known_members: NullTerminatedCStrings::as_ptr(
            libraries_with_known_members.as_ref(),
        ),
        library_member_type_cb: None,
        library_member_constant_cb: None,
        disabled_builtins: NullTerminatedCStrings::as_ptr(disabled_builtins.as_ref()),
    };

    let bytes = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        compile_bytes_raw(source, &raw_options, &ParseOptions::default(), None)
    })) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(message)) => return Err(CompileSourceError::Diagnostic(message)),
        Err(_) => return Err(CompileSourceError::InternalPanic),
    };
    match bytes.split_first() {
        Some((0, message)) => Err(CompileSourceError::Diagnostic(
            String::from_utf8_lossy(message).into_owned(),
        )),
        Some(_) => Ok(bytes),
        None => Err(CompileSourceError::Diagnostic(String::from(
            "the Luau compiler returned empty bytecode",
        ))),
    }
}

/// Compile Luau source bytes into raw Luau bytecode without requiring FFI
/// pointers or a custom [`BytecodeEncoder`].
///
/// Returns `Ok(bytecode)` on success, or `Err(message)` with the formatted
/// parse/compile diagnostic (`":<line>: <reason>"`) on failure.
///
/// Available only in `panic = "unwind"` builds because the ported compiler
/// signals `CompileError` via unwinding and recovers it with `catch_unwind`.
#[cfg(panic = "unwind")]
pub fn compile_source_bytes(
    source: &[u8],
    options: &SafeCompileOptions,
) -> Result<Vec<u8>, String> {
    compile_source_bytes_checked(source, options).map_err(CompileSourceError::into_message)
}

/// Compile a Luau source string into raw Luau bytecode.
///
/// Available only in `panic = "unwind"` builds because the ported compiler
/// signals `CompileError` via unwinding and recovers it with `catch_unwind`.
#[cfg(panic = "unwind")]
pub fn compile_source(source: &str, options: &SafeCompileOptions) -> Result<Vec<u8>, String> {
    compile_source_bytes(source.as_bytes(), options)
}

#[cfg(all(test, panic = "unwind"))]
mod tests {
    use super::*;
    use crate::functions::luau_compile::luau_compile;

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
            fn free(p: *mut core::ffi::c_void);
        }
        let ffi_bc = unsafe {
            let bytes = core::slice::from_raw_parts(ptr.cast::<u8>(), out_len).to_vec();
            free(ptr.cast());
            bytes
        };
        assert_eq!(safe_bc, ffi_bc);
    }

    #[test]
    fn compile_source_reports_syntax_and_compile_errors() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let syntax_err = compile_source("local =", &SafeCompileOptions::default())
            .expect_err("syntax error should return Err");
        assert!(
            syntax_err.starts_with(":1:"),
            "expected line-prefixed syntax diagnostic, got {syntax_err:?}"
        );

        // Exceeding local register limit triggers a CompileError throw/catch.
        let mut many_locals = String::new();
        for i in 0..210 {
            many_locals.push_str(&format!("local v{i} = g()\n"));
        }
        many_locals.push_str("return v0\n");
        let compile_err = compile_source(&many_locals, &SafeCompileOptions::default())
            .expect_err("too many live locals should return CompileError");
        assert!(
            compile_err.starts_with(':'),
            "expected line-prefixed compile diagnostic, got {compile_err:?}"
        );
    }

    #[test]
    fn compile_source_respects_options_and_non_utf8_bytes() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let source = "local function f(a, b) return a + b end\nreturn f(1, 2)\n";
        for opt in [0, 1, 2] {
            for debug in [0, 1, 2] {
                let opts = SafeCompileOptions {
                    optimization_level: opt,
                    debug_level: debug,
                    ..SafeCompileOptions::default()
                };
                let bc = compile_source(source, &opts)
                    .unwrap_or_else(|e| panic!("opt={opt}, debug={debug} failed: {e}"));
                assert!(bc.first().is_some_and(|&ver| ver >= 3));
            }
        }

        // Exercise string-list and optional-string fields without raw pointers.
        let opts_with_strings = SafeCompileOptions {
            optimization_level: 2,
            vector_lib: Some(String::from("Vector3")),
            vector_ctor: Some(String::from("new")),
            mutable_globals: vec![String::from("math")],
            disabled_builtins: vec![String::from("math.abs")],
            ..SafeCompileOptions::default()
        };
        let bc_strings = compile_source(
            "return math.abs(-1), Vector3.new(1, 2, 3)",
            &opts_with_strings,
        )
        .expect("safe string options should compile cleanly");
        assert!(bc_strings.first().is_some_and(|&ver| ver >= 3));

        // Interior NUL bytes in option strings are rejected cleanly.
        let bad_opts = SafeCompileOptions {
            mutable_globals: vec![String::from("bad\0global")],
            ..SafeCompileOptions::default()
        };
        let nul_err = compile_source("return 1", &bad_opts)
            .expect_err("interior NUL byte in option must return Err");
        assert!(nul_err.contains("interior NUL"));

        // Latin-1 bytes inside a string literal.
        let latin1 = b"return \"\xff\xfe\"\n";
        let bc = compile_source_bytes(latin1, &SafeCompileOptions::default())
            .expect("non-UTF-8 string literal bytes should compile");
        assert!(bc.first().is_some_and(|&ver| ver >= 3));
    }

    #[test]
    fn compile_source_handles_out_of_range_bit32_fold_at_o2_without_overflow() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let opts = SafeCompileOptions {
            optimization_level: 2,
            ..SafeCompileOptions::default()
        };
        for src in [
            "return bit32.extract(1, 2147483647, 1)",
            "return bit32.extract(1, 1e20, 1)",
            "return bit32.replace(1, 2, 2147483647, 1)",
            "return bit32.replace(1, 2, 1e20, 1)",
        ] {
            let bc = compile_source(src, &opts)
                .unwrap_or_else(|e| panic!("expected compilation to succeed for {src}: {e}"));
            assert!(!bc.is_empty() && bc[0] != 0);
        }
    }
}
