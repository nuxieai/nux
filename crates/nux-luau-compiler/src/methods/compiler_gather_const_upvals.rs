use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn gather_const_upvals(
        &mut self,
        func: *mut AstExprFunction,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let arena = self.arena;
        let body = unsafe { (*func).body };
        let mut visitor = self.const_upvalue_visitor_const_upvalue_visitor();
        nux_luau_ast::visit::ast_stat_block_visit(arena, body, &mut visitor);
        for local in visitor.upvals {
            self.get_upval(local)?;
        }

        Ok(())
    }
}
