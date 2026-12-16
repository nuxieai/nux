use crate::records::parse_error::ParseError;
use crate::records::parse_errors::ParseErrors;
use nux_luau_common::LUAU_ASSERT;

impl ParseErrors {
    pub fn new(errors: Vec<ParseError>) -> Self {
        LUAU_ASSERT!(!errors.is_empty());

        let message = if errors.len() == 1 {
            errors
                .first()
                .map(|e| e.what().to_string())
                .unwrap_or_default()
        } else {
            alloc::format!("{} parse errors", errors.len())
        };

        Self { errors, message }
    }
}

#[allow(non_snake_case)]
pub fn parse_errors_parse_errors(errors: Vec<ParseError>) -> ParseErrors {
    ParseErrors::new(errors)
}
