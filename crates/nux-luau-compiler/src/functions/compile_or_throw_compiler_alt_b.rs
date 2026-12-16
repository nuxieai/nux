use crate::functions::compile_or_throw_compiler::compile_or_throw_bytecode_builder_parse_result_ast_name_table_compile_options;
use crate::records::compile_error::CompileError;
use crate::records::compile_options::CompileOptions;
use nux_luau_ast::records::allocator::Allocator;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::parse_errors::ParseErrors;
use nux_luau_ast::records::parse_options::ParseOptions;
use nux_luau_ast::records::parser::Parser;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;

/// Error returned by
/// [`compile_or_throw_bytecode_builder_string_compile_options_parse_options`].
///
/// Preserves the full [`ParseErrors`] list on syntax failure and the
/// [`CompileError`] on compilation failure without unwinding.
#[derive(Debug, Clone)]
pub enum CompileOrThrowError {
    Parse(ParseErrors),
    Compile(CompileError),
}

impl core::fmt::Display for CompileOrThrowError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Parse(errors) => core::fmt::Display::fmt(errors, f),
            Self::Compile(error) => f.write_str(&error.message),
        }
    }
}

impl std::error::Error for CompileOrThrowError {}

pub fn compile_or_throw_bytecode_builder_string_compile_options_parse_options(
    bytecode: &mut BytecodeBuilder<'_>,
    source: &str,
    options: &CompileOptions,
    parse_options: &ParseOptions,
) -> Result<(), CompileOrThrowError> {
    let mut allocator = Allocator::allocator();
    let mut names = AstNameTable::new(&mut allocator);
    let result = Parser::parse(
        source,
        source.len(),
        &mut names,
        &mut allocator,
        parse_options.clone(),
    );

    if !result.errors.is_empty() {
        return Err(CompileOrThrowError::Parse(ParseErrors::new(result.errors)));
    }

    compile_or_throw_bytecode_builder_parse_result_ast_name_table_compile_options(
        bytecode, &result, &mut names, options,
    )
    .map_err(CompileOrThrowError::Compile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_api_preserves_all_parse_diagnostics_and_compile_errors() {
        let mut bytecode = BytecodeBuilder::new(None);
        let err = compile_or_throw_bytecode_builder_string_compile_options_parse_options(
            &mut bytecode,
            "local =\nlocal =\n",
            &CompileOptions::default(),
            &ParseOptions::default(),
        )
        .expect_err("multiple syntax errors must fail");
        match err {
            CompileOrThrowError::Parse(parse_errors) => {
                assert!(
                    parse_errors.get_errors().len() >= 2,
                    "expected all syntax diagnostics to be preserved, got {}",
                    parse_errors.get_errors().len()
                );
            }
            CompileOrThrowError::Compile(other) => {
                panic!(
                    "expected ParseErrors variant, got CompileError: {}",
                    other.message
                );
            }
        }

        let mut many_locals = alloc::string::String::new();
        for i in 0..210 {
            many_locals.push_str(&alloc::format!("local v{i} = g()\n"));
        }
        many_locals.push_str("return v0\n");

        let mut bytecode = BytecodeBuilder::new(None);
        let err = compile_or_throw_bytecode_builder_string_compile_options_parse_options(
            &mut bytecode,
            &many_locals,
            &CompileOptions::default(),
            &ParseOptions::default(),
        )
        .expect_err("exceeding local register limit must return CompileError");
        assert!(matches!(err, CompileOrThrowError::Compile(_)));
    }

    #[test]
    fn builder_can_be_reused_after_compile_error_with_emitted_children() {
        let mut failing_src =
            alloc::string::String::from("local function child() return \"child_str\" end\n");
        for i in 0..210 {
            failing_src.push_str(&alloc::format!("local v{i} = child()\n"));
        }
        failing_src.push_str("return v0\n");

        let mut reused = BytecodeBuilder::new(None);
        let err = compile_or_throw_bytecode_builder_string_compile_options_parse_options(
            &mut reused,
            &failing_src,
            &CompileOptions::default(),
            &ParseOptions::default(),
        )
        .expect_err("exceeding local register limit after child proto must fail");
        assert!(matches!(err, CompileOrThrowError::Compile(_)));

        let valid_src = "local x = 1\nreturn x + 2\n";
        compile_or_throw_bytecode_builder_string_compile_options_parse_options(
            &mut reused,
            valid_src,
            &CompileOptions::default(),
            &ParseOptions::default(),
        )
        .expect("reused BytecodeBuilder must succeed after rolled-back compile error");

        let mut fresh = BytecodeBuilder::new(None);
        compile_or_throw_bytecode_builder_string_compile_options_parse_options(
            &mut fresh,
            valid_src,
            &CompileOptions::default(),
            &ParseOptions::default(),
        )
        .expect("fresh BytecodeBuilder must succeed");

        assert_eq!(
            reused.get_bytecode(),
            fresh.get_bytecode(),
            "reused BytecodeBuilder must not retain leaked protos or strings from failed compile"
        );
    }
}
