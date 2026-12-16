use crate::records::ast_expr_binary::AstExprBinaryOp;
use crate::records::binary_op_priority::BinaryOpPriority;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub(crate) fn check_binary_confusables(
        &mut self,
        binary_priority: &[BinaryOpPriority],
        limit: u32,
    ) -> Result<Option<AstExprBinaryOp>, crate::records::parser::ParseAbort> {
        let curr = *self.lexer.current();

        // early-out: need to check if this is a possible confusable quickly
        if curr.r#type != Type('&' as i32)
            && curr.r#type != Type('|' as i32)
            && curr.r#type != Type('!' as i32)
        {
            return Ok(None);
        }

        // slow path: possible confusable
        let start = curr.location;
        let next = self.lexer.lookahead();

        if curr.r#type == Type('&' as i32)
            && next.r#type == Type('&' as i32)
            && curr.location.end == next.location.begin
            && binary_priority
                .get(AstExprBinaryOp::And as usize)
                .map_or(0, |p| p.left) as u32
                > limit
        {
            self.next_lexeme();
            self.report(
                Location {
                    begin: start.begin,
                    end: next.location.end,
                },
                format_args!("Unexpected '&&'; did you mean 'and'?"),
            )?;
            return Ok(Some(AstExprBinaryOp::And));
        } else if curr.r#type == Type('|' as i32)
            && next.r#type == Type('|' as i32)
            && curr.location.end == next.location.begin
            && binary_priority
                .get(AstExprBinaryOp::Or as usize)
                .map_or(0, |p| p.left) as u32
                > limit
        {
            self.next_lexeme();
            self.report(
                Location {
                    begin: start.begin,
                    end: next.location.end,
                },
                format_args!("Unexpected '||'; did you mean 'or'?"),
            )?;
            return Ok(Some(AstExprBinaryOp::Or));
        } else if curr.r#type == Type('!' as i32)
            && next.r#type == Type('=' as i32)
            && curr.location.end == next.location.begin
            && binary_priority
                .get(AstExprBinaryOp::CompareNe as usize)
                .map_or(0, |p| p.left) as u32
                > limit
        {
            self.next_lexeme();
            self.report(
                Location {
                    begin: start.begin,
                    end: next.location.end,
                },
                format_args!("Unexpected '!='; did you mean '~='?"),
            )?;
            return Ok(Some(AstExprBinaryOp::CompareNe));
        }

        Ok(None)
    }
}

pub fn parser_check_binary_confusables(
    this: &mut Parser<'_, '_>,
    binary_priority: &[BinaryOpPriority],
    limit: u32,
) -> Result<Option<AstExprBinaryOp>, crate::records::parser::ParseAbort> {
    this.check_binary_confusables(binary_priority, limit)
}
