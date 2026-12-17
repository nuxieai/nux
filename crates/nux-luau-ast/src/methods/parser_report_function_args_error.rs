use crate::arena::ExprId;
use crate::records::location::Location;
use crate::records::parser::Parser;
use nux_luau_common::macros::luau_noinline::LUAU_NOINLINE;

impl Parser<'_, '_> {
    LUAU_NOINLINE! {
        pub fn report_function_args_error(&mut self, func: ExprId, self_flag: bool) -> Result<ExprId, crate::records::parser::ParseAbort> {
            let current_lexeme = self.lexer.current();
            let func_loc = self.arena.expr_location(func);

            Ok(if self_flag && current_lexeme.location.begin.line != func_loc.end.line {
                let expressions = self.arena.alloc_expr_slice(&[func]);
                self.report_expr_error(
                    func_loc,
                    expressions,
                    format_args!("Expected function call arguments after '('"),
                )?
            } else {
                // Read everything off `current_lexeme` (which borrows self.lexer)
                // BEFORE the `&mut self` calls below, or the borrow conflicts.
                let loc = Location::new(func_loc.begin, current_lexeme.location.begin);
                let lexeme_str = current_lexeme.to_string(self.lexer.source(), self.lexer.names());
                let expressions = self.arena.alloc_expr_slice(&[func]);
                self.report_expr_error(
                    loc,
                    expressions,
                    format_args!(
                        "Expected '(', '{{' or <string> when parsing function call, got {}",
                        lexeme_str
                    ),
                )?
            })
        }
    }
}
