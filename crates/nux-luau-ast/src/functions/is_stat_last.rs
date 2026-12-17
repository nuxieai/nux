use crate::arena::{AstArena, StatId};
use crate::records::ast_stat::AstStatKind;

pub fn is_stat_last(arena: &AstArena, stat: StatId) -> bool {
    matches!(
        arena.stat(stat).map(|node| node.kind),
        Some(AstStatKind::Break(_) | AstStatKind::Continue(_) | AstStatKind::Return(_))
    )
}
