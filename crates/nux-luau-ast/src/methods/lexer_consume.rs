use crate::functions::is_newline::is_newline;
use crate::records::lexer::Lexer;
use nux_luau_common::LUAU_ASSERT;

impl Lexer<'_, '_> {
    #[inline(always)]
    pub(crate) fn consume(&mut self) {
        // consume() assumes current character is known to not be a newline; use consume_any if this is not guaranteed
        LUAU_ASSERT!(!is_newline(self.peekch()));

        self.offset = self.offset.saturating_add(1);
    }
}

#[allow(non_snake_case)]
pub fn lexer_consume(lexer: &mut Lexer<'_, '_>) {
    lexer.consume();
}
