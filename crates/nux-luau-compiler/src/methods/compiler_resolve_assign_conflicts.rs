use crate::enums::kind::Kind;
use crate::records::assignment::Assignment;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_array::AstArray;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_stat::AstStat;
use nux_luau_ast::visit::ast_expr_visit;

#[inline]
fn set_reg_bit(bits: &mut [u64; 4], reg: u8) {
    let idx = usize::from(reg >> 6);
    if let Some(word) = bits.get_mut(idx) {
        *word |= 1u64 << (reg & 63);
    }
}

#[inline]
fn has_reg_bit(bits: &[u64; 4], reg: u8) -> bool {
    let idx = usize::from(reg >> 6);
    bits.get(idx)
        .is_some_and(|&word| (word & (1u64 << (reg & 63))) != 0)
}

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn resolve_assign_conflicts(
        &mut self,
        stat: *mut AstStat,
        vars: &mut [Assignment],
        values: &AstArray<*mut AstExpr>,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let arena = self.arena;
        let values_slice = values.as_slice();
        let mut visitor = self.visitor_visitor();

        for (i, var) in vars.iter().enumerate() {
            let li = &var.lvalue;
            if li.kind == Kind::Kind_Local {
                if let Some(&val) = values_slice.get(i) {
                    unsafe {
                        ast_expr_visit(arena, val, &mut visitor);
                    }
                }
                set_reg_bit(&mut visitor.assigned, li.reg);
            }
        }

        for (i, var) in vars.iter().enumerate() {
            if var.lvalue.kind != Kind::Kind_Local {
                if let Some(&val) = values_slice.get(i) {
                    unsafe {
                        ast_expr_visit(arena, val, &mut visitor);
                    }
                }
            }
        }

        for &val in values_slice.get(vars.len()..).unwrap_or(&[]) {
            unsafe {
                ast_expr_visit(arena, val, &mut visitor);
            }
        }

        for var in vars.iter() {
            let li = &var.lvalue;
            if matches!(
                li.kind,
                Kind::Kind_IndexName | Kind::Kind_IndexNumber | Kind::Kind_IndexExpr
            ) && has_reg_bit(&visitor.assigned, li.reg)
            {
                set_reg_bit(&mut visitor.conflict, li.reg);
            }
            if li.kind == Kind::Kind_IndexExpr && has_reg_bit(&visitor.assigned, li.index) {
                set_reg_bit(&mut visitor.conflict, li.index);
            }
        }

        let conflict = visitor.conflict;
        for var in vars.iter_mut() {
            let li = &var.lvalue;
            if li.kind == Kind::Kind_Local && has_reg_bit(&conflict, li.reg) {
                var.conflict_reg =
                    self.alloc_reg(stat as *mut nux_luau_ast::records::ast_node::AstNode, 1)?;
            }
        }

        Ok(())
    }
}
