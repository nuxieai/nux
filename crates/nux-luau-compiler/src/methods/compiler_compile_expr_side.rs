use crate::records::compiler::Compiler;
use crate::records::reg_scope::RegScope;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use nux_luau_ast::rtti;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_side(
        &mut self,
        node: *mut AstExpr,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            let ast_node = &*(node as *mut nux_luau_ast::records::ast_node::AstNode);
            if rtti::ast_node_is::<AstExprLocal>(ast_node)
                || rtti::ast_node_is::<AstExprGlobal>(ast_node)
                || rtti::ast_node_is::<AstExprVarargs>(ast_node)
                || rtti::ast_node_is::<AstExprFunction>(ast_node)
                || self.is_constant(node)
            {
                return Ok(());
            }

            if rtti::ast_node_as::<AstExprCall>(
                node as *mut nux_luau_ast::records::ast_node::AstNode,
            )
            .is_null()
            {
                self.bytecode
                    .add_debug_remark(format_args!("expression only compiled for side effects"));
            }

            let mut rsi = self.reg_scope_compiler();
            self.compile_expr_auto(node, &mut rsi)?;
        }

        Ok(())
    }
}
