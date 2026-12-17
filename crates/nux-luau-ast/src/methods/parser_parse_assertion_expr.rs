use crate::arena::ExprId;
use crate::records::location::Location;
use crate::records::parser::{ParseAbort, Parser};
use crate::records::position::Position;

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_assertion_expr_tail(
        &mut self,
        start: Position,
        expr: ExprId,
    ) -> Result<ExprId, ParseAbort> {
        let op_position = self.lexer.current().location.begin;
        self.next_lexeme();
        let annotation = self.parse_type_bool(false)?;

        let ann_end = self.arena.type_location(annotation).end;
        let node =
            self.arena
                .alloc_expr_type_assertion(Location::new(start, ann_end), expr, annotation);

        if self.options.store_cst_data {
            self.record_cst_expr_type_assertion(node, op_position);
        }

        Ok(node)
    }

    pub fn parse_assertion_expr(&mut self) -> Result<ExprId, ParseAbort> {
        let start = self.lexer.current().location.begin;
        let expr = self.parse_simple_expr()?;

        if self.lexer.current().r#type == crate::records::lexeme::Type::DoubleColon {
            return self.parse_assertion_expr_tail(start, expr);
        }

        Ok(expr)
    }
}
