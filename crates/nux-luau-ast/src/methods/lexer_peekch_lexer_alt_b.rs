//! `char Lexer::peekch(unsigned int lookahead) const` — Ast/src/Lexer.cpp:442.

use crate::records::lexer::Lexer;

impl Lexer<'_, '_> {
    #[inline(always)]
    pub(crate) fn peekch_ahead(&self, lookahead: u32) -> char {
        let idx = (self.offset as usize).saturating_add(lookahead as usize);
        self.buffer.get(idx).map_or('\0', |&b| b as char)
    }
}
