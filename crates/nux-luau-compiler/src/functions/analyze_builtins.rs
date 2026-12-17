use nux_luau_ast::arena::{AstArena, LocalId};
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_node::AstNode;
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
    root: *mut AstNode,
    names: &AstNameTable,
) {
    let mut visitor = BuiltinVisitor::new(result, globals, variables, options, names);
    // C++ `root->visit(&visitor)` — traverse the WHOLE tree so the visitor's
    // visit_expr_call fires for every call. The model instead cast `root` (an
    // AstStatBlock!) to AstExprCall and called `visit` once, registering nothing
    // -> all optimization-level-2 builtin constant-folding silently no-op'd.
    unsafe {
        nux_luau_ast::visit::ast_node_visit(arena, root, &mut visitor);
    }
}
