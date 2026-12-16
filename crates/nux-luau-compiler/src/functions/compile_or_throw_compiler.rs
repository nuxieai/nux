use crate::enums::global::Global;
use crate::functions::analyze_builtins::analyze_builtins;
use crate::functions::assign_mutable::assign_mutable;
use crate::functions::build_table_constant_map::build_table_constant_map;
use crate::functions::build_type_map::build_type_map;
use crate::functions::fold_constants::fold_constants;
use crate::functions::get_global_state::get_global_state;
use crate::functions::predict_table_shapes::predict_table_shapes;
use crate::functions::set_compile_options_for_native_compilation::set_compile_options_for_native_compilation;
use crate::functions::track_values::{track_values, track_values_deprecated};
use crate::records::compile_error::CompileError;
use crate::records::compile_options::CompileOptions;
use crate::records::compiler::Compiler;
use crate::records::fenv_visitor::FenvVisitor;
use crate::records::function_visitor::FunctionVisitor;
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
    input_options: &CompileOptions,
) -> Result<(), CompileError> {
    LUAU_TIMETRACE_SCOPE!("compileOrThrow", "Compiler");

    LUAU_ASSERT!(!parse_result.root.is_null());
    LUAU_ASSERT!(parse_result.errors.is_empty());

    let mut options = *input_options;
    let mut main_flags = 0u8;

    for hc in &parse_result.hotcomments {
        if hc.header {
            if let Some(value) = hc.content.strip_prefix("optimize ") {
                let level = value.parse::<i32>().unwrap_or(0).clamp(0, 2);
                options.optimization_level = level;
            }

            if hc.content == "native" {
                main_flags |= LuauProtoFlag::LPF_NATIVE_MODULE as u8;
                set_compile_options_for_native_compilation(&mut options);
            }
        }
    }

    let root = parse_result.root;
    let root_node = root as *mut AstNode;

    let mut functions = Vec::<*mut AstExprFunction>::new();
    {
        let mut function_visitor = FunctionVisitor::new(&mut functions);
        unsafe {
            nux_luau_ast::visit::ast_stat_visit(root as *mut AstStat, &mut function_visitor);
        }

        if function_visitor.has_native_function {
            set_compile_options_for_native_compilation(&mut options);
        }
    }

    let mut compiler = Compiler::compiler(bytecode, &options, names);

    assign_mutable(
        &mut compiler.globals,
        compiler.names,
        options.mutable_globals,
    );
    if nux_luau_common::FFlag::LuauOptimizeExportTable.get() {
        track_values(
            &mut compiler.globals,
            &mut compiler.variables,
            &mut compiler.class_locals,
            &mut compiler.exports.exported_functions,
            &mut compiler.exports.exported_variables,
            root_node,
        );
    } else {
        track_values_deprecated(
            &mut compiler.globals,
            &mut compiler.variables,
            &mut compiler.class_locals,
            root_node,
        );
    }

    if options.optimization_level >= 1
        && (!compiler.names.get(c"getfenv".as_ptr()).value.is_null()
            || !compiler.names.get(c"setfenv".as_ptr()).value.is_null())
    {
        let mut fenv_visitor =
            FenvVisitor::fenv_visitor(&mut compiler.getfenv_used, &mut compiler.setfenv_used);
        unsafe {
            nux_luau_ast::visit::ast_stat_visit(root as *mut AstStat, &mut fenv_visitor);
        }
    }

    if options.optimization_level >= 2 && !compiler.getfenv_used && !compiler.setfenv_used {
        compiler.builtins_fold = true;

        let math = compiler.names.get(c"math".as_ptr());
        if !math.value.is_null() && get_global_state(&compiler.globals, math) == Global::Default {
            compiler.builtins_fold_library_k = true;
        } else if !options.libraries_with_known_members.is_null() {
            unsafe {
                let mut ptr = options.libraries_with_known_members;
                while !(*ptr).is_null() {
                    let name = compiler.names.get(*ptr);
                    if !name.value.is_null()
                        && get_global_state(&compiler.globals, name) == Global::Default
                    {
                        compiler.builtins_fold_library_k = true;
                        break;
                    }
                    ptr = ptr.add(1);
                }
            }
        }
    }

    if options.optimization_level >= 1 {
        analyze_builtins(
            &mut compiler.builtins,
            &compiler.globals,
            &compiler.variables,
            &options,
            root_node,
            compiler.names,
        );

        build_table_constant_map(
            &mut compiler.table_constants,
            &compiler.variables,
            root_node,
        );

        fold_constants(
            &mut compiler.constants,
            &mut compiler.variables,
            &mut compiler.locstants,
            compiler.builtins_fold.then_some(&compiler.builtins),
            compiler.builtins_fold_library_k,
            options.vector_precision == 1,
            options.library_member_constant_cb,
            root_node,
            compiler.names,
            &compiler.table_constants,
            None,
            None,
        )?;

        predict_table_shapes(&mut compiler.table_shapes, root_node);
    }

    if !options.userdata_types.is_null() {
        unsafe {
            let mut ptr = options.userdata_types;
            let mut count: usize = 0;
            while !(*ptr).is_null() {
                let name = compiler.names.get(*ptr);
                if !name.value.is_null() {
                    let name_str = core::ffi::CStr::from_ptr(name.value).to_string_lossy();
                    *compiler.userdata_types.get_or_insert(name) =
                        compiler.bytecode.add_userdata_type(&name_str) as u8;
                }
                ptr = ptr.add(1);
                count = count.saturating_add(1);
            }

            let limit = usize::from(
                LBC_TYPE_TAGGED_USERDATA_END
                    .0
                    .saturating_sub(LBC_TYPE_TAGGED_USERDATA_BASE.0),
            );
            if count > limit {
                return Err(CompileError::from_args(
                    (*root).base.base.location,
                    format_args!("Exceeded userdata type limit in the compilation options"),
                ));
            }
        }
    }

    if options.type_info_level >= 1 || options.optimization_level >= 2 {
        build_type_map(
            &mut compiler.function_types,
            &mut compiler.local_types,
            &mut compiler.expr_types,
            root_node,
            options.vector_type,
            &compiler.userdata_types,
            &compiler.builtin_types,
            &compiler.builtins,
            &compiler.globals,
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

    let mut main = unsafe {
        AstExprFunction::new(
            (*root).base.base.location,
            AstArray::default(),
            AstArray::default(),
            AstArray::default(),
            core::ptr::null_mut(),
            AstArray::default(),
            true,
            Default::default(),
            root,
            0,
            AstName::default(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            None,
        )
    };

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
