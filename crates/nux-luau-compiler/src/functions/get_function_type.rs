use alloc::vec::Vec;
use nux_luau_ast::arena::AstArena;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_stat_type_alias::AstStatTypeAlias;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_bytecode_type::{
    LuauBytecodeType, LBC_TYPE_ANY, LBC_TYPE_FUNCTION, LBC_TYPE_TABLE,
};
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

use crate::functions::get_type::get_type;
use crate::records::builtin_ast_types::BuiltinAstTypes;
use crate::records::compile_options::HostVectorType;

#[allow(clippy::too_many_arguments)]
pub(crate) fn get_function_type(
    arena: &AstArena,
    func_ref: &AstExprFunction,
    type_aliases: &DenseHashMap<AstName, *mut AstStatTypeAlias>,
    host_vector_type: HostVectorType,
    userdata_types: &DenseHashMap<AstName, u8>,
    builtin_types: &BuiltinAstTypes,
    names: &AstNameTable,
    bytecode: &mut BytecodeBuilder<'_>,
) -> Vec<u8> {
    let self_ = func_ref.self_.is_some();

    let mut type_info = Vec::new();
    let args = arena.locals(func_ref.args);
    let args_size = args.len();
    type_info.reserve(
        args_size
            .saturating_add(usize::from(self_))
            .saturating_add(2),
    );

    type_info.push(LBC_TYPE_FUNCTION.0 as u8);
    type_info.push(usize::from(self_).saturating_add(args_size) as u8);

    if self_ {
        type_info.push(LBC_TYPE_TABLE.0 as u8);
    }

    let mut have_non_any_param = false;
    for &arg_id in args {
        let Some(arg) = arena.local(arg_id) else {
            type_info.push(LBC_TYPE_ANY.0 as u8);
            continue;
        };
        let mut seen_aliases = DenseHashSet::new(AstName::new());

        let ty = if !arg.annotation.is_null() {
            get_type(
                arg.annotation,
                func_ref.generics,
                type_aliases,
                host_vector_type,
                userdata_types,
                builtin_types,
                names,
                bytecode,
                &mut seen_aliases,
            )
        } else {
            LBC_TYPE_ANY
        };

        if ty != LBC_TYPE_ANY {
            have_non_any_param = true;
        }

        type_info.push(ty.0 as u8);
    }

    // If all parameters simplify to any, we can just omit type info for this function
    if !have_non_any_param {
        return Vec::new();
    }

    type_info
}
