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

use crate::functions::compile_or_throw_compiler::compile_or_throw_with_input;
use crate::records::compile_options::{
    CompileOptions, CompileOptionsInput, ResolvedCompileOptions,
};

fn compile_bytes_with_input(
    source: &[u8],
    options: CompileOptionsInput<'_>,
    parse_options: &ParseOptions,
    encoder: Option<&mut dyn BytecodeEncoder>,
) -> Result<Vec<u8>, String> {
    LUAU_TIMETRACE_SCOPE!("compile", "Compiler");

    let mut allocator = Allocator::allocator();
    let mut names = AstNameTable::new();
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
    match compile_or_throw_with_input(&mut bcb, &result, &mut names, options) {
        Ok(()) => Ok(bcb.get_bytecode().to_vec()),
        Err(compile_error) => {
            let line = compile_error.get_location().begin.line.saturating_add(1);
            let error = alloc::format!(":{line}: {}", compile_error.message);
            Err(error)
        }
    }
}

pub(crate) fn compile_bytes_resolved(
    source: &[u8],
    options: &ResolvedCompileOptions<'_>,
    parse_options: &ParseOptions,
    encoder: Option<&mut dyn BytecodeEncoder>,
) -> Result<Vec<u8>, String> {
    compile_bytes_with_input(
        source,
        CompileOptionsInput::Safe(options),
        parse_options,
        encoder,
    )
}

pub(crate) fn compile_bytes_raw(
    source: &[u8],
    options: &CompileOptions,
    parse_options: &ParseOptions,
    encoder: Option<&mut dyn BytecodeEncoder>,
) -> Result<Vec<u8>, String> {
    compile_bytes_with_input(
        source,
        CompileOptionsInput::Raw(options),
        parse_options,
        encoder,
    )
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

/// Legacy raw-pointer entrypoint matching C++ `Luau::compile`.
///
/// Retained for legacy/FFI callers (such as benchmark/conformance harnesses).
/// Every non-null C-string pointer and NULL-terminated pointer array in
/// `options` that is active for the effective compilation levels (after
/// parsing) must remain valid for reads for the duration of compilation, and
/// `encoder` must be null or exclusively accessible. Prefer [`compile_source`]
/// / [`compile_source_bytes`] / [`compile_source_bytes_checked`] in new Rust
/// code.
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
/// harnesses). Raw C-string pointers in `options` are only read after parsing
/// succeeds and only when active for the effective compilation levels; any
/// active pointer must remain valid for reads for the duration of compilation.
/// Prefer [`compile_source`] / [`compile_source_bytes`] /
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
    let resolved =
        ResolvedCompileOptions::from_safe(options).map_err(CompileSourceError::Diagnostic)?;

    #[cfg(panic = "unwind")]
    let bytes = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        compile_bytes_resolved(source, &resolved, &ParseOptions::default(), None)
    })) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(message)) => return Err(CompileSourceError::Diagnostic(message)),
        Err(_) => return Err(CompileSourceError::InternalPanic),
    };

    #[cfg(not(panic = "unwind"))]
    let bytes = compile_bytes_resolved(source, &resolved, &ParseOptions::default(), None)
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
    fn compile_source_inlines_omitted_mutated_parameter_at_o2() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let opts = SafeCompileOptions {
            optimization_level: 2,
            ..SafeCompileOptions::default()
        };
        let source = "\
local function add_default(a, b)
    b = b or 1
    return a + b
end
return add_default(10)
";
        let bc = compile_source(source, &opts)
            .expect("O2 inlining with omitted mutated parameter must compile cleanly");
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

    #[test]
    fn reg_scope_restores_across_early_returns_without_leaking_registers() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        // Repeat every early-exit RegScope path >200 times inside one function.
        // If any path fails to restore `reg_top`, register allocation will fail
        // with "Exceeded local register limit".
        let mut src =
            String::from("local function test(a: number, t: any, f: any, ...)\n  local out = 0\n");
        for _ in 0..220 {
            src.push_str("  out = (true and f())\n");
            src.push_str("  out = (f() and a)\n");
            src.push_str("  out = (f() or 42)\n");
            src.push_str("  out = (1 - f())\n");
            src.push_str("  out = (1 + a)\n");
            src.push_str("  out = math.abs(f())\n");
            src.push_str("  out = bit32.extract(f(), 1, 2)\n");
            src.push_str("  out = select(1, ...)\n");
            src.push_str("  t.k = f()\n");
            src.push_str("  for i = 1, 2 do out = i end\n");
        }
        src.push_str("  return out\nend\nreturn test\n");

        let opts = SafeCompileOptions {
            optimization_level: 2,
            ..SafeCompileOptions::default()
        };
        let bc = compile_source(&src, &opts)
            .expect("repeated early-exit RegScope paths must not leak registers");
        assert!(bc.first().is_some_and(|&ver| ver >= 3));
    }

    #[test]
    fn safe_compile_options_match_raw_compile_options_and_apply_vector_and_disabled_builtins() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let src = concat!(
            "local function f(v: Vec, u: MyUD): number\n",
            "  local a = v + v\n",
            "  local b = Vec.new(1, 2, 3)\n",
            "  local c = math.abs(-5)\n",
            "  local d = type(123)\n",
            "  return a.x + b.x + c + #d + g\n",
            "end\n",
            "return f\n",
        );

        let safe_opts = SafeCompileOptions {
            optimization_level: 2,
            debug_level: 1,
            type_info_level: 1,
            coverage_level: 0,
            vector_lib: Some(String::from("Vec")),
            vector_ctor: Some(String::from("new")),
            vector_type: Some(String::from("Vec")),
            vector_precision: 0,
            mutable_globals: vec![String::from("g")],
            userdata_types: vec![String::from("MyUD")],
            libraries_with_known_members: vec![String::from("custom")],
            disabled_builtins: vec![
                String::from("math.abs"),
                String::from("type"),
                String::new(),
                String::from(".abs"),
                String::from("math."),
            ],
        };
        let safe_bc =
            compile_source(src, &safe_opts).expect("safe options with all fields should compile");

        let mut_globals = [c"g".as_ptr(), core::ptr::null()];
        let ud_types = [c"MyUD".as_ptr(), core::ptr::null()];
        let libs = [c"custom".as_ptr(), core::ptr::null()];
        let disabled = [
            c"math.abs".as_ptr(),
            c"type".as_ptr(),
            c"".as_ptr(),
            c".abs".as_ptr(),
            c"math.".as_ptr(),
            core::ptr::null(),
        ];
        let raw_opts = CompileOptions {
            optimization_level: 2,
            debug_level: 1,
            type_info_level: 1,
            coverage_level: 0,
            vector_lib: c"Vec".as_ptr(),
            vector_ctor: c"new".as_ptr(),
            vector_type: c"Vec".as_ptr(),
            vector_precision: 0,
            mutable_globals: mut_globals.as_ptr(),
            userdata_types: ud_types.as_ptr(),
            libraries_with_known_members: libs.as_ptr(),
            library_member_type_cb: None,
            library_member_constant_cb: None,
            disabled_builtins: disabled.as_ptr(),
        };
        let raw_bc = compile_bytes_raw(src.as_bytes(), &raw_opts, &ParseOptions::default(), None)
            .expect("raw options should compile");
        assert_eq!(safe_bc, raw_bc);

        // Verify disabled_builtins actually prevented folding `math.abs(-5)` and `type(123)`.
        let enabled_opts = SafeCompileOptions {
            disabled_builtins: Vec::new(),
            ..safe_opts.clone()
        };
        let enabled_bc = compile_source(src, &enabled_opts).expect("enabled builtins compile");
        assert_ne!(
            safe_bc, enabled_bc,
            "disabling math.abs and type must change generated bytecode"
        );

        // Verify vector_type affects emitted type info.
        let no_vec_type_opts = SafeCompileOptions {
            vector_type: None,
            ..safe_opts
        };
        let no_vec_type_bc =
            compile_source(src, &no_vec_type_opts).expect("compile without vector_type");
        assert_ne!(
            safe_bc, no_vec_type_bc,
            "vector_type must affect emitted function type info"
        );

        // Verify interior NUL rejection across all string option fields.
        for bad in [
            SafeCompileOptions {
                vector_lib: Some(String::from("a\0b")),
                ..SafeCompileOptions::default()
            },
            SafeCompileOptions {
                vector_ctor: Some(String::from("a\0b")),
                ..SafeCompileOptions::default()
            },
            SafeCompileOptions {
                vector_type: Some(String::from("a\0b")),
                ..SafeCompileOptions::default()
            },
            SafeCompileOptions {
                userdata_types: vec![String::from("a\0b")],
                ..SafeCompileOptions::default()
            },
            SafeCompileOptions {
                libraries_with_known_members: vec![String::from("a\0b")],
                ..SafeCompileOptions::default()
            },
            SafeCompileOptions {
                disabled_builtins: vec![String::from("a\0b")],
                ..SafeCompileOptions::default()
            },
        ] {
            let err = compile_source("return 1", &bad).expect_err("interior NUL must fail");
            assert!(err.contains("interior NUL"), "unexpected error: {err}");
        }
    }

    #[test]
    fn library_member_constant_cb_copies_stack_string_with_embedded_nuls() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        unsafe extern "C" fn string_cb(
            _library: *const core::ffi::c_char,
            member: *const core::ffi::c_char,
            constant: *mut crate::type_aliases::compile_constant::CompileConstant,
        ) {
            let raw = constant as crate::type_aliases::compile_constant::CompileConstant;
            if core::ffi::CStr::from_ptr(member) == c"empty" {
                crate::functions::set_compile_constant_string::set_compile_constant_string(
                    raw,
                    core::ptr::null(),
                    0,
                );
                return;
            }
            let mut stack_buf = *b"hi\0there";
            crate::functions::set_compile_constant_string::set_compile_constant_string(
                raw,
                stack_buf.as_ptr().cast::<core::ffi::c_char>(),
                stack_buf.len(),
            );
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

    #[test]
    fn compile_bytes_skips_raw_option_reads_on_syntax_error_and_unused_levels() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        struct DummyEncoder;
        impl BytecodeEncoder for DummyEncoder {
            fn encode(&mut self, _data: &mut [u32]) {}
        }
        let null_encoder: *mut dyn BytecodeEncoder = core::ptr::null_mut::<DummyEncoder>();

        let dangling_cstr = core::ptr::NonNull::<core::ffi::c_char>::dangling().as_ptr();
        let dangling_list = core::ptr::NonNull::<*const core::ffi::c_char>::dangling().as_ptr();

        // 1. Syntax error must never dereference any raw C-string option pointers.
        let bad_syntax_opts = CompileOptions {
            optimization_level: 2,
            type_info_level: 1,
            vector_lib: dangling_cstr,
            vector_ctor: dangling_cstr,
            vector_type: dangling_cstr,
            mutable_globals: dangling_list,
            userdata_types: dangling_list,
            libraries_with_known_members: dangling_list,
            disabled_builtins: dangling_list,
            ..CompileOptions::default()
        };
        let err_bc = compile_bytes(
            b"local =",
            &bad_syntax_opts,
            &ParseOptions::default(),
            null_encoder,
        );
        assert_eq!(err_bc.first(), Some(&0));

        // 2. At optimization_level=0 and type_info_level=0, disabled_builtins,
        // vector_*, and libraries_with_known_members are unused and must not be read.
        let o0_opts = CompileOptions {
            optimization_level: 0,
            type_info_level: 0,
            vector_lib: dangling_cstr,
            vector_ctor: dangling_cstr,
            vector_type: dangling_cstr,
            libraries_with_known_members: dangling_list,
            disabled_builtins: dangling_list,
            ..CompileOptions::default()
        };
        let o0_bc = compile_bytes(
            b"local x = 1 + 2\nreturn x\n",
            &o0_opts,
            &ParseOptions::default(),
            null_encoder,
        );
        assert!(o0_bc.first().is_some_and(|&ver| ver >= 3));

        // 3. When vector_ctor is null, vector_lib must not be read even at -O2.
        let no_ctor_opts = CompileOptions {
            optimization_level: 2,
            vector_lib: dangling_cstr,
            vector_ctor: core::ptr::null(),
            ..CompileOptions::default()
        };
        let o2_bc = compile_bytes(
            b"return math.abs(-3)\n",
            &no_ctor_opts,
            &ParseOptions::default(),
            null_encoder,
        );
        assert!(o2_bc.first().is_some_and(|&ver| ver >= 3));
    }

    #[test]
    fn host_vector_type_matches_builtin_spelling_on_inferred_and_annotated_locals() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let src = "local function f(x: number)\n  local y = 1\n  return x + y\nend\nreturn f\n";
        let default_opts = SafeCompileOptions {
            optimization_level: 2,
            type_info_level: 1,
            ..SafeCompileOptions::default()
        };
        let number_vec_opts = SafeCompileOptions {
            vector_type: Some(String::from("number")),
            ..default_opts.clone()
        };
        let default_bc = compile_source(src, &default_opts).expect("default compile");
        let number_vec_bc = compile_source(src, &number_vec_opts).expect("vector_type=number");
        assert_ne!(
            default_bc, number_vec_bc,
            "vector_type='number' must re-tag both annotated and inferred numeric types"
        );

        // Also verify inferred-only script (where 'number' does NOT appear in source text
        // and therefore is not interned in AstNameTable; `math.abs(a)` is inferred from
        // static `BuiltinAstTypes::number_type` and cannot be constant-folded away).
        let inferred_only =
            "local function g(a)\n  local y = math.abs(a)\n  return y + a\nend\nreturn g\n";
        let default_inferred =
            compile_source(inferred_only, &default_opts).expect("inferred default compile");
        let number_vec_inferred = compile_source(inferred_only, &number_vec_opts)
            .expect("inferred vector_type=number compile");
        assert_ne!(
            default_inferred, number_vec_inferred,
            "vector_type='number' must match static BuiltinAstTypes::number_type by spelling"
        );
        let raw_number_vec_opts = CompileOptions {
            optimization_level: 2,
            type_info_level: 1,
            vector_type: c"number".as_ptr(),
            ..CompileOptions::default()
        };
        let raw_inferred = compile_bytes_raw(
            inferred_only.as_bytes(),
            &raw_number_vec_opts,
            &ParseOptions::default(),
            None,
        )
        .expect("raw inferred vector_type=number compile");
        assert_eq!(number_vec_inferred, raw_inferred);
    }

    #[test]
    fn type_alias_shadowing_primitive_name_does_not_override_inferred_builtin_types() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let opts = SafeCompileOptions {
            optimization_level: 2,
            type_info_level: 1,
            debug_level: 0,
            ..SafeCompileOptions::default()
        };
        let without_alias =
            "\nlocal function f(a)\n  local y = math.abs(a)\n  return y + a\nend\nreturn f\n";
        let with_alias =
            "type number = string\nlocal function f(a)\n  local y = math.abs(a)\n  return y + a\nend\nreturn f\n";
        assert_eq!(
            compile_source(without_alias, &opts).expect("compile without alias"),
            compile_source(with_alias, &opts).expect("compile with alias"),
            "user `type number = string` must not shadow inferred BuiltinAstTypes::number_type"
        );
    }

    #[test]
    fn record_table_keys_remain_valid_after_name_table_growth() {
        let mut src = String::from("local t = { first_record_key = 1, second_record_key = 2 }\n");
        for i in 0..300 {
            src.push_str(&alloc::format!("local ident_growth_{i} = {i}\n"));
        }
        src.push_str("return t, ident_growth_0\n");

        let bc = compile_source(&src, &SafeCompileOptions::default())
            .expect("table record keys must survive AstNameTable reallocation");
        assert!(
            bc.windows(b"first_record_key".len())
                .any(|w| w == b"first_record_key"),
            "first record key missing from compiled bytecode"
        );
        assert!(
            bc.windows(b"second_record_key".len())
                .any(|w| w == b"second_record_key"),
            "second record key missing from compiled bytecode"
        );
    }

    #[test]
    fn write_only_quoted_table_property_is_ignored_when_inferring_reads() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let opts = SafeCompileOptions {
            optimization_level: 2,
            type_info_level: 1,
            debug_level: 0,
            ..SafeCompileOptions::default()
        };
        let split_src =
            "local function f(t: { write [\"x\"]: number, read x: any })\n  return 1 + t.x\nend\nreturn f\n";
        let read_only_src =
            "local function f(t: { read x: any })\n  return 1 + t.x\nend\nreturn f\n";
        let number_src =
            "local function f(t: { read x: number })\n  return 1 + t.x\nend\nreturn f\n";

        let split_bc = compile_source(split_src, &opts).expect("compile split read/write type");
        let read_only_bc = compile_source(read_only_src, &opts).expect("compile read-only type");
        let number_bc = compile_source(number_src, &opts).expect("compile number read type");

        assert_eq!(
            split_bc, read_only_bc,
            "reading `t.x` must skip `write [\"x\"]: number` and use `read x: any`"
        );
        assert_ne!(
            split_bc, number_bc,
            "commutative ADDK rewrite must not trigger when only the write type is `number`"
        );
    }

    #[test]
    fn library_constant_folding_is_gated_per_referenced_global() {
        let _flag_lock = crate::rung8_tests::FLAG_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _flags = nux_luau_common::ScopedAllFlags::enter(true);

        let opts = SafeCompileOptions {
            optimization_level: 2,
            debug_level: 0,
            libraries_with_known_members: vec![String::from("HostLibrary")],
            ..SafeCompileOptions::default()
        };

        let without_type = "\nmath = { pi = 7 }\nreturn math.pi\n";
        let with_quoted_type =
            "type Shape = { [\"HostLibrary\"]: boolean }\nmath = { pi = 7 }\nreturn math.pi\n";
        let folded_math_pi = "return math.pi\n";

        let bc_without = compile_source(without_type, &opts).expect("compile without type");
        let bc_with = compile_source(with_quoted_type, &opts).expect("compile with quoted type");
        let bc_folded = compile_source(folded_math_pi, &opts).expect("compile folded math.pi");
        assert_eq!(
            bc_with, bc_without,
            "unused quoted table-type key matching libraries_with_known_members must not fold overwritten `math.pi`"
        );
        assert_ne!(bc_with, bc_folded);

        static CALLBACK_COUNT: core::sync::atomic::AtomicUsize =
            core::sync::atomic::AtomicUsize::new(0);
        extern "C" fn record_const_cb(
            _library: *const core::ffi::c_char,
            _member: *const core::ffi::c_char,
            constant: *mut crate::type_aliases::compile_constant::CompileConstant,
        ) {
            CALLBACK_COUNT.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
            crate::functions::set_compile_constant_number::set_compile_constant_number(
                constant as crate::type_aliases::compile_constant::CompileConstant,
                42.0,
            );
        }

        let libs = [c"HostLibrary".as_ptr(), core::ptr::null()];
        let raw_opts = CompileOptions {
            optimization_level: 2,
            debug_level: 0,
            libraries_with_known_members: libs.as_ptr(),
            library_member_constant_cb: Some(record_const_cb),
            ..CompileOptions::default()
        };

        // An unlisted global must not trigger the callback even when a quoted
        // type property interns a listed library name.
        CALLBACK_COUNT.store(0, core::sync::atomic::Ordering::SeqCst);
        let _ = compile_bytes_raw(
            b"type Shape = { [\"HostLibrary\"]: boolean }\nreturn OtherLib.k\n",
            &raw_opts,
            &ParseOptions::default(),
            None,
        )
        .expect("compile OtherLib.k");
        assert_eq!(
            CALLBACK_COUNT.load(core::sync::atomic::Ordering::SeqCst),
            0,
            "unlisted global must not invoke library_member_constant_cb"
        );

        // A written listed library must not trigger the callback even when
        // `math` is eligible for folding in the same chunk.
        CALLBACK_COUNT.store(0, core::sync::atomic::Ordering::SeqCst);
        let _ = compile_bytes_raw(
            b"local p = math.pi\nHostLibrary = { k = 7 }\nreturn p, HostLibrary.k\n",
            &raw_opts,
            &ParseOptions::default(),
            None,
        )
        .expect("compile written HostLibrary");
        assert_eq!(
            CALLBACK_COUNT.load(core::sync::atomic::Ordering::SeqCst),
            0,
            "written library global must not invoke library_member_constant_cb"
        );

        // An unwritten listed library still folds via the callback.
        CALLBACK_COUNT.store(0, core::sync::atomic::Ordering::SeqCst);
        let bc_custom_folded = compile_bytes_raw(
            b"return HostLibrary.k\n",
            &raw_opts,
            &ParseOptions::default(),
            None,
        )
        .expect("compile eligible HostLibrary.k");
        assert_eq!(
            CALLBACK_COUNT.load(core::sync::atomic::Ordering::SeqCst),
            1,
            "eligible library global must invoke library_member_constant_cb"
        );
        let bc_literal = compile_source("return 42\n", &opts).expect("compile return 42");
        assert_eq!(
            bc_custom_folded, bc_literal,
            "HostLibrary.k must fold to constant 42"
        );
    }
}
