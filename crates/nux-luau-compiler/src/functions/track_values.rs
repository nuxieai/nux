//! Node: `cxx:Function:Luau.Compiler:Compiler/src/ValueTracking.cpp:104:trackValues`
//!
//! `trackValues` — run a `ValueVisitor` over the AST root to record, for every
//! local, its initializer and whether it is ever reassigned (and which globals
//! are written). The C++ visitor holds references to `globals`/`variables`; the
//! Rust `ValueVisitor` owns them, so the constructor moves the maps in and we
//! move the populated results back out after the walk.

use crate::enums::global::Global;
use crate::records::value_visitor::ValueVisitor;
use crate::records::variable::Variable;
use nux_luau_ast::arena::{AstArena, BlockId, LocalId};
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

pub fn track_values(
    arena: &AstArena,
    globals: &mut DenseHashMap<AstName, Global>,
    variables: &mut DenseHashMap<LocalId, Variable>,
    class_locals: &mut DenseHashMap<AstName, LocalId>,
    exported_functions: &mut DenseHashSet<LocalId>,
    exported_variables: &mut alloc::vec::Vec<LocalId>,
    root: BlockId,
) {
    let mut visitor = ValueVisitor::value_visitor_with_exports(
        arena,
        globals,
        variables,
        class_locals,
        exported_functions,
        exported_variables,
    );

    nux_luau_ast::visit::ast_stat_block_visit(arena, root, &mut visitor);

    *globals = visitor.globals;
    *variables = visitor.variables;
    *class_locals = visitor.class_locals;
}

pub fn track_values_deprecated(
    arena: &AstArena,
    globals: &mut DenseHashMap<AstName, Global>,
    variables: &mut DenseHashMap<LocalId, Variable>,
    class_locals: &mut DenseHashMap<AstName, LocalId>,
    root: BlockId,
) {
    let mut visitor = ValueVisitor::value_visitor(arena, globals, variables, class_locals);

    nux_luau_ast::visit::ast_stat_block_visit(arena, root, &mut visitor);

    *globals = visitor.globals;
    *variables = visitor.variables;
    *class_locals = visitor.class_locals;
}
