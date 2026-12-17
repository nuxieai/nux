use crate::arena::{AstSlice, StatId};
use crate::records::ast_array::AstArray;
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    #[allow(non_snake_case)]
    pub fn parser_parse_continue(
        &mut self,
        start: &Location,
    ) -> Result<StatId, crate::records::parser::ParseAbort> {
        if self.current_loop_depth() == 0 {
            return self.report_stat_error(
                *start,
                AstArray::default(),
                AstSlice::EMPTY,
                format_args!("continue statement must be inside a loop"),
            );
        }

        // note: the token is already parsed for us!
        Ok(self.arena.alloc_stat_continue(*start))
    }
}
