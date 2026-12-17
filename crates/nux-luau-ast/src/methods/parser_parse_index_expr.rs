use crate::arena::ExprId;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::records::position::Position;

impl Parser<'_, '_> {
    pub(crate) fn parse_index_expr(
        &mut self,
        start: Position,
        expr: ExprId,
    ) -> Result<ExprId, crate::records::parser::ParseAbort> {
        let match_bracket = MatchLexeme::new(self.lexer.current());
        self.next_lexeme();

        let index = self.parse_expr_i32(0)?;

        let close_bracket_position = self.lexer.current().location.begin;
        let end = self.lexer.current().location.end;

        let closing_bracket_found = self.expect_match_and_consume(']', &match_bracket, true)?;

        let expr = self
            .arena
            .alloc_expr_index_expr(Location::new(start, end), expr, index);

        if self.options.store_cst_data {
            self.record_cst_expr_index_expr(
                expr,
                match_bracket.position,
                if closing_bracket_found {
                    close_bracket_position
                } else {
                    Position::missing()
                },
            );
        }

        Ok(expr)
    }
}
