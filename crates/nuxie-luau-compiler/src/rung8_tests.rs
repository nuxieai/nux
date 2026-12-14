use crate::functions::compile_or_throw_compiler_alt_b::compile_or_throw_bytecode_builder_string_compile_options_parse_options;
use crate::records::compile_options::CompileOptions;
use nuxie_luau_ast::records::parse_options::ParseOptions;
use nuxie_luau_bytecode::records::bytecode_builder::BytecodeBuilder;

pub(crate) static FLAG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn class_inheritance_emits_newclass() {
    let _guard = FLAG_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let old = nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.get();
    nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.set(true);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let source =
            String::from("class Parent\nend\nclass Child extends Parent\nend\nreturn Child");
        let mut bytecode = BytecodeBuilder::new(None);
        bytecode.set_dump_flags(BytecodeBuilder::DUMP_CODE);
        compile_or_throw_bytecode_builder_string_compile_options_parse_options(
            &mut bytecode,
            &source,
            &CompileOptions::default(),
            &ParseOptions::default(),
        );

        (bytecode.get_bytecode().clone(), bytecode.dump_everything())
    }));

    nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.set(old);
    let (bytecode, dump) = result.expect("class inheritance compilation should succeed");
    assert!(!bytecode.starts_with('\0'));
    assert!(dump.contains("NEWCLASS R0 R255"));
    assert!(dump.contains("NEWCLASS R1 R0"));
}

#[test]
fn export_table_optimization_is_dark_by_default() {
    let _guard = FLAG_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let old_syntax = nuxie_luau_common::FFlag::LuauExportValueSyntax.get();
    let old_optimize = nuxie_luau_common::FFlag::LuauOptimizeExportTable.get();
    nuxie_luau_common::FFlag::LuauExportValueSyntax.set(true);

    let compile = |optimize: bool| {
        nuxie_luau_common::FFlag::LuauOptimizeExportTable.set(optimize);
        let mut bytecode = BytecodeBuilder::new(None);
        bytecode.set_dump_flags(BytecodeBuilder::DUMP_CODE);
        compile_or_throw_bytecode_builder_string_compile_options_parse_options(
            &mut bytecode,
            &String::from("export local x = 5"),
            &CompileOptions::default(),
            &ParseOptions::default(),
        );
        bytecode.dump_everything()
    };

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        (compile(false), compile(true))
    }));

    nuxie_luau_common::FFlag::LuauExportValueSyntax.set(old_syntax);
    nuxie_luau_common::FFlag::LuauOptimizeExportTable.set(old_optimize);
    let (legacy, optimized) = result.expect("both export paths should compile");
    assert!(legacy.contains("NEWTABLE"));
    assert!(optimized.contains("DUPTABLE"));
}
