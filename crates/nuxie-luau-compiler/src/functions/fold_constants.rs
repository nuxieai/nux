use nuxie_luau_ast::records::ast_expr::AstExpr;
use nuxie_luau_ast::records::ast_expr_call::AstExprCall;
use nuxie_luau_ast::records::ast_local::AstLocal;
use nuxie_luau_ast::records::ast_name_table::AstNameTable;
use nuxie_luau_ast::records::ast_node::AstNode;
use nuxie_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::table_constant_kind::TableConstantKind;
use crate::records::constant::Constant;
use crate::records::constant_visitor::ConstantVisitor;
use crate::records::variable::Variable;
use crate::type_aliases::expr_constant_change_log::ExprConstantChangeLog;
use crate::type_aliases::library_member_constant_callback::LibraryMemberConstantCallback;
use crate::type_aliases::local_constant_change_log::LocalConstantChangeLog;

pub fn fold_constants(
    constants: &mut DenseHashMap<*mut AstExpr, Constant>,
    variables: &mut DenseHashMap<*mut AstLocal, Variable>,
    locals: &mut DenseHashMap<*mut AstLocal, Constant>,
    builtins: *const DenseHashMap<*mut AstExprCall, i32>,
    fold_library_k: bool,
    vector_double_precision: bool,
    library_member_constant_cb: LibraryMemberConstantCallback,
    root: *mut AstNode,
    string_table: &mut AstNameTable,
    table_constants: &DenseHashMap<*mut AstLocal, TableConstantKind>,
    expr_change_log: *mut ExprConstantChangeLog,
    local_change_log: *mut LocalConstantChangeLog,
) {
    let mut visitor = ConstantVisitor::constant_visitor(
        constants,
        variables,
        locals,
        builtins,
        fold_library_k,
        vector_double_precision,
        library_member_constant_cb,
        string_table,
        table_constants,
        expr_change_log,
        local_change_log,
    );

    unsafe {
        nuxie_luau_ast::visit::ast_node_visit(root, &mut visitor);
    }
}
