use crate::records::lexeme::Type;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn expect_and_consume_char(
        &mut self,
        value: char,
        context: &str,
    ) -> Result<bool, crate::records::parser::ParseAbort> {
        let type_ = Type(value as i32);
        self.expect_and_consume_type(type_, context)
    }
}
