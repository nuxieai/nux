use crate::records::compiler::Compiler;
use nux_luau_ast::arena::{BlockId, StatId};
use nux_luau_ast::records::ast_stat::AstStatKind;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn is_block_break(&self, block_id: BlockId) -> bool {
        let Some(block) = self.arena.block(block_id) else {
            return false;
        };

        matches!(
            self.arena.stats(block.body),
            &[stat_id]
                if matches!(
                    self.arena.stat(stat_id).map(|node| node.kind),
                    Some(AstStatKind::Break(_))
                )
        )
    }

    pub fn is_stat_break(&self, stat_id: StatId) -> bool {
        match self.arena.stat(stat_id).map(|node| node.kind) {
            Some(AstStatKind::Block(block_id)) => self.is_block_break(block_id),
            Some(AstStatKind::Break(_)) => true,
            _ => false,
        }
    }
}
