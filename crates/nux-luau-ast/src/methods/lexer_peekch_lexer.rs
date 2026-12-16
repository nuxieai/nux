//! `char Lexer::peekch() const` — Ast/src/Lexer.cpp:436.

use crate::records::lexer::Lexer;

impl Lexer<'_, '_> {
    #[inline(always)]
    pub(crate) fn peekch(&self) -> char {
        self.buffer
            .get(self.offset as usize)
            .map_or('\0', |&b| b as char)
    }
}
