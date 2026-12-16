use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_continue::AstStatContinue;
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    #[allow(non_snake_case)]
    pub fn parser_parse_continue(
        &mut self,
        start: &Location,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        if self.current_loop_depth() == 0 {
            return Ok(self.report_stat_error(
                *start,
                crate::records::ast_array::AstArray::default(),
                crate::records::ast_array::AstArray::default(),
                format_args!("continue statement must be inside a loop"),
            )? as *mut AstStat);
        }

        // note: the token is already parsed for us!
        let continue_stat = AstStatContinue::new(*start);
        Ok(self.alloc(continue_stat) as *mut AstStat)
    }
}
