//! `char Lexer::peekch(unsigned int lookahead) const` — Ast/src/Lexer.cpp:442.

use crate::records::lexer::Lexer;

impl Lexer {
    #[inline(always)]
    pub(crate) fn peekch_ahead(&self, lookahead: u32) -> char {
        let idx = (self.offset as usize).saturating_add(lookahead as usize);
        if idx < self.buffer_size {
            unsafe { *self.buffer.add(idx) as u8 as char }
        } else {
            '\0'
        }
    }
}
