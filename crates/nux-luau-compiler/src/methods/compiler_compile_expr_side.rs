use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprKind;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_side(
        &mut self,
        node: ExprId,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let Some(kind) = self.arena.expr(node).map(|n| n.kind) else {
            return Ok(());
        };
        if matches!(
            kind,
            AstExprKind::Local(_)
                | AstExprKind::Global(_)
                | AstExprKind::Varargs(_)
                | AstExprKind::Function(_)
        ) || self.is_constant(node)
        {
            return Ok(());
        }

        if !matches!(kind, AstExprKind::Call(_)) {
            self.bytecode
                .add_debug_remark(format_args!("expression only compiled for side effects"));
        }

        let saved_reg_top = self.reg_top;
        self.compile_expr_auto(node)?;
        self.reg_top = saved_reg_top;

        Ok(())
    }
}
