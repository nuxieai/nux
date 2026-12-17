use crate::arena::ExprId;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;

impl Parser<'_, '_> {
    pub(crate) fn parse_if_else_expr(
        &mut self,
    ) -> Result<ExprId, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;

        self.next_lexeme();

        let condition = self.parse_expr_i32(0)?;

        let has_then =
            self.expect_and_consume_type(Type::ReservedThen, "if then else expression")?;
        let then_position = if has_then {
            self.lexer.previous_location().begin
        } else {
            Position::missing()
        };

        let true_expr = self.parse_expr_i32(0)?;

        let else_position = self.lexer.current().location.begin;
        let mut is_else_if = false;

        let (has_else, false_expr) = if self.lexer.current().r#type == Type::ReservedElseif {
            let old_recursion_count = self.recursion_counter;
            self.increment_recursion_counter("expression")?;
            let false_expr = self.parse_if_else_expr()?;
            self.recursion_counter = old_recursion_count;
            is_else_if = true;
            (true, false_expr)
        } else {
            let has_else =
                self.expect_and_consume_type(Type::ReservedElse, "if then else expression")?;
            let false_expr = self.parse_expr_i32(0)?;
            (has_else, false_expr)
        };

        let end = self.arena.expr_location(false_expr);

        let node = self.arena.alloc_expr_if_else(
            Location::new(start.begin, end.end),
            condition,
            has_then,
            true_expr,
            has_else,
            false_expr,
        );

        if self.options.store_cst_data {
            self.record_cst_expr_if_else(node, then_position, else_position, is_else_if);
        }

        Ok(node)
    }
}
