//! Node: `cxx:Method:Luau.Ast:Ast/src/Parser.cpp:620:parseWhile`
//!
//! Faithful port of `Parser::parseWhile` — `while exp do block end`. Tracks
//! loop depth on the current function frame around the body parse and records
//! the `do` keyword location for CST-free reconstruction.

use crate::arena::StatId;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_while(&mut self) -> Result<StatId, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;

        self.next_lexeme(); // while

        let cond = self.parse_expr_i32(0)?;

        let match_do = *self.lexer.current();
        let has_do = self.expect_and_consume_type(Type::ReservedDo, "while loop")?;

        self.inc_loop_depth();

        let body = self.parse_block()?;

        self.dec_loop_depth();

        let end = self.lexer.current().location;

        let has_end =
            self.expect_match_end_and_consume(Type::ReservedEnd, &MatchLexeme::new(&match_do))?;
        if let Some(block) = self.arena.block_mut(body) {
            block.has_end = has_end;
        }

        Ok(self.arena.alloc_stat_while(
            Location::new(start.begin, end.end),
            cond,
            body,
            has_do,
            match_do.location,
        ))
    }
}
