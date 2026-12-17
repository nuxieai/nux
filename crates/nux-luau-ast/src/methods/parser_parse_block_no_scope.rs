use crate::arena::BlockId;
use crate::functions::is_stat_last::is_stat_last;
use crate::records::ast_stat::AstStatKind;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::ScratchStat;

impl Parser<'_, '_> {
    pub fn parse_block_no_scope(&mut self) -> Result<BlockId, crate::records::parser::ParseAbort> {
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
                let mut block_to_sync = None;
                if let Some(stat_node) = p.arena.stat_mut(stat) {
                    stat_node.has_semicolon = true;
                    stat_node.location.end = end;
                    if let AstStatKind::Block(block_id) = stat_node.kind {
                        block_to_sync = Some(block_id);
                    }
                }
                if let Some(block_id) = block_to_sync {
                    if let Some(block) = p.arena.block_mut(block_id) {
                        block.has_semicolon = true;
                        block.location.end = end;
                    }
                }
            }

            p.scratch_push(body, stat);

            if is_stat_last(&p.arena, stat) {
                break;
            }
        }

        let location = Location::new(prev_position, p.lexer.current().location.begin);
        let body_slice = p.copy_scratch_stats(body);
        let node = p.arena.alloc_block(location, body_slice, true);

        // C++ parseBlockNoScope creates NO CstNode for a block (there is no
        // CstStatBlock in the Luau parser at all). The port invented one, which gave
        // the module/root block a spurious CST entry (do/while/etc. blocks get their
        // own CstStatDo/... from their statement parser). Removed.

        Ok(node)
    }
}
