use crate::records::visitor::Visitor;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;

impl Visitor<'_, '_, '_> {
    pub fn visit_ast_expr_local(&mut self, node: *mut AstExprLocal) -> bool {
        let reg = self.self_.get_local_reg(unsafe { (*node).local });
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
