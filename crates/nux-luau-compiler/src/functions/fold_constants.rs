use crate::enums::table_constant_kind::TableConstantKind;
use crate::records::compile_error::CompileError;
use crate::records::constant::{ConstStringPool, Constant};
use crate::records::constant_visitor::ConstantVisitor;
use crate::records::variable::Variable;
use crate::type_aliases::expr_constant_change_log::ExprConstantChangeLog;
use crate::type_aliases::library_member_constant_callback::LibraryMemberConstantCallback;
use crate::type_aliases::local_constant_change_log::LocalConstantChangeLog;
use nux_luau_ast::arena::{AstArena, BlockId, LocalId, StatId};
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

#[allow(clippy::too_many_arguments)]
pub(crate) fn fold_constants(
    arena: &AstArena,
    constants: &mut DenseHashMap<*mut AstExpr, Constant>,
    variables: &mut DenseHashMap<LocalId, Variable>,
    locals: &mut DenseHashMap<LocalId, Constant>,
    const_strings: &mut ConstStringPool<'_>,
    builtins: Option<&DenseHashMap<*mut AstExprCall, i32>>,
    fold_library_k: &DenseHashSet<AstName>,
    vector_double_precision: bool,
    library_member_constant_cb: LibraryMemberConstantCallback,
    root: BlockId,
    string_table: &mut AstNameTable,
    constant_table_locals: &DenseHashMap<LocalId, TableConstantKind>,
    expr_change_log: Option<&mut ExprConstantChangeLog>,
    local_change_log: Option<&mut LocalConstantChangeLog>,
) -> Result<(), CompileError> {
    let mut visitor = ConstantVisitor::constant_visitor(
        arena,
        constants,
        variables,
        locals,
        const_strings,
        builtins,
        fold_library_k,
        vector_double_precision,
        library_member_constant_cb,
        string_table,
        constant_table_locals,
        expr_change_log,
        local_change_log,
    );
    nux_luau_ast::visit::ast_stat_block_visit(arena, root, &mut visitor);
    match visitor.error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn fold_constants_stat(
    arena: &AstArena,
    constants: &mut DenseHashMap<*mut AstExpr, Constant>,
    variables: &mut DenseHashMap<LocalId, Variable>,
    locals: &mut DenseHashMap<LocalId, Constant>,
    const_strings: &mut ConstStringPool<'_>,
    builtins: Option<&DenseHashMap<*mut AstExprCall, i32>>,
    fold_library_k: &DenseHashSet<AstName>,
    vector_double_precision: bool,
    library_member_constant_cb: LibraryMemberConstantCallback,
    root: StatId,
    string_table: &mut AstNameTable,
    constant_table_locals: &DenseHashMap<LocalId, TableConstantKind>,
    expr_change_log: Option<&mut ExprConstantChangeLog>,
    local_change_log: Option<&mut LocalConstantChangeLog>,
) -> Result<(), CompileError> {
    let mut visitor = ConstantVisitor::constant_visitor(
        arena,
        constants,
        variables,
        locals,
        const_strings,
        builtins,
        fold_library_k,
        vector_double_precision,
        library_member_constant_cb,
        string_table,
        constant_table_locals,
        expr_change_log,
        local_change_log,
    );
    nux_luau_ast::visit::ast_stat_visit(arena, root, &mut visitor);
    match visitor.error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}
