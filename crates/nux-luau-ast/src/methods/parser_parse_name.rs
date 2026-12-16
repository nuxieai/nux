use crate::records::location::Location;
use crate::records::name::Name;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_name(
        &mut self,
        context: &str,
    ) -> Result<Name, crate::records::parser::ParseAbort> {
        if let Some(name) = self.parse_name_opt(context)? {
            return Ok(name);
        }

        let current = self.lexer.current();
        let mut location = current.location;
        location.end = location.begin;

        Ok(Name {
            name: self.name_error,
            location,
        })
    }
}
