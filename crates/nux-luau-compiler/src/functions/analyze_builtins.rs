use nux_luau_ast::arena::{AstArena, BlockId, LocalId};
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::global::Global;
use crate::records::builtin_visitor::BuiltinVisitor;
use crate::records::compile_options::ResolvedCompileOptions;
use crate::records::variable::Variable;

pub(crate) fn analyze_builtins(
    arena: &AstArena,
    result: &mut DenseHashMap<*mut AstExprCall, i32>,
    globals: &DenseHashMap<AstName, Global>,
    variables: &DenseHashMap<LocalId, Variable>,
    options: &ResolvedCompileOptions<'_>,
    root: BlockId,
    names: &AstNameTable,
) {
    let mut visitor = BuiltinVisitor::new(result, globals, variables, options, names);
    nux_luau_ast::visit::ast_stat_block_visit(arena, root, &mut visitor);
}
