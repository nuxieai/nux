use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::records::shape_visitor::ShapeVisitor;
use crate::records::table_shape::TableShape;

pub fn predict_table_shapes(
    shapes: &mut DenseHashMap<*mut AstExprTable, TableShape>,
    root: *mut AstNode,
    names: &AstNameTable,
) {
    let mut visitor = ShapeVisitor::new(shapes, names);

    unsafe {
        nux_luau_ast::visit::ast_node_visit(root, &mut visitor);
    }
}
