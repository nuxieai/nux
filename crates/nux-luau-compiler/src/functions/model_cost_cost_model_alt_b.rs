use nux_luau_ast::arena::{AstArena, BlockId, ExprId, LocalId};
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::functions::model_cost_cost_model::model_cost_ast_node_ast_local_usize_dense_hash_map_ast_expr_call_i32_dense_hash_map_ast_expr_constant;
use crate::records::constant::Constant;

pub fn model_cost_ast_node_ast_local_usize(
    arena: &AstArena,
    root: BlockId,
    vars: &[LocalId],
) -> u64 {
    let builtins = DenseHashMap::new(ExprId::NONE);
    let constants = DenseHashMap::new(ExprId::NONE);

    model_cost_ast_node_ast_local_usize_dense_hash_map_ast_expr_call_i32_dense_hash_map_ast_expr_constant(
        arena, root, vars, &builtins, &constants,
    )
}
