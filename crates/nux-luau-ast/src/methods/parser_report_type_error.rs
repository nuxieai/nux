use crate::arena::{AstSlice, TypeId};
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn report_type_error(
        &mut self,
        location: Location,
        types: AstSlice<TypeId>,
        args: core::fmt::Arguments<'_>,
    ) -> Result<TypeId, crate::records::parser::ParseAbort> {
        self.report(location, args)?;

        let message_index = (self.parse_errors.len() as u32).saturating_sub(1);

        Ok(self
            .arena
            .alloc_type_error(location, types, false, message_index))
    }
}
