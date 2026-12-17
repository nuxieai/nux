use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn set_debug_line_expr(&mut self, expr: ExprId) {
        if self.options.debug_level >= 1 {
            let line = self.arena.expr_location(expr).begin.line.saturating_add(1);
            self.bytecode.set_debug_line(line as i32);
        }
    }
}
