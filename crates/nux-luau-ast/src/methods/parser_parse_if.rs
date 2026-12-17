//! Node: `cxx:Method:Luau.Ast:Ast/src/Parser.cpp:559:parseIf`
//!
//! Faithful port of `Parser::parseIf` — `if exp then block {elseif/else} end`.
//! Chained `elseif` recurses through `parse_if` (guarded by the recursion
//! counter); a trailing `else` is parsed as a block whose begin is snapped to
//! the `else` keyword. `hasEnd` is propagated onto whichever block terminates
//! the chain so the pretty-printer / CST consumers see the real end span.

use crate::arena::{BlockId, StatId};
use crate::records::ast_stat::AstStatKind;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_if_tail(
        &mut self,
        start: Location,
        cond: *mut crate::records::ast_expr::AstExpr,
        match_then: MatchLexeme,
        then_location: Option<Location>,
        thenbody: BlockId,
    ) -> Result<StatId, crate::records::parser::ParseAbort> {
        let mut elsebody = StatId::NONE;
        let end;
        let mut else_location: Option<Location> = None;

        if self.lexer.current().r#type == Type::ReservedElseif {
            if let Some(block) = self.arena.block_mut(thenbody) {
                block.has_end = true;
            }
            let old_recursion_count = self.recursion_counter;
            self.increment_recursion_counter("elseif")?;
            else_location = Some(self.lexer.current().location);
            elsebody = self.parse_if()?;
            end = self.arena.stat_location(elsebody);
            self.recursion_counter = old_recursion_count;
        } else {
            let mut match_then_else = match_then;

            if self.lexer.current().r#type == Type::ReservedElse {
                if let Some(block) = self.arena.block_mut(thenbody) {
                    block.has_end = true;
                }
                let else_loc = self.lexer.current().location;
                else_location = Some(else_loc);
                match_then_else = MatchLexeme::new(self.lexer.current());
                self.next_lexeme();

                let else_block = self.parse_block()?;
                if let Some(block) = self.arena.block_mut(else_block) {
                    block.location.begin = else_loc.end;
                }
                let else_block_loc = self.arena.block_location(else_block);
                elsebody = self.arena.alloc_stat_block(else_block_loc, else_block);
            }

            end = self.lexer.current().location;

            let has_end = self.expect_match_end_and_consume(Type::ReservedEnd, &match_then_else)?;

            if elsebody.is_some() {
                if let Some(AstStatKind::Block(else_block)) =
                    self.arena.stat(elsebody).map(|node| node.kind)
                {
                    if let Some(block) = self.arena.block_mut(else_block) {
                        block.has_end = has_end;
                    }
                }
            } else if let Some(block) = self.arena.block_mut(thenbody) {
                block.has_end = has_end;
            }
        }

        Ok(self.arena.alloc_stat_if(
            Location::new(start.begin, end.end),
            cond,
            thenbody,
            elsebody,
            then_location,
            else_location,
        ))
    }

    pub fn parse_if(&mut self) -> Result<StatId, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;

        self.next_lexeme(); // if / elseif

        let cond = self.parse_expr_i32(0)?;

        let then_loc = self.lexer.current().location;
        let match_then = MatchLexeme::new(self.lexer.current());
        let then_location = if self.expect_and_consume_type(Type::ReservedThen, "if statement")? {
            Some(then_loc)
        } else {
            None
        };

        let thenbody = self.parse_block()?;

        self.parse_if_tail(start, cond, match_then, then_location, thenbody)
    }
}
