use crate::functions::compile_or_throw_compiler_alt_b::compile_or_throw_bytecode_builder_string_compile_options_parse_options;
use crate::records::compile_options::CompileOptions;
use nux_luau_ast::records::parse_options::ParseOptions;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;

pub(crate) static FLAG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) struct ScopedFlag {
    flag: &'static nux_luau_common::records::f_value::FValue<bool>,
    previous: bool,
}

impl ScopedFlag {
    pub(crate) fn enter(
        flag: &'static nux_luau_common::records::f_value::FValue<bool>,
        value: bool,
    ) -> Self {
        let previous = flag.get();
        flag.set(value);
        Self { flag, previous }
    }
}

impl Drop for ScopedFlag {
    fn drop(&mut self) {
        self.flag.set(self.previous);
    }
}

#[test]
fn class_inheritance_emits_newclass() {
    let _guard = FLAG_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let _flag = ScopedFlag::enter(&nux_luau_common::FFlag::DebugLuauUserDefinedClasses, true);

    let source = "class Parent\nend\nclass Child extends Parent\nend\nreturn Child";
    let mut bytecode = BytecodeBuilder::new(None);
    bytecode.set_dump_flags(BytecodeBuilder::DUMP_CODE);
    compile_or_throw_bytecode_builder_string_compile_options_parse_options(
        &mut bytecode,
        source,
        &CompileOptions::default(),
        &ParseOptions::default(),
    )
    .expect("class inheritance compilation should succeed");

    let dump = bytecode.dump_everything();
    assert!(!bytecode.get_bytecode().starts_with(b"\0"));
    assert!(dump.contains("NEWCLASS R0 R255"));
    assert!(dump.contains("NEWCLASS R1 R0"));
}

#[test]
fn export_table_optimization_is_dark_by_default() {
    let _guard = FLAG_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let _syntax = ScopedFlag::enter(&nux_luau_common::FFlag::LuauExportValueSyntax, true);
    let _optimize = ScopedFlag::enter(&nux_luau_common::FFlag::LuauOptimizeExportTable, false);

    let compile = |optimize: bool| {
        nux_luau_common::FFlag::LuauOptimizeExportTable.set(optimize);
        let mut bytecode = BytecodeBuilder::new(None);
        bytecode.set_dump_flags(BytecodeBuilder::DUMP_CODE);
        compile_or_throw_bytecode_builder_string_compile_options_parse_options(
            &mut bytecode,
            "export local x = 5",
            &CompileOptions::default(),
            &ParseOptions::default(),
        )
        .expect("export path should compile");
        bytecode.dump_everything()
    };

    let legacy = compile(false);
    let optimized = compile(true);
    assert!(legacy.contains("NEWTABLE"));
    assert!(optimized.contains("DUPTABLE"));
}
