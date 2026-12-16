//! `const Location& Lexer::previous_location() const` — Ast/include/Luau/Lexer.h:171.

use crate::records::lexer::Lexer;
use crate::records::location::Location;

impl Lexer<'_, '_> {
    pub fn previous_location(&self) -> &Location {
        &self.prev_location
    }
}
