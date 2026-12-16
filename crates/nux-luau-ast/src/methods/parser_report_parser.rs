//! `Parser::report` (`Ast/src/Parser.cpp:5194`).

use crate::records::location::Location;
use crate::records::parse_error::ParseError;
use crate::records::parser::{ParseAbort, Parser};

impl Parser<'_, '_> {
    #[allow(non_snake_case)]
    pub(crate) fn report(
        &mut self,
        location: Location,
        message: core::fmt::Arguments<'_>,
    ) -> Result<(), ParseAbort> {
        // To reduce the number of errors reported for incomplete statements, skip
        // multiple errors at the same location (e.g. `local a = (((b + `).
        if let Some(last) = self.parse_errors.last() {
            if location == *last.get_location() {
                return Ok(());
            }
        }

        let message = alloc::fmt::format(message);

        let limit = nux_luau_common::FInt::LuauParseErrorLimit.get();

        // When limited to a single error, behave as if error recovery is disabled.
        if limit == 1 {
            return Err(self.abort_parse(location, message));
        }

        self.parse_errors.push(ParseError::new(location, message));

        if limit >= 0 && self.parse_errors.len() >= limit as usize && !self.options.no_error_limit {
            return Err(self.abort_parse(
                location,
                alloc::fmt::format(format_args!("Reached error limit ({})", limit)),
            ));
        }

        Ok(())
    }
}
