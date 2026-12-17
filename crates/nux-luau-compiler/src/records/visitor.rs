use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprNode;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;

#[derive(Debug, Clone)]
pub struct Visitor<'b, 'a, 'enc> {
    pub(crate) self_: &'b Compiler<'a, 'enc>,
    pub(crate) conflict: [u64; 4],
    pub(crate) assigned: [u64; 4],
}

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn visitor_visitor(&self) -> Visitor<'_, 'a, 'enc> {
        Visitor {
            self_: self,
            conflict: [0; 4],
            assigned: [0; 4],
        }
    }
}

impl Visitor<'_, '_, '_> {
    pub fn visit_ast_expr_local(&mut self, node: &AstExprLocal) -> bool {
        let reg = self.self_.get_local_reg(node.local);
        if reg >= 0 {
            let idx = (reg as usize) >> 6;
            let bit = 1u64 << ((reg as u32) & 63);
            if self.assigned.get(idx).is_some_and(|&w| (w & bit) != 0) {
                if let Some(slot) = self.conflict.get_mut(idx) {
                    *slot |= bit;
                }
            }
        }
        true
    }
}

impl nux_luau_ast::records::ast_visitor::AstVisitor for Visitor<'_, '_, '_> {
    fn visit_expr_local(&mut self, _id: ExprId, _node: &AstExprNode, expr: &AstExprLocal) -> bool {
        self.visit_ast_expr_local(expr)
    }
}
