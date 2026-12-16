use core::ffi::c_char;

use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::global::Global;
use crate::functions::get_global_state::get_global_state;

pub fn is_matching_global_member(
    globals: &DenseHashMap<AstName, Global>,
    expr: &AstExprIndexName,
    library: *const c_char,
    member: *const c_char,
) -> bool {
    let expr_global = unsafe {
        nux_luau_ast::rtti::ast_node_as::<AstExprGlobal>(
            expr.expr as *mut nux_luau_ast::records::ast_node::AstNode,
        )
        .as_ref()
    };

    if let Some(object) = expr_global {
        return get_global_state(globals, object.name) == Global::Default
            && object.name.operator_eq_c_char(library)
            && expr.index.operator_eq_c_char(member);
    }

    false
}
