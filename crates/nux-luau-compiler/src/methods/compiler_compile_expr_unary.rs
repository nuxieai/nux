use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_expr_unary::{AstExprUnary, AstExprUnaryOp};
use nux_luau_ast::records::location::Location;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_unary(
        &mut self,
        location: Location,
        expr_ref: &AstExprUnary,
        target: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let saved_reg_top = self.reg_top;

        if nux_luau_common::FFlag::LuauIntegerType2.get() && expr_ref.op == AstExprUnaryOp::Minus {
            if let Some(AstExprKind::ConstantInteger(cint)) =
                self.arena.expr(expr_ref.expr).map(|n| n.kind)
            {
                // Two's-complement negation `~v + 1 == -v`. The `+ 1` MUST
                // wrap (C semantics): for v == 0 it wraps `u64::MAX -> 0`, and
                // for v == i64::MIN it wraps back to i64::MIN — both correct.
                // A checked `+` panics on those under the fuzz build's
                // overflow-checks (found by the compile fuzzer on `-<int 0>`).
                let cid = self
                    .bytecode
                    .add_constant_integer((!(cint.value as u64)).wrapping_add(1) as i64);
                if cid < 0 {
                    return Err(self.abort_compile(
                        location,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                self.emit_load_k(target, cid);
                self.reg_top = saved_reg_top;
                return Ok(());
            }
        }

        let re = self.compile_expr_auto(expr_ref.expr)?;
        self.bytecode
            .emit_abc(self.get_unary_op(expr_ref.op), target, re, 0);
        self.reg_top = saved_reg_top;

        Ok(())
    }
}
