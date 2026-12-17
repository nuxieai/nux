use crate::records::builtin_ast_types::BuiltinAstTypes;
use crate::records::compile_options::{lookup_ast_name, ResolvedCompileOptions};
use crate::records::compiler::Compiler;
use crate::records::constant::ConstStringPool;
use crate::records::exports::Exports;
use nux_luau_ast::arena::{AstArena, ExprId, FuncId, LocalId, TypeId};
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::location::Location;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

impl<'a, 'enc> Compiler<'a, 'enc> {
    #[allow(clippy::self_named_constructors)]
    pub(crate) fn compiler(
        bytecode: &'a mut BytecodeBuilder<'enc>,
        options: &'a ResolvedCompileOptions<'a>,
        arena: &'a AstArena,
        names: &'a mut AstNameTable,
    ) -> Compiler<'a, 'enc> {
        let host_vector_type = options
            .vector_type
            .as_deref()
            .map(|s| lookup_ast_name(names, s))
            .unwrap_or_default();
        let export_name = names.get_or_add_str("__EXP");

        let mut compiler = Compiler {
            error: None,
            bytecode,
            options,
            arena,
            functions: DenseHashMap::new(FuncId::NONE),
            locals: DenseHashMap::new(LocalId::NONE),
            globals: DenseHashMap::new(AstName::default()),
            variables: DenseHashMap::new(LocalId::NONE),
            constants: DenseHashMap::new(ExprId::NONE),
            locstants: DenseHashMap::new(LocalId::NONE),
            const_strings: ConstStringPool::new(),
            table_constants: DenseHashMap::new(LocalId::NONE),
            table_shapes: DenseHashMap::new(ExprId::NONE),
            builtins: DenseHashMap::new(ExprId::NONE),
            userdata_types: DenseHashMap::new(AstName::default()),
            function_types: DenseHashMap::new(FuncId::NONE),
            local_types: DenseHashMap::new(LocalId::NONE),
            expr_types: DenseHashMap::new(ExprId::NONE),
            class_locals: DenseHashMap::new(AstName::default()),
            inline_builtins: DenseHashMap::new(ExprId::NONE),
            inline_builtins_backup: DenseHashMap::new(ExprId::NONE),
            expr_changes: Vec::new(),
            local_changes: Vec::new(),
            builtin_types: BuiltinAstTypes::new(host_vector_type),
            names,
            exports: Exports::new(AstLocal::new(
                export_name,
                Location::default(),
                LocalId::NONE,
                0,
                0,
                TypeId::NONE,
                true,
            )),
            builtins_fold: false,
            builtins_fold_library_k: DenseHashSet::new(AstName::default()),
            reg_top: 0,
            stack_size: 0,
            arg_count: 0,
            has_loops: false,
            has_multi_ret: false,
            current_function: FuncId::NONE,
            current_function_depth: 0,
            current_function_location: Location::default(),
            block_depth: 0,
            getfenv_used: false,
            setfenv_used: false,
            local_stack: Vec::new(),
            upvals: Vec::new(),
            loop_jumps: Vec::new(),
            loops: Vec::new(),
            inline_frames: Vec::new(),
            captures: Vec::new(),
        };

        compiler.local_stack.reserve(16);
        compiler.upvals.reserve(16);
        compiler
    }
}

pub(crate) fn compiler_compiler<'a, 'enc>(
    bytecode: &'a mut BytecodeBuilder<'enc>,
    options: &'a ResolvedCompileOptions<'a>,
    arena: &'a AstArena,
    names: &'a mut AstNameTable,
) -> Compiler<'a, 'enc> {
    Compiler::compiler(bytecode, options, arena, names)
}
