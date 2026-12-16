use crate::records::ast_name::AstName;
use crate::records::lexeme::Type;
use crate::records::name::Name;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_name_opt(
        &mut self,
        context: &str,
    ) -> Result<Option<Name>, crate::records::parser::ParseAbort> {
        if self.lexer.current().r#type != Type::Name {
            self.report_name_error(context)?;

            return Ok(None);
        }

        let current = self.lexer.current();
        let result = Name {
            name: AstName {
                value: current.data.as_name(),
            },
            location: current.location,
        };

        self.next_lexeme();

        Ok(Some(result))
    }
}
