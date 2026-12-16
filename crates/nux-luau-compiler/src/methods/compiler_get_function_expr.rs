use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_group::AstExprGroup;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_expr_instantiate::AstExprInstantiate;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_expr_type_assertion::AstExprTypeAssertion;
use nux_luau_ast::records::ast_node::AstNode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_function_expr(&mut self, node: *mut AstExpr) -> *mut AstExprFunction {
        unsafe {
            let expr_local = nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(node as *mut AstNode);
            if !expr_local.is_null() {
                let Some(lv) = self.variables.find(&(*expr_local).local) else {
                    return core::ptr::null_mut();
                };
                if lv.written || lv.init.is_null() {
                    return core::ptr::null_mut();
                }

                return self.get_function_expr(lv.init);
            }

            let expr_index =
                nux_luau_ast::rtti::ast_node_as::<AstExprIndexName>(node as *mut AstNode);
            if !expr_index.is_null() {
                let value = self.try_index_constant_table(expr_index);
                if !value.is_null() {
                    return self.get_function_expr(value);
                }

                return core::ptr::null_mut();
            }

            let expr_group = nux_luau_ast::rtti::ast_node_as::<AstExprGroup>(node as *mut AstNode);
            if !expr_group.is_null() {
                return self.get_function_expr((*expr_group).expr);
            }

            let expr_assertion =
                nux_luau_ast::rtti::ast_node_as::<AstExprTypeAssertion>(node as *mut AstNode);
            if !expr_assertion.is_null() {
                return self.get_function_expr((*expr_assertion).expr);
            }

            let expr_instantiate =
                nux_luau_ast::rtti::ast_node_as::<AstExprInstantiate>(node as *mut AstNode);
            if !expr_instantiate.is_null() {
                return self.get_function_expr((*expr_instantiate).expr);
            }

            nux_luau_ast::rtti::ast_node_as::<AstExprFunction>(node as *mut AstNode)
        }
    }
}
