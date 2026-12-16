use crate::records::allocator::Allocator;
use crate::records::ast_node::AstNode;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_block::AstStatBlock;
use crate::records::lexeme::Lexeme;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::records::position::Position;

impl Parser<'_, '_> {
    pub fn parse_do(&mut self) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;

        let match_do = *self.lexer.current();
        self.next_lexeme(); // do

        let stats_start = self.lexer.current().location.begin;

        let body = self.parse_block()?;

        unsafe {
            (*body).base.base.location.begin = start.begin;
        }

        let end_location = self.lexer.current().location;
        let has_end = self.expect_match_end_and_consume(
            crate::records::lexeme::Type::ReservedEnd,
            &MatchLexeme::new(&match_do),
        )?;
        unsafe {
            (*body).has_end = has_end;
        }
        if has_end {
            unsafe {
                (*body).base.base.location.end = end_location.end;
            }
        }

        if self.options.store_cst_data {
            let end_position = if has_end {
                end_location.begin
            } else {
                Position::missing()
            };
            self.record_cst_stat_do(body as *mut AstNode, stats_start, end_position);
        }

        Ok(body as *mut AstStat)
    }
}
