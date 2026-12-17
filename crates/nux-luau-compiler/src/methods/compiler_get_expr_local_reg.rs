use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprKind;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_expr_local_reg(&self, node: ExprId) -> i32 {
        if let Some(expr) = self.get_expr_local(node) {
            return match self.locals.find(&expr.local) {
                Some(l) if l.allocated => l.reg as i32,
                _ => -1,
            };
        }

        if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
            if let Some(AstExprKind::Global(global)) = self.arena.expr(node).map(|n| n.kind) {
                if let Some(local) = self.class_locals.find(&global.name).copied() {
                    return self.get_local_reg(local);
                }
            }
        }

        -1
    }
}
