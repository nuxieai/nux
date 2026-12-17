use nux_luau_ast::arena::{AstArena, BlockId};
use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::records::shape_visitor::ShapeVisitor;
use crate::records::table_shape::TableShape;

pub fn predict_table_shapes(
    arena: &AstArena,
    shapes: &mut DenseHashMap<*mut AstExprTable, TableShape>,
    root: BlockId,
    names: &AstNameTable,
) {
    let mut visitor = ShapeVisitor::new(arena, shapes, names);

    nux_luau_ast::visit::ast_stat_block_visit(arena, root, &mut visitor);
}
