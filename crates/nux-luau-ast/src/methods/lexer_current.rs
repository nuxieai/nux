use crate::records::lexeme::Lexeme;
use crate::records::lexer::Lexer;

impl Lexer<'_, '_> {
    pub fn current(&self) -> &Lexeme {
        &self.lexeme
    }
}
