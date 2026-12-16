use crate::records::parser::Parser;
use nux_luau_common::macros::luau_noinline::LUAU_NOINLINE;

impl Parser<'_, '_> {
    LUAU_NOINLINE! {
        pub fn report_name_error(&mut self, context: &str) -> Result<(), crate::records::parser::ParseAbort> {
            let location = self.lexer.current().location;
            let current_lexeme_string = self
                .lexer
                .current()
                .to_string(self.lexer.source(), self.lexer.names());

            if !context.is_empty() {
                self.report(
                    location,
                    format_args!(
                        "Expected identifier when parsing {}, got {}",
                        context, current_lexeme_string
                    ),
                )?;
            } else {
                self.report(
                    location,
                    format_args!("Expected identifier, got {}", current_lexeme_string),
                )?;
            }
        Ok(())
        }
    }
}
