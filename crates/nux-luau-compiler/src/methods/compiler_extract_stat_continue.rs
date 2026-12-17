use nux_luau_ast::arena::{BlockId, StatId};
use nux_luau_ast::records::ast_stat::AstStatKind;

impl crate::records::compiler::Compiler<'_, '_> {
    pub fn extract_stat_continue(&self, block_id: BlockId) -> StatId {
        let Some(block) = self.arena.block(block_id) else {
            return StatId::NONE;
        };
        if let &[stat_id] = self.arena.stats(block.body) {
            if matches!(
                self.arena.stat(stat_id).map(|node| node.kind),
                Some(AstStatKind::Continue(_))
            ) {
                return stat_id;
            }
        }
        StatId::NONE
    }
}
