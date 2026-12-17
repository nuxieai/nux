use nux_luau_ast::arena::{AstArena, LocalId};
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::visit::ast_node_visit;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::records::constant::Constant;
use crate::records::cost_visitor::CostVisitor;

pub fn model_cost_ast_node_ast_local_usize_dense_hash_map_ast_expr_call_i32_dense_hash_map_ast_expr_constant(
    arena: &AstArena,
    root: *mut AstNode,
    vars: &[LocalId],
    builtins: &DenseHashMap<*mut AstExprCall, i32>,
    constants: &DenseHashMap<*mut AstExpr, Constant>,
) -> u64 {
    let mut visitor = CostVisitor::cost_visitor(arena, builtins, constants);

    for (i, &var_id) in vars.iter().take(7).enumerate() {
        let shift = i.wrapping_mul(8).wrapping_add(8);
        visitor.vars.set(var_id, 0xffu64 << shift);
    }

    unsafe {
        ast_node_visit(arena, root, &mut visitor);
    }

    visitor.result.model
}
