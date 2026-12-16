use crate::functions::is_stat_last::is_stat_last;
use crate::records::ast_stat_block::AstStatBlock;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::ScratchStat;

impl Parser<'_, '_> {
    pub fn parse_block_no_scope(
        &mut self,
    ) -> Result<*mut AstStatBlock, crate::records::parser::ParseAbort> {
        let mut guard = self.scratch_guard::<ScratchStat>();
        let body = guard.mark();
        let p = guard.parser();

        let prev_position = p.lexer.previous_location().end;

        while !p.block_follow(p.lexer.current()) {
            let old_recursion_count = p.recursion_counter;

            p.increment_recursion_counter("block")?;

            let stat = p.parse_stat()?;

            p.recursion_counter = old_recursion_count;

            if p.lexer.current().r#type == crate::records::lexeme::Type::Semicolon {
                p.next_lexeme();
                let end = p.lexer.previous_location().end;
                unsafe {
                    (*stat).has_semicolon = true;
                }
                unsafe {
                    (*stat).base.location.end = end;
                }
            }

            p.scratch_push(body, stat);

            if is_stat_last(stat) {
                break;
            }
        }

        let location = Location::new(prev_position, p.lexer.current().location.begin);
        let body_array = p.copy_scratch(body);
        let node = p.alloc(AstStatBlock::new(location, body_array, true));

        // C++ parseBlockNoScope creates NO CstNode for a block (there is no
        // CstStatBlock in the Luau parser at all). The port invented one, which gave
        // the module/root block a spurious CST entry (do/while/etc. blocks get their
        // own CstStatDo/... from their statement parser). Removed.

        Ok(node)
    }
}
