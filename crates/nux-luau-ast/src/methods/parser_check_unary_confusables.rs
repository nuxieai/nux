use crate::records::ast_expr_unary::AstExprUnaryOp;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn check_unary_confusables(
        &mut self,
    ) -> Result<Option<AstExprUnaryOp>, crate::records::parser::ParseAbort> {
        let curr = self.lexer.current();

        // early-out: need to check if this is a possible confusable quickly
        if curr.r#type != Type('!' as i32) {
            return Ok(None);
        }

        // slow path: possible confusable
        let start = curr.location;

        if curr.r#type == Type('!' as i32) {
            self.report_location_c_char_item(
                start,
                format_args!("Unexpected '!'; did you mean 'not'?"),
            )?;
            return Ok(Some(AstExprUnaryOp::Not));
        }

        Ok(None)
    }
}

pub fn parser_check_unary_confusables(
    this: &mut Parser<'_, '_>,
) -> Result<Option<AstExprUnaryOp>, crate::records::parser::ParseAbort> {
    this.check_unary_confusables()
}
