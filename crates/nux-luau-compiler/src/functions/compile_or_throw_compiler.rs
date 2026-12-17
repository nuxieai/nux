use crate::enums::global::Global;
use crate::functions::analyze_builtins::analyze_builtins;
use crate::functions::assign_mutable::assign_mutable;
use crate::functions::build_table_constant_map::build_table_constant_map;
use crate::functions::build_type_map::build_type_map;
use crate::functions::fold_constants::fold_constants;
use crate::functions::get_global_state::get_global_state;
use crate::functions::predict_table_shapes::predict_table_shapes;
use crate::functions::track_values::{track_values, track_values_deprecated};
use crate::records::compile_error::CompileError;
use crate::records::compile_options::{
    lookup_ast_name, CompileOptions, CompileOptionsInput, HostVectorType, ResolvedCompileOptions,
};
use crate::records::compiler::Compiler;
use crate::records::fenv_visitor::FenvVisitor;
use crate::records::function_visitor::FunctionVisitor;
use nux_luau_ast::arena::{AstSlice, LocalId};
use nux_luau_ast::records::ast_array::AstArray;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat::AstStat;
use nux_luau_ast::records::parse_result::ParseResult;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_bytecode_type::{
    LBC_TYPE_TAGGED_USERDATA_BASE, LBC_TYPE_TAGGED_USERDATA_END,
};
use nux_luau_common::enums::luau_proto_flag::LuauProtoFlag;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::macros::luau_timetrace_scope::LUAU_TIMETRACE_SCOPE;

pub fn compile_or_throw_bytecode_builder_parse_result_ast_name_table_compile_options(
    bytecode: &mut BytecodeBuilder<'_>,
    parse_result: &ParseResult,
    names: &mut AstNameTable,
    input_options: &CompileOptions,
) -> Result<(), CompileError> {
    compile_or_throw_with_input(
        bytecode,
        parse_result,
        names,
        CompileOptionsInput::Raw(input_options),
    )
}

pub(crate) fn compile_or_throw_resolved(
    bytecode: &mut BytecodeBuilder<'_>,
    parse_result: &ParseResult,
    names: &mut AstNameTable,
    input_options: &ResolvedCompileOptions<'_>,
) -> Result<(), CompileError> {
    compile_or_throw_with_input(
        bytecode,
        parse_result,
        names,
        CompileOptionsInput::Safe(input_options),
    )
}

pub(crate) fn compile_or_throw_with_input(
    bytecode: &mut BytecodeBuilder<'_>,
    parse_result: &ParseResult,
    names: &mut AstNameTable,
    input_options: CompileOptionsInput<'_>,
) -> Result<(), CompileError> {
    let checkpoint = bytecode.checkpoint();
    let result = compile_or_throw_inner(bytecode, parse_result, names, input_options);
    if result.is_err() {
        bytecode.rollback(checkpoint);
    }
    result
}

fn compile_or_throw_inner(
    bytecode: &mut BytecodeBuilder<'_>,
    parse_result: &ParseResult,
    names: &mut AstNameTable,
    input_options: CompileOptionsInput<'_>,
) -> Result<(), CompileError> {
    LUAU_TIMETRACE_SCOPE!("compileOrThrow", "Compiler");

    LUAU_ASSERT!(!parse_result.root.is_null());
    LUAU_ASSERT!(parse_result.errors.is_empty());

    let mut optimization_level = input_options.optimization_level();
    let mut type_info_level = input_options.type_info_level();
    let mut main_flags = 0u8;

    for hc in &parse_result.hotcomments {
        if hc.header {
            if let Some(value) = hc.content.strip_prefix("optimize ") {
                let level = value.parse::<i32>().unwrap_or(0).clamp(0, 2);
                optimization_level = level;
            }

            if hc.content == "native" {
                main_flags |= LuauProtoFlag::LPF_NATIVE_MODULE as u8;
                optimization_level = 2;
                type_info_level = 1;
            }
        }
    }

    let root = parse_result.root;
    let root_node = root as *mut AstNode;
    let arena = &parse_result.arena;

    let mut functions = Vec::<*mut AstExprFunction>::new();
    let root_location = {
        let mut function_visitor = FunctionVisitor::new(arena, &mut functions);
        let loc = unsafe {
            nux_luau_ast::visit::ast_stat_visit(arena, root as *mut AstStat, &mut function_visitor);
            (*root).base.base.location
        };

        if function_visitor.has_native_function {
            optimization_level = 2;
            type_info_level = 1;
        }
        loc
    };

    let options = input_options.resolve(optimization_level, type_info_level);
    let host_vector_type = HostVectorType::from_option(names, options.vector_type.as_deref());

    let mut compiler = Compiler::compiler(bytecode, &options, arena, names);

    assign_mutable(
        &mut compiler.globals,
        compiler.names,
        &options.mutable_globals,
    );
    if nux_luau_common::FFlag::LuauOptimizeExportTable.get() {
        track_values(
            arena,
            &mut compiler.globals,
            &mut compiler.variables,
            &mut compiler.class_locals,
            &mut compiler.exports.exported_functions,
            &mut compiler.exports.exported_variables,
            root_node,
        );
    } else {
        track_values_deprecated(
            arena,
            &mut compiler.globals,
            &mut compiler.variables,
            &mut compiler.class_locals,
            root_node,
        );
    }

    if options.optimization_level >= 1 {
        let getfenv_name = compiler.names.get_str("getfenv");
        let setfenv_name = compiler.names.get_str("setfenv");
        if !getfenv_name.is_empty() || !setfenv_name.is_empty() {
            let mut fenv_visitor = FenvVisitor::fenv_visitor(
                getfenv_name,
                setfenv_name,
                &mut compiler.getfenv_used,
                &mut compiler.setfenv_used,
            );
            unsafe {
                nux_luau_ast::visit::ast_stat_visit(arena, root as *mut AstStat, &mut fenv_visitor);
            }
        }
    }

    if options.optimization_level >= 2 && !compiler.getfenv_used && !compiler.setfenv_used {
        compiler.builtins_fold = true;

        let math = compiler.names.get_str("math");
        if !math.is_empty() && get_global_state(&compiler.globals, math) == Global::Default {
            compiler.builtins_fold_library_k.insert(math);
        }
        if options.library_member_constant_cb.is_some() {
            for lib_name in options.libraries_with_known_members.iter() {
                let name = lookup_ast_name(compiler.names, lib_name);
                if !name.is_empty() && get_global_state(&compiler.globals, name) == Global::Default
                {
                    compiler.builtins_fold_library_k.insert(name);
                }
            }
        }
    }

    if options.optimization_level >= 1 {
        analyze_builtins(
            arena,
            &mut compiler.builtins,
            &compiler.globals,
            &compiler.variables,
            &options,
            root_node,
            compiler.names,
        );

        build_table_constant_map(
            arena,
            &mut compiler.table_constants,
            &compiler.variables,
            root_node,
        );

        fold_constants(
            arena,
            &mut compiler.constants,
            &mut compiler.variables,
            &mut compiler.locstants,
            &mut compiler.const_strings,
            compiler.builtins_fold.then_some(&compiler.builtins),
            &compiler.builtins_fold_library_k,
            options.vector_precision == 1,
            options.library_member_constant_cb,
            root_node,
            compiler.names,
            &compiler.table_constants,
            None,
            None,
        )?;

        predict_table_shapes(arena, &mut compiler.table_shapes, root_node, compiler.names);
    }

    if !options.userdata_types.is_empty() {
        for ud_name in options.userdata_types.iter() {
            let name = lookup_ast_name(compiler.names, ud_name);
            if !name.is_empty() {
                let tag = compiler.bytecode.add_userdata_type(ud_name) as u8;
                compiler.userdata_types.set(name, tag);
            }
        }

        let limit = usize::from(
            LBC_TYPE_TAGGED_USERDATA_END
                .0
                .saturating_sub(LBC_TYPE_TAGGED_USERDATA_BASE.0),
        );
        if options.userdata_types.len() > limit {
            return Err(CompileError::from_args(
                root_location,
                format_args!("Exceeded userdata type limit in the compilation options"),
            ));
        }
    }

    if options.type_info_level >= 1 || options.optimization_level >= 2 {
        build_type_map(
            arena,
            &mut compiler.function_types,
            &mut compiler.local_types,
            &mut compiler.expr_types,
            root_node,
            host_vector_type,
            &compiler.userdata_types,
            &compiler.builtin_types,
            &compiler.builtins,
            &compiler.globals,
            compiler.names,
            options.library_member_type_cb,
            compiler.bytecode,
        );
    }

    for expr in functions {
        let mut protoflags = 0u8;
        compiler
            .compile_function(expr, &mut protoflags)
            .map_err(|_| compiler.take_error())?;

        if (protoflags & LuauProtoFlag::LPF_NATIVE_FUNCTION as u8) != 0
            && (main_flags & LuauProtoFlag::LPF_NATIVE_MODULE as u8) == 0
        {
            main_flags |= LuauProtoFlag::LPF_NATIVE_FUNCTION as u8;
        }
    }

    let mut main = AstExprFunction::new(
        root_location,
        AstSlice::EMPTY,
        AstArray::default(),
        AstArray::default(),
        LocalId::NONE,
        AstSlice::EMPTY,
        true,
        Default::default(),
        root,
        0,
        AstName::default(),
        core::ptr::null_mut(),
        core::ptr::null_mut(),
        None,
    );

    let mainid = compiler
        .compile_function(&mut main, &mut main_flags)
        .map_err(|_| compiler.take_error())?;

    let main_ptr = &mut main as *mut AstExprFunction;
    let mainf = compiler.functions.find(&main_ptr);
    LUAU_ASSERT!(mainf.is_some_and(|f| f.upvals.is_empty()));

    compiler.bytecode.set_main_function(mainid);
    compiler.bytecode.finalize();
    Ok(())
}
