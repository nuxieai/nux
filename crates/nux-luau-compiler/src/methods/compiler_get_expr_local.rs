use crate::functions::unwrap_expr_of_type::unwrap_expr_local;
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_expr_local(&self, node: ExprId) -> Option<AstExprLocal> {
        unwrap_expr_local(self.arena, node).map(|(_, local)| local)
    }
}
