use crate::arena::ExprId;
use crate::records::ast_expr::AstExprKind;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn is_expr_l_value(&self, expr: ExprId) -> bool {
        match self.arena.expr(expr).map(|node| node.kind) {
            Some(AstExprKind::Local(local_expr)) => self
                .arena
                .local(local_expr.local)
                .is_some_and(|local| !local.is_const),
            Some(AstExprKind::Global(_)) => {
                !nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
                    || self.get_matching_class(expr).is_none()
            }
            Some(AstExprKind::IndexExpr(_) | AstExprKind::IndexName(_)) => true,
            _ => false,
        }
    }
}
