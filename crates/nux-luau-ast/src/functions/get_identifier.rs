use crate::arena::AstArena;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_global::AstExprGlobal;
use crate::records::ast_expr_local::AstExprLocal;
use crate::records::ast_name::AstName;
use crate::records::ast_node::AstNode;

#[allow(non_snake_case)]
pub fn get_identifier(arena: &AstArena, node: *mut AstExpr) -> AstName {
    if node.is_null() {
        return AstName::new();
    }

    let local_id = unsafe {
        let node_base = node as *mut AstNode;

        let global = crate::rtti::ast_node_as::<AstExprGlobal>(node_base);
        if !global.is_null() {
            return (*global).name;
        }

        let local = crate::rtti::ast_node_as::<AstExprLocal>(node_base);
        if !local.is_null() {
            Some((*local).local)
        } else {
            None
        }
    };

    if let Some(id) = local_id {
        if let Some(local) = arena.local(id) {
            return local.name;
        }
    }

    AstName::new()
}
