use crate::arena::{AstSlice, TypeId};
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn report_missing_type_error(
        &mut self,
        parse_error_location: Location,
        ast_error_location: Location,
        format: core::fmt::Arguments<'_>,
    ) -> Result<TypeId, crate::records::parser::ParseAbort> {
        self.report(parse_error_location, format)?;

        let message_index = (self.parse_errors.len() as u32).saturating_sub(1);

        Ok(self
            .arena
            .alloc_type_error(ast_error_location, AstSlice::EMPTY, true, message_index))
    }
}
