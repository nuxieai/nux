use crate::records::lexeme::Type;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn expect_and_consume_type(
        &mut self,
        type_: Type,
        context: &str,
    ) -> Result<bool, crate::records::parser::ParseAbort> {
        Ok(if self.lexer.current().r#type != type_ {
            self.expect_and_consume_fail_with_lookahead(type_, context)?;

            false
        } else {
            self.next_lexeme();

            true
        })
    }
}
