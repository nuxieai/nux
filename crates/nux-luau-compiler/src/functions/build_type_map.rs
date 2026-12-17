use alloc::vec::Vec;
use nux_luau_ast::arena::{AstArena, LocalId};
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_bytecode_type::LuauBytecodeType;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::global::Global;
use crate::records::builtin_ast_types::BuiltinAstTypes;
use crate::records::compile_options::HostVectorType;
use crate::records::type_map_visitor::TypeMapVisitor;
use crate::type_aliases::library_member_type_callback::LibraryMemberTypeCallback;

#[allow(clippy::too_many_arguments)]
pub fn build_type_map(
    arena: &AstArena,
    function_types: &mut DenseHashMap<*mut AstExprFunction, Vec<u8>>,
    local_types: &mut DenseHashMap<LocalId, LuauBytecodeType>,
    expr_types: &mut DenseHashMap<*mut AstExpr, LuauBytecodeType>,
    root: *mut AstNode,
    host_vector_type: HostVectorType,
    userdata_types: &DenseHashMap<AstName, u8>,
    builtin_types: &BuiltinAstTypes,
    builtin_calls: &DenseHashMap<*mut AstExprCall, i32>,
    globals: &DenseHashMap<AstName, Global>,
    names: &AstNameTable,
    library_member_type_cb: LibraryMemberTypeCallback,
    bytecode: &mut BytecodeBuilder<'_>,
) {
    let mut visitor = TypeMapVisitor::new(
        arena,
        function_types,
        local_types,
        expr_types,
        host_vector_type,
        userdata_types,
        builtin_types,
        builtin_calls,
        globals,
        names,
        library_member_type_cb,
        bytecode,
    );

    unsafe {
        nux_luau_ast::visit::ast_node_visit(arena, root, &mut visitor);
    }
}
