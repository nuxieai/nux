use crate::records::ast_type::AstType;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_optional_type(
        &mut self,
    ) -> Result<*mut AstType, crate::records::parser::ParseAbort> {
        Ok(if self.lexer.current().r#type == Type(':' as i32) {
            self.next_lexeme();
            self.parse_type_bool(false)?
        } else {
            core::ptr::null_mut()
        })
    }
}
