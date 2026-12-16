use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_group::AstExprGroup;
use nux_luau_ast::records::ast_expr_type_assertion::AstExprTypeAssertion;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::rtti::{ast_node_as, AstNodeClass};

pub fn unwrap_expr_of_type<T>(node: *mut AstExpr) -> *mut T
where
    T: AstNodeClass,
{
    if node.is_null() {
        return core::ptr::null_mut();
    }

    let expr = unsafe { ast_node_as::<T>(node as *mut AstNode) };
    if !expr.is_null() {
        return expr;
    }

    if let Some(group) = unsafe { ast_node_as::<AstExprGroup>(node as *mut AstNode).as_ref() } {
        return unwrap_expr_of_type::<T>(group.expr);
    }

    if let Some(assertion) =
        unsafe { ast_node_as::<AstExprTypeAssertion>(node as *mut AstNode).as_ref() }
    {
        return unwrap_expr_of_type::<T>(assertion.expr);
    }

    core::ptr::null_mut()
}
