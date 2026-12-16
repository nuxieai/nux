use alloc::string::String;
use alloc::vec::Vec;
use nux_luau_ast::records::allocator::Allocator;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::parse_options::ParseOptions;
use nux_luau_ast::records::parse_result::ParseResult;
use nux_luau_ast::records::parser::Parser;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_bytecode::records::bytecode_encoder::BytecodeEncoder;
use nux_luau_common::macros::luau_timetrace_scope::LUAU_TIMETRACE_SCOPE;

use crate::functions::compile_or_throw_compiler::compile_or_throw_bytecode_builder_parse_result_ast_name_table_compile_options;
use crate::records::compile_options::CompileOptions;

pub(crate) fn compile_bytes_raw(
    source: &[u8],
    options: &CompileOptions,
    parse_options: &ParseOptions,
    encoder: Option<&mut dyn BytecodeEncoder>,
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
        let error = alloc::format!(":{line}: {}", parse_error.what());
        return Err(error);
    }

    let mut bcb = BytecodeBuilder::new(encoder);
    match compile_or_throw_bytecode_builder_parse_result_ast_name_table_compile_options(
        &mut bcb, &result, &mut names, options,
    ) {
        Ok(()) => Ok(bcb.get_bytecode().to_vec()),
        Err(compile_error) => {
            let line = compile_error.get_location().begin.line.saturating_add(1);
            let error = alloc::format!(":{line}: {}", compile_error.message);
            Err(error)
        }
    }
}

/// Legacy raw-pointer encoder bridge used by [`compile`] and [`compile_bytes`].
///
/// Defers forming an `&mut dyn BytecodeEncoder` until
/// `BytecodeBuilder::end_function` actually invokes `encode`, matching the
/// pre-existing behavior where syntax or early compile errors never touch the
/// encoder pointer.
struct LazyRawEncoder(*mut dyn BytecodeEncoder);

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
///
/// Retained for legacy raw-pointer callers (such as benchmark/conformance
/// harnesses). Prefer [`compile_source`] / [`compile_source_bytes`] /
/// [`compile_source_bytes_checked`] in new Rust code.
pub fn compile_bytes(
    source: &[u8],
    options: &CompileOptions,
    parse_options: &ParseOptions,
    encoder: *mut dyn BytecodeEncoder,
) -> Vec<u8> {
    let mut raw_encoder = LazyRawEncoder(encoder);
    let encoder_ref = if encoder.is_null() {
        None
    } else {
        Some(&mut raw_encoder as &mut dyn BytecodeEncoder)
    };
    match compile_bytes_raw(source, options, parse_options, encoder_ref) {
        Ok(bytecode) => bytecode,
        Err(error) => BytecodeBuilder::get_error(&error),
    }
}

/// Pointer-free compilation options for [`compile_source`] and
/// [`compile_source_bytes`].
///
/// Mirrors [`CompileOptions`] without raw C string pointers or FFI callbacks so
/// safe Rust callers cannot pass dangling or non-NUL-terminated pointers.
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

fn to_optional_cstring(
    field: &str,
    value: Option<&str>,
) -> Result<Option<alloc::ffi::CString>, String> {
    match value {
        Some(s) => alloc::ffi::CString::new(s).map(Some).map_err(|_| {
            alloc::format!("invalid compile option `{field}`: contains interior NUL byte")
        }),
        None => Ok(None),
    }
}

struct NullTerminatedCStrings {
    _storage: Vec<alloc::ffi::CString>,
    ptrs: Vec<*const core::ffi::c_char>,
}

impl NullTerminatedCStrings {
    fn build(field: &str, values: &[String]) -> Result<Option<Self>, String> {
        if values.is_empty() {
            return Ok(None);
        }
        let mut storage = Vec::with_capacity(values.len());
        for value in values {
            let cstr = alloc::ffi::CString::new(value.as_str()).map_err(|_| {
                alloc::format!("invalid compile option `{field}`: contains interior NUL byte")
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileSourceError {
    /// Expected parse, compile, or option-validation diagnostic.
    Diagnostic(String),
    /// Unexpected internal panic recovered at the compiler unwind boundary
    /// (only possible in `panic = "unwind"` builds).
    InternalPanic,
}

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
/// Works on both `panic = "unwind"` and `panic = "abort"` targets (including
/// `wasm32-unknown-unknown`): parse and compile diagnostics are propagated via
/// `Result` without unwinding.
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

    #[cfg(panic = "unwind")]
    let bytes = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        compile_bytes_raw(source, &raw_options, &ParseOptions::default(), None)
    })) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(message)) => return Err(CompileSourceError::Diagnostic(message)),
        Err(_) => return Err(CompileSourceError::InternalPanic),
    };

    #[cfg(not(panic = "unwind"))]
    let bytes = compile_bytes_raw(source, &raw_options, &ParseOptions::default(), None)
        .map_err(CompileSourceError::Diagnostic)?;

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
pub fn compile_source_bytes(
    source: &[u8],
    options: &SafeCompileOptions,
) -> Result<Vec<u8>, String> {
    compile_source_bytes_checked(source, options).map_err(CompileSourceError::into_message)
}

/// Compile a Luau source string into raw Luau bytecode.
pub fn compile_source(source: &str, options: &SafeCompileOptions) -> Result<Vec<u8>, String> {
    compile_source_bytes(source.as_bytes(), options)
}

#[cfg(test)]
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

        // Exceeding local register limit triggers a CompileError without unwinding.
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
    fn compile_source_handles_non_unwinding_parser_and_compiler_limits() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let opts = SafeCompileOptions::default();

        // 1. Parser recursion limit exceeded under the default LuauRecursionLimit (1000)
        // (previously raised via ParseError::raise).
        let mut deep_parens = String::from("return ");
        for _ in 0..1200 {
            deep_parens.push('(');
        }
        deep_parens.push('1');
        for _ in 0..1200 {
            deep_parens.push(')');
        }
        let err = compile_source_bytes_checked(deep_parens.as_bytes(), &opts)
            .expect_err("deeply nested parens must fail with diagnostic");
        assert!(
            matches!(err, CompileSourceError::Diagnostic(ref m) if m.contains("recursion")),
            "expected recursion-limit Diagnostic (not InternalPanic), got {err:?}"
        );

        // 2. Parser error limit exceeded
        let many_syntax_errors = "local =\n".repeat(200);
        let err = compile_source_bytes_checked(many_syntax_errors.as_bytes(), &opts)
            .expect_err("many syntax errors must fail with diagnostic");
        assert!(matches!(err, CompileSourceError::Diagnostic(_)));

        // 3. Upvalue limit exceeded (>200 non-constant upvalues across two scopes
        // so neither enclosing function hits the 200-local limit first).
        let mut many_upvals = String::new();
        for i in 0..105 {
            many_upvals.push_str(&format!("local a{i} = g()\n"));
        }
        many_upvals.push_str("return function()\n");
        for i in 0..105 {
            many_upvals.push_str(&format!("  local b{i} = g()\n"));
        }
        many_upvals.push_str("  return function() return ");
        for i in 0..105 {
            if i > 0 {
                many_upvals.push_str(" + ");
            }
            many_upvals.push_str(&format!("a{i} + b{i}"));
        }
        many_upvals.push_str(" end\nend\n");
        let err = compile_source_bytes_checked(many_upvals.as_bytes(), &opts)
            .expect_err("too many upvalues must fail with diagnostic");
        assert!(
            matches!(err, CompileSourceError::Diagnostic(ref m) if m.contains("upvalue")),
            "expected upvalue limit diagnostic, got {err:?}"
        );

        // 4. Invalid break / continue / vararg outside vararg function / export errors
        for bad in [
            "break",
            "continue",
            "local function f() return ... end",
            "repeat continue; local x = 1 until x == 1",
            "local function f() export local x = 1 end",
            "export local x = 1\nreturn 1",
        ] {
            let err = compile_source_bytes_checked(bad.as_bytes(), &opts)
                .expect_err(&format!("expected diagnostic for {bad:?}"));
            assert!(
                matches!(err, CompileSourceError::Diagnostic(_)),
                "expected Diagnostic for {bad:?}, got {err:?}"
            );
            assert!(compile_source(bad, &opts).is_err());
            assert!(compile_source_bytes(bad.as_bytes(), &opts).is_err());
        }

        // 5. Userdata type limit exceeded (>32)
        let too_many_ud = SafeCompileOptions {
            userdata_types: (0..40).map(|i| format!("UD{i}")).collect(),
            ..SafeCompileOptions::default()
        };
        let err = compile_source_bytes_checked(b"return 1", &too_many_ud)
            .expect_err("too many userdata types must fail with diagnostic");
        assert!(
            matches!(err, CompileSourceError::Diagnostic(ref m) if m.contains("userdata")),
            "expected userdata diagnostic, got {err:?}"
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

    #[test]
    fn compile_source_handles_deeply_nested_types_tables_and_blocks() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let opts = SafeCompileOptions::default();

        // 300 nested array types: valid under default LuauRecursionLimit (1000)
        // and must stay well within debug / WASM stack budgets.
        let mut nested_arrays_ok = String::from("type T = ");
        for _ in 0..300 {
            nested_arrays_ok.push('{');
        }
        nested_arrays_ok.push_str("number");
        for _ in 0..300 {
            nested_arrays_ok.push('}');
        }
        nested_arrays_ok.push_str("\nreturn 1\n");
        let bc = compile_source(&nested_arrays_ok, &opts)
            .expect("300 nested array types must compile cleanly");
        assert!(bc.first().is_some_and(|&ver| ver >= 3));

        // 600 nested array types exceed LuauRecursionLimit (each `{...}` increments
        // twice: parse_simple_type + parse_table_type) and must fail cleanly with
        // a diagnostic rather than overflowing the stack.
        let mut nested_arrays_limit = String::from("type T = ");
        for _ in 0..600 {
            nested_arrays_limit.push('{');
        }
        nested_arrays_limit.push_str("number");
        for _ in 0..600 {
            nested_arrays_limit.push('}');
        }
        let err = compile_source_bytes_checked(nested_arrays_limit.as_bytes(), &opts)
            .expect_err("600 nested array types must exceed recursion limit");
        assert!(
            matches!(err, CompileSourceError::Diagnostic(ref m) if m.contains("recursion")),
            "expected recursion-limit diagnostic, got {err:?}"
        );

        // Nested parenthesized types and nested generic types.
        let mut nested_group_types = String::from("type G = ");
        for _ in 0..250 {
            nested_group_types.push('(');
        }
        nested_group_types.push_str("number");
        for _ in 0..250 {
            nested_group_types.push(')');
        }
        nested_group_types.push_str("\nreturn 1\n");
        assert!(compile_source(&nested_group_types, &opts).is_ok());

        let mut nested_generic_types = String::from("type R = ");
        for _ in 0..250 {
            nested_generic_types.push_str("A<");
        }
        nested_generic_types.push_str("number");
        for _ in 0..250 {
            nested_generic_types.push('>');
        }
        nested_generic_types.push_str("\nreturn 1\n");
        assert!(compile_source(&nested_generic_types, &opts).is_ok());

        // Nested table constructors and nested if blocks.
        let mut nested_tables = String::from("return ");
        for _ in 0..250 {
            nested_tables.push('{');
        }
        nested_tables.push('1');
        for _ in 0..250 {
            nested_tables.push('}');
        }
        assert!(compile_source(&nested_tables, &opts).is_ok());

        let mut nested_ifs = String::new();
        for _ in 0..180 {
            nested_ifs.push_str("if true then\n");
        }
        nested_ifs.push_str("return 1\n");
        for _ in 0..180 {
            nested_ifs.push_str("end\n");
        }
        assert!(compile_source(&nested_ifs, &opts).is_ok());
    }

    #[test]
    fn compile_bytes_does_not_dereference_encoder_on_syntax_error() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        struct DummyEncoder;
        impl BytecodeEncoder for DummyEncoder {
            fn encode(&mut self, _data: &mut [u32]) {
                panic!("encoder must not be invoked on a syntax error");
            }
        }

        // Non-null dangling pointer: must never be converted to `&mut` or
        // dereferenced when parsing fails.
        let dangling: *mut dyn BytecodeEncoder =
            core::ptr::NonNull::<DummyEncoder>::dangling().as_ptr();
        let bytes = compile_bytes(
            b"local =",
            &CompileOptions::default(),
            &ParseOptions::default(),
            dangling,
        );
        assert_eq!(bytes.first(), Some(&0));
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn constant_folding_stops_invoking_callbacks_after_string_length_overflow() {
        use core::sync::atomic::{AtomicUsize, Ordering};

        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        static CALL_COUNT: AtomicUsize = AtomicUsize::new(0);
        CALL_COUNT.store(0, Ordering::SeqCst);

        extern "C" fn overflow_cb(
            _library: *const core::ffi::c_char,
            _member: *const core::ffi::c_char,
            constant: *mut crate::type_aliases::compile_constant::CompileConstant,
        ) {
            CALL_COUNT.fetch_add(1, Ordering::SeqCst);
            let raw = constant as crate::type_aliases::compile_constant::CompileConstant;
            crate::functions::set_compile_constant_string::set_compile_constant_string(
                raw,
                c"x".as_ptr(),
                (u32::MAX as usize).saturating_add(1),
            );
            // Subsequent fallback setters in the same callback must not erase
            // the sticky StringLengthOverflow error sentinel.
            crate::functions::set_compile_constant_nil::set_compile_constant_nil(raw);
            crate::functions::set_compile_constant_boolean::set_compile_constant_boolean(raw, true);
            crate::functions::set_compile_constant_number::set_compile_constant_number(raw, 42.0);
            crate::functions::set_compile_constant_integer_64::set_compile_constant_integer_64(
                raw, 7,
            );
            crate::functions::set_compile_constant_vector::set_compile_constant_vector(
                raw, 1.0, 2.0, 3.0, 0.0,
            );
            crate::functions::set_compile_constant_vectord::set_compile_constant_vectord(
                raw, 1.0, 2.0, 3.0, 0.0,
            );
            crate::functions::set_compile_constant_string::set_compile_constant_string(
                raw,
                c"fallback".as_ptr(),
                8,
            );
        }

        let libs = [c"custom".as_ptr(), core::ptr::null()];
        let opts = CompileOptions {
            optimization_level: 2,
            libraries_with_known_members: libs.as_ptr(),
            library_member_constant_cb: Some(overflow_cb),
            ..CompileOptions::default()
        };

        let err = compile_bytes_raw(
            b"local a = custom.first + custom.second\nlocal b = custom.third\nreturn a, b\n",
            &opts,
            &ParseOptions::default(),
            None,
        )
        .expect_err("string length overflow must fail compilation");
        assert!(
            err.contains("Exceeded custom string constant length limit"),
            "unexpected diagnostic: {err}"
        );
        assert_eq!(
            CALL_COUNT.load(Ordering::SeqCst),
            1,
            "constant folding must stop invoking callbacks after a fatal error"
        );
    }
}
