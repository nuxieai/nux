use crate::records::ast_type::AstType;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_type_bool(
        &mut self,
        in_declaration_context: bool,
    ) -> Result<*mut AstType, crate::records::parser::ParseAbort> {
        let old_recursion_count = self.recursion_counter;

        let begin = self.lexer.current().location;

        let c = self.lexer.current().r#type;
        let type_ = if c != Type('|' as i32) && c != Type('&' as i32) {
            let result = self.parse_simple_type(false, in_declaration_context)?;
            self.recursion_counter = old_recursion_count;
            result.r#type
        } else {
            core::ptr::null_mut()
        };

        let next = self.lexer.current().r#type;
        if !type_.is_null()
            && next != Type::Pipe
            && next != Type::Question
            && next != Type::Ampersand
            && next != Type::Dot3
        {
            self.increment_recursion_counter("type annotation")?;
            self.recursion_counter = old_recursion_count;
            return Ok(type_);
        }

        let type_with_suffix = self.parse_type_suffix(type_, &begin)?;
        self.recursion_counter = old_recursion_count;

        Ok(type_with_suffix)
    }
}
