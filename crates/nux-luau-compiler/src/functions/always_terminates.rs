use nux_luau_ast::arena::{AstArena, BlockId, StatId};
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_stat::AstStatKind;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::functions::is_constant_false::is_constant_false;
use crate::functions::is_constant_true::is_constant_true;
use crate::records::constant::Constant;

pub fn always_terminates_block(
    arena: &AstArena,
    constants: &DenseHashMap<*mut AstExpr, Constant>,
    block_id: BlockId,
) -> bool {
    let Some(block) = arena.block(block_id) else {
        return false;
    };
    for &item in arena.stats(block.body) {
        if always_terminates(arena, constants, item) {
            return true;
        }
    }
    false
}

pub fn always_terminates(
    arena: &AstArena,
    constants: &DenseHashMap<*mut AstExpr, Constant>,
    stat_id: StatId,
) -> bool {
    let Some(node) = arena.stat(stat_id) else {
        return false;
    };

    match node.kind {
        AstStatKind::Block(block_id) => always_terminates_block(arena, constants, block_id),
        AstStatKind::Return(_) | AstStatKind::Break(_) | AstStatKind::Continue(_) => true,
        AstStatKind::If(if_id) => {
            let Some(stat_if) = arena.stat_if(if_id) else {
                return false;
            };
            let condition = stat_if.condition;
            let thenbody = stat_if.thenbody;
            let elsebody = stat_if.elsebody;

            if is_constant_true(constants, condition) {
                return always_terminates_block(arena, constants, thenbody);
            }

            if is_constant_false(constants, condition) && elsebody.is_some() {
                return always_terminates(arena, constants, elsebody);
            }

            elsebody.is_some()
                && always_terminates_block(arena, constants, thenbody)
                && always_terminates(arena, constants, elsebody)
        }
        _ => false,
    }
}
