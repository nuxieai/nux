use crate::records::ast_stat_block::AstStatBlock;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_chunk(&mut self) -> Result<*mut AstStatBlock, crate::records::parser::ParseAbort> {
        let result = self.parse_block()?;

        if self.lexer.current().r#type != Type::Eof {
            self.expect_and_consume_fail(Type::Eof, "")?;
        }

        Ok(result)
    }
}
