use crate::records::symbol::Symbol;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_name::AstName;

pub fn extract_l_value_symbol(target: &AstExpr) -> Option<Symbol> {
    unsafe {
        let local = nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(
            target as *const AstExpr as *mut nux_luau_ast::records::ast_node::AstNode,
        );
        if !local.is_null() {
            return Some(Symbol::from_local((*local).local));
        }

        let global = nux_luau_ast::rtti::ast_node_as::<AstExprGlobal>(
            target as *const AstExpr as *mut nux_luau_ast::records::ast_node::AstNode,
        );
        if !global.is_null() {
            return Some(Symbol::from_global((*global).name));
        }

        None
    }
}
