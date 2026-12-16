use crate::enums::global::Global;
use crate::records::builtin_ast_types::BuiltinAstTypes;
use crate::records::compile_options::HostVectorType;
use crate::records::type_map_visitor::TypeMapVisitor;
use crate::type_aliases::library_member_type_callback::LibraryMemberTypeCallback;
use alloc::vec::Vec;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_bytecode_type::LuauBytecodeType;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

impl<'a, 'enc> TypeMapVisitor<'a, 'enc> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        function_types: &'a mut DenseHashMap<*mut AstExprFunction, Vec<u8>>,
        local_types: &'a mut DenseHashMap<*mut AstLocal, LuauBytecodeType>,
        expr_types: &'a mut DenseHashMap<*mut AstExpr, LuauBytecodeType>,
        host_vector_type: HostVectorType,
        userdata_types: &'a DenseHashMap<AstName, u8>,
        builtin_types: &'a BuiltinAstTypes,
        builtin_calls: &'a DenseHashMap<*mut AstExprCall, i32>,
        globals: &'a DenseHashMap<AstName, Global>,
        library_member_type_cb: LibraryMemberTypeCallback,
        bytecode: &'a mut BytecodeBuilder<'enc>,
    ) -> Self {
        Self {
            function_types,
            local_types,
            expr_types,
            host_vector_type,
            userdata_types,
            builtin_types,
            builtin_calls,
            globals,
            library_member_type_cb,
            bytecode,
            type_aliases: DenseHashMap::new(AstName::new()),
            type_alias_stack: Vec::new(),
            resolved_locals: DenseHashMap::new(core::ptr::null_mut()),
            resolved_exprs: DenseHashMap::new(core::ptr::null_mut()),
            function_return_types: DenseHashMap::new(core::ptr::null_mut()),
        }
    }
}
