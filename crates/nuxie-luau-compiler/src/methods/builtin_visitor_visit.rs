use crate::records::symbol::Symbol;
use nuxie_luau_ast::records::ast_expr::AstExpr;
use nuxie_luau_ast::records::ast_expr_global::AstExprGlobal;
use nuxie_luau_ast::records::ast_expr_local::AstExprLocal;
use nuxie_luau_ast::records::ast_name::AstName;

pub fn extract_l_value_symbol(target: &AstExpr) -> Option<Symbol> {
    unsafe {
        let local = nuxie_luau_ast::rtti::ast_node_as::<AstExprLocal>(
            target as *const AstExpr as *mut nuxie_luau_ast::records::ast_node::AstNode,
        );
        if !local.is_null() {
            return Some(Symbol::from_local((*local).local));
        }

        let global = nuxie_luau_ast::rtti::ast_node_as::<AstExprGlobal>(
            target as *const AstExpr as *mut nuxie_luau_ast::records::ast_node::AstNode,
        );
        if !global.is_null() {
            return Some(Symbol::from_global((*global).name));
        }

        None
    }
}
