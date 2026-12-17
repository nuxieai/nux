use crate::arena::{AstSlice, ExprId};
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ExprScratch, PositionScratch, ScratchExpr};

impl Parser<'_, '_> {
    pub(crate) fn parse_call_list(
        &mut self,
        comma_positions: Option<PositionScratch>,
        close_paren_position: Option<&mut Position>,
    ) -> Result<(AstSlice<ExprId>, Location, Location), crate::records::parser::ParseAbort> {
        let current_type = self.lexer.current().r#type;
        nux_luau_common::LUAU_ASSERT!(
            current_type == crate::records::lexeme::Type('(' as i32)
                || current_type == crate::records::lexeme::Type('{' as i32)
                || current_type == crate::records::lexeme::Type::RawString
                || current_type == crate::records::lexeme::Type::QuotedString
        );

        Ok(
            if current_type == crate::records::lexeme::Type('(' as i32) {
                let arg_start = self.lexer.current().location.end;

                let match_paren =
                    crate::records::match_lexeme::MatchLexeme::new(self.lexer.current());
                self.next_lexeme();

                let mut guard = self.scratch_guard::<ScratchExpr>();
                let args = guard.mark();
                let p = guard.parser();

                if p.lexer.current().r#type != crate::records::lexeme::Type(')' as i32) {
                    p.parse_expr_list(ExprScratch::Primary, comma_positions)?;
                }

                let end = p.lexer.current().location;
                let arg_end = end.end;

                let close_paren_found = p.expect_match_and_consume(')', &match_paren, false)?;
                if let (Some(pos), true) = (close_paren_position, close_paren_found) {
                    *pos = end.begin;
                }

                let args_array = p.copy_scratch_exprs(args);
                (
                    args_array,
                    Location::new(arg_start, arg_end),
                    Location::new(match_paren.position, p.lexer.previous_location().begin),
                )
            } else if current_type == crate::records::lexeme::Type('{' as i32) {
                let arg_start = self.lexer.current().location.end;
                let expr = self.parse_table_constructor()?;
                let arg_end = self.lexer.previous_location().end;

                let expr_array = self.arena.alloc_expr_slice(&[expr]);
                let expr_loc = self.arena.expr_location(expr);
                (expr_array, Location::new(arg_start, arg_end), expr_loc)
            } else {
                let arg_location = self.lexer.current().location;
                let expr = self.parse_string()?;
                let expr_array = self.arena.alloc_expr_slice(&[expr]);
                let expr_loc = self.arena.expr_location(expr);
                (expr_array, arg_location, expr_loc)
            },
        )
    }
}
