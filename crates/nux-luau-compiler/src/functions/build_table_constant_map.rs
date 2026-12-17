use crate::enums::table_constant_kind::TableConstantKind;
use crate::functions::unwrap_expr_of_type::unwrap_expr_of_type;
use crate::records::table_mutation_tracker::TableMutationTracker;
use crate::records::variable::Variable;
use nux_luau_ast::arena::{AstArena, BlockId, LocalId};
use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

pub fn build_table_constant_map(
    arena: &AstArena,
    result: &mut DenseHashMap<LocalId, TableConstantKind>,
    variables: &DenseHashMap<LocalId, Variable>,
    root: BlockId,
) {
    let mut tracker = TableMutationTracker::table_mutation_tracker(variables);
    nux_luau_ast::visit::ast_stat_block_visit(arena, root, &mut tracker);

    for (local, var) in variables.iter() {
        if var.written {
            continue;
        }

        if var.init.is_null() || unwrap_expr_of_type::<AstExprTable>(var.init).is_null() {
            continue;
        }

        if !tracker.escaped.contains(local) {
            result.set(*local, TableConstantKind::ConstantTable);
        }
    }
}
