use crate::arena::{AstSlice, StatId};
use crate::records::ast_array::AstArray;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parser_parse_break(&mut self) -> Result<StatId, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;

        self.next_lexeme(); // break

        if self.current_loop_depth() == 0 {
            return self.report_stat_error(
                start,
                AstArray::default(),
                AstSlice::EMPTY,
                format_args!("break statement must be inside a loop"),
            );
        }

        Ok(self.arena.alloc_stat_break(start))
    }
}
