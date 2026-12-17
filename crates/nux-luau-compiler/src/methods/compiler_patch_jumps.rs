use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::location::Location;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn patch_jumps_loc(
        &mut self,
        location: Location,
        labels: &[usize],
        target: usize,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        for l in labels.iter().copied() {
            self.patch_jump_loc(location, l, target)?;
        }

        Ok(())
    }

    pub fn patch_jumps_expr(
        &mut self,
        expr: ExprId,
        labels: &[usize],
        target: usize,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let location = self.arena.expr_location(expr);
        self.patch_jumps_loc(location, labels, target)
    }
}
