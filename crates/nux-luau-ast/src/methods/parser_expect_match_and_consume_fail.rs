use crate::records::lexeme::Lexeme;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::records::position::Position;
use nux_luau_common::macros::luau_noinline::LUAU_NOINLINE;

impl Parser<'_, '_> {
    LUAU_NOINLINE! {
        pub fn expect_match_and_consume_fail(
            &mut self,
            type_: Type,
            begin: &MatchLexeme,
            extra: Option<&str>,
        ) -> Result<(), crate::records::parser::ParseAbort> {
            let type_string = Lexeme::new(Location::new(Position::new(0, 0), Position::new(0, 0)), type_).to_string(&[], self.lexer.names());
            let match_string = Lexeme::new(Location::new(Position::new(0, 0), Position::new(0, 0)), begin.type_).to_string(&[], self.lexer.names());

            let source = self.lexer.source();
            let current_lexeme = *self.lexer.current();
            let current_str = current_lexeme.to_string(source, self.lexer.names());
            let extra_str = extra.unwrap_or("");

            if current_lexeme.location.begin.line == begin.position.line {
                self.report(
                    current_lexeme.location,
                    format_args!(
                        "Expected {} (to close {} at column {}), got {}{}",
                        type_string,
                        match_string,
                        begin.position.column.saturating_add(1),
                        current_str,
                        extra_str
                    ),
                )?;
            } else {
                self.report(
                    current_lexeme.location,
                    format_args!(
                        "Expected {} (to close {} at line {}), got {}{}",
                        type_string,
                        match_string,
                        begin.position.line.saturating_add(1),
                        current_str,
                        extra_str
                    ),
                )?;
            }
        Ok(())
        }
    }
}
