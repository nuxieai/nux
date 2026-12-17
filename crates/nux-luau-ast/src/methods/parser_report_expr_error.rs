use crate::arena::{AstSlice, ExprId};
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn report_expr_error(
        &mut self,
        location: Location,
        expressions: AstSlice<ExprId>,
        format: core::fmt::Arguments<'_>,
    ) -> Result<ExprId, crate::records::parser::ParseAbort> {
        self.report(location, format)?;

        let message_index = (self.parse_errors.len() as u32).saturating_sub(1);

        Ok(self
            .arena
            .alloc_expr_error(location, expressions, message_index))
    }
}
