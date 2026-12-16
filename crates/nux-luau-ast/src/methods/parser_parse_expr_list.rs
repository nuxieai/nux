use crate::records::lexeme::Type;
use crate::records::parser::Parser;
use crate::scratch::{ExprScratch, PositionScratch};

impl Parser<'_, '_> {
    pub(crate) fn parse_expr_list(
        &mut self,
        result: ExprScratch,
        comma_positions: Option<PositionScratch>,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        let expr = self.parse_expr_i32(0)?;
        self.push_expr_scratch(result, expr);

        while self.lexer.current().r#type == Type(',' as i32) {
            if let Some(slot) = comma_positions {
                let pos = self.lexer.current().location.begin;
                self.push_position_scratch(slot, pos);
            }

            self.next_lexeme();

            if self.lexer.current().r#type == Type(')' as i32) {
                self.report(
                    self.lexer.current().location,
                    format_args!("Expected expression after ',' but got ')' instead"),
                )?;
                break;
            }

            let expr = self.parse_expr_i32(0)?;
            self.push_expr_scratch(result, expr);
        }
        Ok(())
    }
}
