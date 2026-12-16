use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::rtti;

pub fn get_table_hint(expr: *mut AstExpr, names: &AstNameTable) -> *mut AstExprTable {
    if expr.is_null() {
        return core::ptr::null_mut();
    }

    let table = unsafe { rtti::ast_node_as::<AstExprTable>(expr as *mut AstNode) };
    if !table.is_null() {
        return table;
    }

    if let Some(call_ref) =
        unsafe { rtti::ast_node_as::<AstExprCall>(expr as *mut AstNode).as_ref() }
    {
        if !call_ref.self_ {
            if let [arg0, _] = *call_ref.args.as_slice() {
                if let Some(func_ref) = unsafe {
                    rtti::ast_node_as::<AstExprGlobal>(call_ref.func as *mut AstNode).as_ref()
                } {
                    if names.eq_str(func_ref.name, "setmetatable") {
                        let table_arg =
                            unsafe { rtti::ast_node_as::<AstExprTable>(arg0 as *mut AstNode) };
                        if !table_arg.is_null() {
                            return table_arg;
                        }
                    }
                }
            }
        }
    }

    core::ptr::null_mut()
}
