use crate::arena::StatId;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::records::position::Position;

impl Parser<'_, '_> {
    pub fn parse_do(&mut self) -> Result<StatId, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;

        let match_do = *self.lexer.current();
        self.next_lexeme(); // do

        let stats_start = self.lexer.current().location.begin;

        let body = self.parse_block()?;

        if let Some(block) = self.arena.block_mut(body) {
            block.location.begin = start.begin;
        }

        let end_location = self.lexer.current().location;
        let has_end = self.expect_match_end_and_consume(
            crate::records::lexeme::Type::ReservedEnd,
            &MatchLexeme::new(&match_do),
        )?;
        if let Some(block) = self.arena.block_mut(body) {
            block.has_end = has_end;
            if has_end {
                block.location.end = end_location.end;
            }
        }

        if self.options.store_cst_data {
            let end_position = if has_end {
                end_location.begin
            } else {
                Position::missing()
            };
            self.record_cst_stat_do(body, stats_start, end_position);
        }

        let location = self.arena.block_location(body);
        Ok(self.arena.alloc_stat_block(location, body))
    }
}
