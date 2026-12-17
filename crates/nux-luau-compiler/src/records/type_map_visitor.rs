//! Source: `Compiler/src/Types.cpp:253-951`

use crate::enums::global::Global;
use crate::functions::is_matching_global::is_matching_global;
use crate::functions::is_matching_global_member::is_matching_global_member;
use crate::records::builtin_ast_types::BuiltinAstTypes;
use crate::records::compile_options::{with_c_str_bytes, HostVectorType};
use crate::type_aliases::library_member_type_callback::LibraryMemberTypeCallback;
use alloc::vec::Vec;
use nux_luau_ast::arena::{AstArena, LocalId};
use nux_luau_ast::enums::ast_table_access::AstTableAccess;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_binary::{AstExprBinary, AstExprBinaryOp};
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_constant_bool::AstExprConstantBool;
use nux_luau_ast::records::ast_expr_constant_integer::AstExprConstantInteger;
use nux_luau_ast::records::ast_expr_constant_number::AstExprConstantNumber;
use nux_luau_ast::records::ast_expr_constant_string::AstExprConstantString;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_group::AstExprGroup;
use nux_luau_ast::records::ast_expr_if_else::AstExprIfElse;
use nux_luau_ast::records::ast_expr_index_expr::AstExprIndexExpr;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_expr_interp_string::AstExprInterpString;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_expr_type_assertion::AstExprTypeAssertion;
use nux_luau_ast::records::ast_expr_unary::{AstExprUnary, AstExprUnaryOp};
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat::AstStat;
use nux_luau_ast::records::ast_stat_block::AstStatBlock;
use nux_luau_ast::records::ast_stat_for::AstStatFor;
use nux_luau_ast::records::ast_stat_for_in::AstStatForIn;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_ast::records::ast_stat_local_function::AstStatLocalFunction;
use nux_luau_ast::records::ast_stat_repeat::AstStatRepeat;
use nux_luau_ast::records::ast_stat_type_alias::AstStatTypeAlias;
use nux_luau_ast::records::ast_table_indexer::AstTableIndexer;
use nux_luau_ast::records::ast_type::AstType;
use nux_luau_ast::records::ast_type_pack_explicit::AstTypePackExplicit;
use nux_luau_ast::records::ast_type_reference::AstTypeReference;
use nux_luau_ast::records::ast_type_table::AstTypeTable;
use nux_luau_ast::records::ast_visitor::AstVisitor;
use nux_luau_ast::rtti::ast_node_as;
use nux_luau_ast::visit;
use nux_luau_bytecode::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction;
use nux_luau_common::enums::luau_bytecode_type::{
    LuauBytecodeType, LBC_TYPE_ANY, LBC_TYPE_BOOLEAN, LBC_TYPE_INTEGER, LBC_TYPE_NUMBER,
    LBC_TYPE_STRING, LBC_TYPE_VECTOR,
};
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

#[derive(Debug)]
pub struct TypeMapVisitor<'a, 'enc> {
    pub(crate) arena: &'a AstArena,
    pub(crate) function_types: &'a mut DenseHashMap<*mut AstExprFunction, Vec<u8>>,
    pub(crate) local_types: &'a mut DenseHashMap<LocalId, LuauBytecodeType>,
    pub(crate) expr_types: &'a mut DenseHashMap<*mut AstExpr, LuauBytecodeType>,
    pub(crate) host_vector_type: HostVectorType,
    pub(crate) userdata_types: &'a DenseHashMap<AstName, u8>,
    pub(crate) builtin_types: &'a BuiltinAstTypes,
    pub(crate) builtin_calls: &'a DenseHashMap<*mut AstExprCall, i32>,
    pub(crate) globals: &'a DenseHashMap<AstName, Global>,
    pub(crate) names: &'a AstNameTable,
    pub(crate) library_member_type_cb: LibraryMemberTypeCallback,
    pub(crate) bytecode: &'a mut BytecodeBuilder<'enc>,

    pub(crate) type_aliases: DenseHashMap<AstName, *mut AstStatTypeAlias>,
    pub(crate) type_alias_stack: Vec<(AstName, *mut AstStatTypeAlias)>,
    pub(crate) resolved_locals: DenseHashMap<LocalId, *const AstType>,
    pub(crate) resolved_exprs: DenseHashMap<*mut AstExpr, *const AstType>,
    pub(crate) function_return_types: DenseHashMap<LocalId, *const AstType>,
}

impl<'a, 'enc> TypeMapVisitor<'a, 'enc> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        arena: &'a AstArena,
        function_types: &'a mut DenseHashMap<*mut AstExprFunction, Vec<u8>>,
        local_types: &'a mut DenseHashMap<LocalId, LuauBytecodeType>,
        expr_types: &'a mut DenseHashMap<*mut AstExpr, LuauBytecodeType>,
        host_vector_type: HostVectorType,
        userdata_types: &'a DenseHashMap<AstName, u8>,
        builtin_types: &'a BuiltinAstTypes,
        builtin_calls: &'a DenseHashMap<*mut AstExprCall, i32>,
        globals: &'a DenseHashMap<AstName, Global>,
        names: &'a AstNameTable,
        library_member_type_cb: LibraryMemberTypeCallback,
        bytecode: &'a mut BytecodeBuilder<'enc>,
    ) -> Self {
        Self {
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
            type_aliases: DenseHashMap::new(AstName::new()),
            type_alias_stack: Vec::new(),
            resolved_locals: DenseHashMap::new(LocalId::NONE),
            resolved_exprs: DenseHashMap::new(core::ptr::null_mut()),
            function_return_types: DenseHashMap::new(LocalId::NONE),
        }
    }

    pub fn push_type_aliases(&mut self, block: &AstStatBlock) -> usize {
        let alias_stack_top = self.type_alias_stack.len();

        for &stat_ptr in block.body.as_slice() {
            let Some(alias_ref) =
                (unsafe { ast_node_as::<AstStatTypeAlias>(stat_ptr as *mut AstNode).as_ref() })
            else {
                continue;
            };

            let prev_alias = self
                .type_aliases
                .find(&alias_ref.name)
                .copied()
                .unwrap_or(core::ptr::null_mut());

            self.type_alias_stack.push((alias_ref.name, prev_alias));

            // C++ `prevAlias = alias` overwrites typeAliases[name]; try_insert was a
            // no-op when a same-named alias already existed (a nested redefinition),
            // leaving the outer alias in scope.
            self.type_aliases.set(
                alias_ref.name,
                core::ptr::from_ref(alias_ref) as *mut AstStatTypeAlias,
            );
        }

        alias_stack_top
    }

    pub fn pop_type_aliases(&mut self, alias_stack_top: usize) {
        while self.type_alias_stack.len() > alias_stack_top {
            let Some(top) = self.type_alias_stack.pop() else {
                break;
            };
            // C++ `typeAliases[top.first] = top.second` — operator[] OVERWRITES, restoring
            // the previous binding (often null) on block exit. try_insert was a no-op when
            // the key still existed, so a block-scoped alias (e.g. `type Part = number`
            // inside a do..end) leaked into the enclosing scope.
            self.type_aliases.set(top.0, top.1);
        }
    }

    pub fn resolve_aliases_deprecated(&mut self, ty: *const AstType) -> *const AstType {
        if ty.is_null() {
            return core::ptr::null();
        }
        if self.builtin_types.builtin_primitive(ty).is_some() {
            return ty;
        }

        unsafe {
            if let Some(ref_node) = ast_node_as::<AstTypeReference>(ty as *mut AstNode).as_ref() {
                if ref_node.prefix.is_some() {
                    return ty;
                }

                let alias = self
                    .type_aliases
                    .find(&ref_node.name)
                    .copied()
                    .unwrap_or(core::ptr::null_mut());

                if let Some(alias_ref) = alias.as_ref() {
                    return alias_ref.type_ptr as *const AstType;
                }
            }
        }

        ty
    }

    pub fn record_resolved_type_ast_expr_ast_type(
        &mut self,
        expr: *mut AstExpr,
        ty: *const AstType,
    ) -> LuauBytecodeType {
        let ty = self.resolve_aliases_deprecated(ty);

        self.resolved_exprs.set(expr, ty);

        let mut seen_aliases: DenseHashSet<AstName> = DenseHashSet::new(AstName::new());

        let bty = crate::functions::get_type::get_type(
            ty,
            Default::default(),
            &self.type_aliases,
            self.host_vector_type,
            self.userdata_types,
            self.builtin_types,
            self.names,
            self.bytecode,
            &mut seen_aliases,
        );

        self.expr_types.set(expr, bty);
        bty
    }

    pub fn record_resolved_type_ast_local_ast_type(
        &mut self,
        local: LocalId,
        ty: *const AstType,
    ) -> LuauBytecodeType {
        let ty_resolved = self.resolve_aliases_deprecated(ty);

        self.resolved_locals.set(local, ty_resolved);

        let mut seen_aliases = DenseHashSet::new(AstName::new());
        let bty = crate::functions::get_type::get_type(
            ty_resolved,
            Default::default(),
            &self.type_aliases,
            self.host_vector_type,
            self.userdata_types,
            self.builtin_types,
            self.names,
            self.bytecode,
            &mut seen_aliases,
        );

        if bty != LBC_TYPE_ANY {
            self.local_types.set(local, bty);
        }

        bty
    }

    pub fn try_get_table_indexer(&self, expr: *mut AstExpr) -> Option<AstTableIndexer> {
        let &type_ptr = self.resolved_exprs.find(&expr)?;
        if type_ptr.is_null() {
            return None;
        }
        unsafe {
            let table_ty = ast_node_as::<AstTypeTable>(type_ptr as *mut AstNode).as_ref()?;
            table_ty.indexer.as_ref().cloned()
        }
    }

    pub fn visit_ast_stat_block(&mut self, block: &AstStatBlock) -> bool {
        let alias_stack_top = self.push_type_aliases(block);
        let arena = self.arena;

        for &stat_ptr in block.body.as_slice() {
            unsafe { visit::ast_stat_visit(arena, stat_ptr, self) };
        }

        self.pop_type_aliases(alias_stack_top);

        false
    }

    pub fn visit_ast_stat_repeat(&mut self, repeat: &AstStatRepeat) -> bool {
        let arena = self.arena;
        unsafe {
            if let Some(body) = repeat.body.as_ref() {
                let alias_stack_top = self.push_type_aliases(body);

                for &stat_ptr in body.body.as_slice() {
                    visit::ast_stat_visit(arena, stat_ptr, self);
                }

                if !repeat.condition.is_null() {
                    visit::ast_expr_visit(arena, repeat.condition, self);
                }

                self.pop_type_aliases(alias_stack_top);
            }
        }

        false
    }

    pub fn visit_ast_stat_for(&mut self, node: &AstStatFor) -> bool {
        let ty = &self.builtin_types.number_type as *const _ as *const AstType;
        self.record_resolved_type_ast_local_ast_type(node.var, ty);
        true
    }

    pub fn visit_ast_stat_for_in(&mut self, node: &AstStatForIn) -> bool {
        let arena = self.arena;
        let values = node.values.as_slice();
        let vars = arena.locals(node.vars);

        for &expr_ptr in values {
            if !expr_ptr.is_null() {
                unsafe { visit::ast_expr_visit(arena, expr_ptr, self) };
            }
        }

        // This is similar to how Compiler matches builtin iteration, but we also handle generalized iteration case
        if let ([var0, var1], [value_ptr]) = (vars, values) {
            if let Some(call_ref) =
                unsafe { ast_node_as::<AstExprCall>(*value_ptr as *mut AstNode).as_ref() }
            {
                if let [arg] = *call_ref.args.as_slice() {
                    let func = call_ref.func;

                    if is_matching_global(self.globals, self.names, func, "ipairs") {
                        if let Some(indexer) = self.try_get_table_indexer(arg) {
                            self.record_resolved_type_ast_local_ast_type(
                                *var0,
                                &self.builtin_types.number_type as *const _ as *const AstType,
                            );
                            self.record_resolved_type_ast_local_ast_type(
                                *var1,
                                indexer.result_type,
                            );
                        }
                    } else if is_matching_global(self.globals, self.names, func, "pairs") {
                        if let Some(indexer) = self.try_get_table_indexer(arg) {
                            self.record_resolved_type_ast_local_ast_type(*var0, indexer.index_type);
                            self.record_resolved_type_ast_local_ast_type(
                                *var1,
                                indexer.result_type,
                            );
                        }
                    }
                } else if let Some(indexer) = self.try_get_table_indexer(*value_ptr) {
                    self.record_resolved_type_ast_local_ast_type(*var0, indexer.index_type);
                    self.record_resolved_type_ast_local_ast_type(*var1, indexer.result_type);
                }
            } else if let Some(indexer) = self.try_get_table_indexer(*value_ptr) {
                self.record_resolved_type_ast_local_ast_type(*var0, indexer.index_type);
                self.record_resolved_type_ast_local_ast_type(*var1, indexer.result_type);
            }
        }

        for &var_id in vars {
            if let Some(var) = arena.local(var_id) {
                if !var.annotation.is_null() {
                    self.record_resolved_type_ast_local_ast_type(var_id, var.annotation);
                }
            }
        }

        if !node.body.is_null() {
            unsafe {
                visit::ast_stat_visit(arena, node.body as *mut AstStat, self);
            }
        }

        false
    }

    pub fn visit_ast_stat_local_function(&mut self, node: &AstStatLocalFunction) -> bool {
        unsafe {
            if let Some(func) = node.func.as_ref() {
                if let Some(type_pack) =
                    ast_node_as::<AstTypePackExplicit>(func.return_annotation as *mut AstNode)
                        .as_ref()
                {
                    if let Some(&first_type) = type_pack.type_list.types.as_slice().first() {
                        self.function_return_types.try_insert(node.name, first_type);
                    }
                }
            }
        }

        true // Let generic visitor step into all expressions
    }

    pub fn visit_ast_expr_function(&mut self, node: &AstExprFunction) -> bool {
        let type_str = crate::functions::get_function_type::get_function_type(
            self.arena,
            node,
            &self.type_aliases,
            self.host_vector_type,
            self.userdata_types,
            self.builtin_types,
            self.names,
            &mut *self.bytecode,
        );
        if !type_str.is_empty() {
            self.function_types
                .set(core::ptr::from_ref(node) as *mut AstExprFunction, type_str);
        }
        true
    }

    pub fn visit_ast_expr_local(&mut self, node: &AstExprLocal) -> bool {
        let local = node.local;
        let Some(local_ref) = self.arena.local(local) else {
            return false;
        };

        let node_ptr = core::ptr::from_ref(node) as *mut AstExpr;
        if !local_ref.annotation.is_null() {
            let annotation = local_ref.annotation;
            let ty = self.record_resolved_type_ast_expr_ast_type(node_ptr, annotation);

            if ty != LBC_TYPE_ANY {
                self.local_types.try_insert(local, ty);
            }
        } else if let Some(&type_ptr) = self.resolved_locals.find(&local) {
            let ty = self.record_resolved_type_ast_expr_ast_type(node_ptr, type_ptr);
            self.local_types.try_insert(local, ty);
        }

        false
    }

    pub fn visit_ast_stat_local(&mut self, node: &AstStatLocal) -> bool {
        let arena = self.arena;
        // Visit all value expressions
        for &expr_ptr in node.values.as_slice() {
            if !expr_ptr.is_null() {
                unsafe {
                    visit::ast_expr_visit(arena, expr_ptr, self);
                }
            }
        }

        // Propagate types from values to variables
        let vars = arena.locals(node.vars);
        let values = node.values.as_slice();

        for (i, &var_id) in vars.iter().enumerate() {
            let Some(var) = arena.local(var_id) else {
                continue;
            };

            // Propagate from the value that's being assigned
            // This simple propagation doesn't handle type packs in tail position
            if var.annotation.is_null() {
                if let Some(&value_ptr) = values.get(i) {
                    if !value_ptr.is_null() {
                        if let Some(&type_ptr) = self.resolved_exprs.find(&value_ptr) {
                            self.resolved_locals.try_insert(var_id, type_ptr);
                        }
                    }
                }
            }
        }

        false
    }

    pub fn visit_ast_expr_index_expr(&mut self, node: &AstExprIndexExpr) -> bool {
        let arena = self.arena;
        let expr = node.expr;
        let index = node.index;

        unsafe {
            visit::ast_expr_visit(arena, expr, self);
            visit::ast_expr_visit(arena, index, self);
        }

        if let Some(indexer) = self.try_get_table_indexer(expr) {
            self.record_resolved_type_ast_expr_ast_type(
                core::ptr::from_ref(node) as *mut AstExpr,
                indexer.result_type,
            );
        }

        false
    }

    pub fn visit_ast_expr_index_name(&mut self, node: &AstExprIndexName) -> bool {
        let arena = self.arena;
        let node_ptr = core::ptr::from_ref(node) as *mut AstExpr;

        unsafe {
            visit::ast_expr_visit(arena, node.expr, self);

            if let Some(&type_ptr) = self.resolved_exprs.find(&node.expr) {
                if let Some(table_ty) =
                    ast_node_as::<AstTypeTable>(type_ptr as *mut AstNode).as_ref()
                {
                    for prop in table_ty.props.as_slice() {
                        if prop.name == node.index && prop.access != AstTableAccess::Write {
                            self.record_resolved_type_ast_expr_ast_type(node_ptr, prop.r#type);
                            return false;
                        }
                    }
                }
            }
        }

        if let Some(&type_bc) = self.expr_types.find(&node.expr) {
            if type_bc == LBC_TYPE_VECTOR {
                let is_xyz = matches!(
                    self.names.as_bytes(node.index),
                    b"X" | b"Y" | b"Z" | b"x" | b"y" | b"z"
                );

                if is_xyz {
                    self.record_resolved_type_ast_expr_ast_type(
                        node_ptr,
                        &self.builtin_types.number_type as *const _ as *const AstType,
                    );
                    return false;
                }
            }
        }

        if is_matching_global_member(self.globals, self.names, node, "vector", "zero")
            || is_matching_global_member(self.globals, self.names, node, "vector", "one")
        {
            self.record_resolved_type_ast_expr_ast_type(
                node_ptr,
                &self.builtin_types.vector_type as *const _ as *const AstType,
            );
            return false;
        }

        if let Some(library_member_type_cb) = self.library_member_type_cb {
            let raw_ty = unsafe {
                ast_node_as::<AstExprGlobal>(node.expr as *mut AstNode)
                    .as_ref()
                    .map(|object| {
                        with_c_str_bytes(self.names.as_bytes(object.name), |lib_ptr| {
                            with_c_str_bytes(self.names.as_bytes(node.index), |mem_ptr| {
                                library_member_type_cb(lib_ptr, mem_ptr)
                            })
                        })
                    })
            };
            if let Some(raw_ty) = raw_ty {
                let ty = LuauBytecodeType(raw_ty as u16);

                if ty != LBC_TYPE_ANY {
                    match ty {
                        LBC_TYPE_BOOLEAN => {
                            self.resolved_exprs.try_insert(
                                node_ptr,
                                &self.builtin_types.boolean_type as *const _ as *const AstType,
                            );
                        }
                        LBC_TYPE_NUMBER => {
                            self.resolved_exprs.try_insert(
                                node_ptr,
                                &self.builtin_types.number_type as *const _ as *const AstType,
                            );
                        }
                        LBC_TYPE_INTEGER => {
                            self.resolved_exprs.try_insert(
                                node_ptr,
                                &self.builtin_types.integer_type as *const _ as *const AstType,
                            );
                        }
                        LBC_TYPE_STRING => {
                            self.resolved_exprs.try_insert(
                                node_ptr,
                                &self.builtin_types.string_type as *const _ as *const AstType,
                            );
                        }
                        LBC_TYPE_VECTOR => {
                            self.resolved_exprs.try_insert(
                                node_ptr,
                                &self.builtin_types.vector_type as *const _ as *const AstType,
                            );
                        }
                        _ => {}
                    }

                    self.expr_types.try_insert(node_ptr, ty);
                    return false;
                }
            }
        }

        false
    }

    pub fn visit_ast_expr_unary(&mut self, node: &AstExprUnary) -> bool {
        let arena = self.arena;
        let expr = node.expr;
        let node_ptr = core::ptr::from_ref(node) as *mut AstExpr;

        unsafe { visit::ast_expr_visit(arena, expr, self) };

        match node.op {
            AstExprUnaryOp::Not => {
                self.record_resolved_type_ast_expr_ast_type(
                    node_ptr,
                    &self.builtin_types.boolean_type as *const _ as *const AstType,
                );
            }
            AstExprUnaryOp::Minus => {
                let type_ptr = self.resolved_exprs.find(&expr);
                let bc_type_ptr = self.expr_types.find(&expr);

                if let (Some(&ty), Some(&bc_ty)) = (type_ptr, bc_type_ptr) {
                    if bc_ty == LBC_TYPE_VECTOR || bc_ty == LBC_TYPE_NUMBER {
                        self.record_resolved_type_ast_expr_ast_type(node_ptr, ty);
                    }
                }
            }
            AstExprUnaryOp::Len => {
                self.record_resolved_type_ast_expr_ast_type(
                    node_ptr,
                    &self.builtin_types.number_type as *const _ as *const AstType,
                );
            }
        }

        false
    }

    pub fn visit_ast_expr_binary(&mut self, node: &AstExprBinary) -> bool {
        let arena = self.arena;
        let left = node.left;
        let right = node.right;
        let node_ptr = core::ptr::from_ref(node) as *mut AstExpr;

        unsafe {
            visit::ast_expr_visit(arena, left, self);
            visit::ast_expr_visit(arena, right, self);
        }

        let op = node.op;

        if matches!(
            op,
            AstExprBinaryOp::CompareNe
                | AstExprBinaryOp::CompareEq
                | AstExprBinaryOp::CompareLt
                | AstExprBinaryOp::CompareLe
                | AstExprBinaryOp::CompareGt
                | AstExprBinaryOp::CompareGe
        ) {
            self.record_resolved_type_ast_expr_ast_type(
                node_ptr,
                &self.builtin_types.boolean_type as *const _ as *const AstType,
            );
            return false;
        }

        if matches!(
            op,
            AstExprBinaryOp::Concat | AstExprBinaryOp::And | AstExprBinaryOp::Or
        ) {
            return false;
        }

        let (Some(&left_type), Some(&left_bc_type)) =
            (self.resolved_exprs.find(&left), self.expr_types.find(&left))
        else {
            return false;
        };
        let (Some(&right_type), Some(&right_bc_type)) = (
            self.resolved_exprs.find(&right),
            self.expr_types.find(&right),
        ) else {
            return false;
        };

        if left_bc_type == LBC_TYPE_VECTOR
            || (left_bc_type == LBC_TYPE_NUMBER && right_bc_type == LBC_TYPE_NUMBER)
        {
            self.record_resolved_type_ast_expr_ast_type(node_ptr, left_type);
        } else if right_bc_type == LBC_TYPE_VECTOR {
            self.record_resolved_type_ast_expr_ast_type(node_ptr, right_type);
        }

        false
    }

    pub fn visit_ast_expr_group(&mut self, node: &AstExprGroup) -> bool {
        let arena = self.arena;
        let expr = node.expr;

        unsafe { visit::ast_expr_visit(arena, expr, self) };

        if let Some(&ty_ptr) = self.resolved_exprs.find(&expr) {
            self.record_resolved_type_ast_expr_ast_type(
                core::ptr::from_ref(node) as *mut AstExpr,
                ty_ptr,
            );
        }

        false
    }

    pub fn visit_ast_expr_type_assertion(&mut self, node: &AstExprTypeAssertion) -> bool {
        let arena = self.arena;
        unsafe { visit::ast_expr_visit(arena, node.expr, self) };

        self.record_resolved_type_ast_expr_ast_type(
            core::ptr::from_ref(node) as *mut AstExpr,
            node.annotation as *const _,
        );

        false
    }

    pub fn visit_ast_expr_constant_bool(&mut self, node: &AstExprConstantBool) -> bool {
        self.record_resolved_type_ast_expr_ast_type(
            core::ptr::from_ref(node) as *mut AstExpr,
            &self.builtin_types.boolean_type as *const _ as *const AstType,
        );

        false
    }

    pub fn visit_ast_expr_constant_number(&mut self, node: &AstExprConstantNumber) -> bool {
        // builtin_types.number_type is an AstTypeReference (or similar wrapper).
        // The record_resolved_type_ast_expr_ast_type method expects *const AstType.
        // In Luau AST, AstTypeReference contains a base AstType at offset 0.
        let ty_ptr = &self.builtin_types.number_type as *const _ as *const AstType;

        self.record_resolved_type_ast_expr_ast_type(
            core::ptr::from_ref(node) as *mut AstExpr,
            ty_ptr,
        );

        false
    }

    pub fn visit_ast_expr_constant_integer(&mut self, node: &AstExprConstantInteger) -> bool {
        // Corresponds to: recordResolvedType(node, &builtinTypes.integerType);
        // builtin_types.integer_type is an AstTypeReference; we need to cast its address to the base AstType pointer.
        let integer_ty = &self.builtin_types.integer_type as *const _ as *const AstType;

        self.record_resolved_type_ast_expr_ast_type(
            core::ptr::from_ref(node) as *mut AstExpr,
            integer_ty,
        );

        false
    }

    pub fn visit_ast_expr_constant_string(&mut self, node: &AstExprConstantString) -> bool {
        self.record_resolved_type_ast_expr_ast_type(
            core::ptr::from_ref(node) as *mut AstExpr,
            &self.builtin_types.string_type as *const _ as *const AstType,
        );

        false
    }

    pub fn visit_ast_expr_interp_string(&mut self, node: &AstExprInterpString) -> bool {
        self.record_resolved_type_ast_expr_ast_type(
            core::ptr::from_ref(node) as *mut AstExpr,
            &self.builtin_types.string_type as *const _ as *const AstType,
        );
        false
    }

    pub fn visit_ast_expr_if_else(&mut self, node: &AstExprIfElse) -> bool {
        let arena = self.arena;
        unsafe {
            visit::ast_expr_visit(arena, node.condition, self);
            visit::ast_expr_visit(arena, node.true_expr, self);
            visit::ast_expr_visit(arena, node.false_expr, self);
        }

        let true_type_ptr = self.resolved_exprs.find(&node.true_expr);
        let true_bc_type_ptr = self.expr_types.find(&node.true_expr);
        let false_bc_type_ptr = self.expr_types.find(&node.false_expr);

        if let (Some(&true_type), Some(&true_bc_type), Some(&false_bc_type)) =
            (true_type_ptr, true_bc_type_ptr, false_bc_type_ptr)
        {
            // Optimistic check that both expressions are of the same kind, as AstType* cannot be compared
            if true_bc_type == false_bc_type {
                self.record_resolved_type_ast_expr_ast_type(
                    core::ptr::from_ref(node) as *mut AstExpr,
                    true_type,
                );
            }
        }

        false
    }

    pub fn visit_ast_expr_call(&mut self, node: &AstExprCall) -> bool {
        let call_ptr = core::ptr::from_ref(node) as *mut AstExprCall;
        let expr_ptr = core::ptr::from_ref(node) as *mut AstExpr;
        let builtin_calls_entry = self.builtin_calls.find(&call_ptr);

        if let Some(&bfid) = builtin_calls_entry {
            let Some(builtin) = u8::try_from(bfid)
                .ok()
                .and_then(LuauBuiltinFunction::from_u8)
            else {
                return true;
            };
            match builtin {
                LuauBuiltinFunction::LBF_NONE
                | LuauBuiltinFunction::LBF_ASSERT
                | LuauBuiltinFunction::LBF_RAWSET
                | LuauBuiltinFunction::LBF_RAWGET
                | LuauBuiltinFunction::LBF_TABLE_INSERT
                | LuauBuiltinFunction::LBF_TABLE_UNPACK
                | LuauBuiltinFunction::LBF_SELECT_VARARG
                | LuauBuiltinFunction::LBF_GETMETATABLE
                | LuauBuiltinFunction::LBF_SETMETATABLE
                | LuauBuiltinFunction::LBF_BUFFER_WRITEU8
                | LuauBuiltinFunction::LBF_BUFFER_WRITEU16
                | LuauBuiltinFunction::LBF_BUFFER_WRITEU32
                | LuauBuiltinFunction::LBF_BUFFER_WRITEF32
                | LuauBuiltinFunction::LBF_BUFFER_WRITEF64
                | LuauBuiltinFunction::LBF_BUFFER_WRITEINTEGER => {
                    // break;
                }

                LuauBuiltinFunction::LBF_MATH_ABS
                | LuauBuiltinFunction::LBF_MATH_ACOS
                | LuauBuiltinFunction::LBF_MATH_ASIN
                | LuauBuiltinFunction::LBF_MATH_ATAN2
                | LuauBuiltinFunction::LBF_MATH_ATAN
                | LuauBuiltinFunction::LBF_MATH_CEIL
                | LuauBuiltinFunction::LBF_MATH_COSH
                | LuauBuiltinFunction::LBF_MATH_COS
                | LuauBuiltinFunction::LBF_MATH_DEG
                | LuauBuiltinFunction::LBF_MATH_EXP
                | LuauBuiltinFunction::LBF_MATH_FLOOR
                | LuauBuiltinFunction::LBF_MATH_FMOD
                | LuauBuiltinFunction::LBF_MATH_FREXP
                | LuauBuiltinFunction::LBF_MATH_LDEXP
                | LuauBuiltinFunction::LBF_MATH_LOG10
                | LuauBuiltinFunction::LBF_MATH_LOG
                | LuauBuiltinFunction::LBF_MATH_MAX
                | LuauBuiltinFunction::LBF_MATH_MIN
                | LuauBuiltinFunction::LBF_MATH_MODF
                | LuauBuiltinFunction::LBF_MATH_POW
                | LuauBuiltinFunction::LBF_MATH_RAD
                | LuauBuiltinFunction::LBF_MATH_SINH
                | LuauBuiltinFunction::LBF_MATH_SIN
                | LuauBuiltinFunction::LBF_MATH_SQRT
                | LuauBuiltinFunction::LBF_MATH_TANH
                | LuauBuiltinFunction::LBF_MATH_TAN
                | LuauBuiltinFunction::LBF_BIT32_ARSHIFT
                | LuauBuiltinFunction::LBF_BIT32_BAND
                | LuauBuiltinFunction::LBF_BIT32_BNOT
                | LuauBuiltinFunction::LBF_BIT32_BOR
                | LuauBuiltinFunction::LBF_BIT32_BXOR
                | LuauBuiltinFunction::LBF_BIT32_BTEST
                | LuauBuiltinFunction::LBF_BIT32_EXTRACT
                | LuauBuiltinFunction::LBF_BIT32_LROTATE
                | LuauBuiltinFunction::LBF_BIT32_LSHIFT
                | LuauBuiltinFunction::LBF_BIT32_REPLACE
                | LuauBuiltinFunction::LBF_BIT32_RROTATE
                | LuauBuiltinFunction::LBF_BIT32_RSHIFT
                | LuauBuiltinFunction::LBF_STRING_BYTE
                | LuauBuiltinFunction::LBF_STRING_LEN
                | LuauBuiltinFunction::LBF_MATH_CLAMP
                | LuauBuiltinFunction::LBF_MATH_SIGN
                | LuauBuiltinFunction::LBF_MATH_ROUND
                | LuauBuiltinFunction::LBF_BIT32_COUNTLZ
                | LuauBuiltinFunction::LBF_BIT32_COUNTRZ
                | LuauBuiltinFunction::LBF_RAWLEN
                | LuauBuiltinFunction::LBF_BIT32_EXTRACTK
                | LuauBuiltinFunction::LBF_TONUMBER
                | LuauBuiltinFunction::LBF_BIT32_BYTESWAP
                | LuauBuiltinFunction::LBF_BUFFER_READI8
                | LuauBuiltinFunction::LBF_BUFFER_READU8
                | LuauBuiltinFunction::LBF_BUFFER_READI16
                | LuauBuiltinFunction::LBF_BUFFER_READU16
                | LuauBuiltinFunction::LBF_BUFFER_READI32
                | LuauBuiltinFunction::LBF_BUFFER_READU32
                | LuauBuiltinFunction::LBF_BUFFER_READF32
                | LuauBuiltinFunction::LBF_BUFFER_READF64
                | LuauBuiltinFunction::LBF_VECTOR_MAGNITUDE
                | LuauBuiltinFunction::LBF_VECTOR_DOT
                | LuauBuiltinFunction::LBF_MATH_LERP
                | LuauBuiltinFunction::LBF_RIVE_FROUND
                | LuauBuiltinFunction::LBF_RIVE_VECTOR_DISTANCE
                | LuauBuiltinFunction::LBF_RIVE_VECTOR_DISTANCE_SQUARED
                | LuauBuiltinFunction::LBF_RIVE_VECTOR_LENGTH_SQUARED
                | LuauBuiltinFunction::LBF_RIVE_VECTOR_DOT
                | LuauBuiltinFunction::LBF_RIVE_VECTOR_MAGNITUDE
                | LuauBuiltinFunction::LBF_RIVE_VECTOR2_CROSS => {
                    self.record_resolved_type_ast_expr_ast_type(
                        expr_ptr,
                        &self.builtin_types.number_type as *const _ as *const AstType,
                    );
                }

                LuauBuiltinFunction::LBF_TYPE
                | LuauBuiltinFunction::LBF_STRING_CHAR
                | LuauBuiltinFunction::LBF_TYPEOF
                | LuauBuiltinFunction::LBF_STRING_SUB
                | LuauBuiltinFunction::LBF_TOSTRING => {
                    self.record_resolved_type_ast_expr_ast_type(
                        expr_ptr,
                        &self.builtin_types.string_type as *const _ as *const AstType,
                    );
                }

                LuauBuiltinFunction::LBF_MATH_ISNAN
                | LuauBuiltinFunction::LBF_MATH_ISINF
                | LuauBuiltinFunction::LBF_MATH_ISFINITE
                | LuauBuiltinFunction::LBF_RAWEQUAL => {
                    self.record_resolved_type_ast_expr_ast_type(
                        expr_ptr,
                        &self.builtin_types.boolean_type as *const _ as *const AstType,
                    );
                }

                LuauBuiltinFunction::LBF_VECTOR
                | LuauBuiltinFunction::LBF_VECTOR_NORMALIZE
                | LuauBuiltinFunction::LBF_VECTOR_CROSS
                | LuauBuiltinFunction::LBF_VECTOR_FLOOR
                | LuauBuiltinFunction::LBF_VECTOR_CEIL
                | LuauBuiltinFunction::LBF_VECTOR_ABS
                | LuauBuiltinFunction::LBF_VECTOR_SIGN
                | LuauBuiltinFunction::LBF_VECTOR_CLAMP
                | LuauBuiltinFunction::LBF_VECTOR_MIN
                | LuauBuiltinFunction::LBF_VECTOR_MAX
                | LuauBuiltinFunction::LBF_VECTOR_LERP
                | LuauBuiltinFunction::LBF_RIVE_VECTOR_ORIGIN
                | LuauBuiltinFunction::LBF_RIVE_VECTOR_NORMALIZE
                | LuauBuiltinFunction::LBF_RIVE_VECTOR_LERP
                | LuauBuiltinFunction::LBF_RIVE_VECTOR_SCALE_AND_ADD
                | LuauBuiltinFunction::LBF_RIVE_VECTOR_SCALE_AND_SUB => {
                    self.record_resolved_type_ast_expr_ast_type(
                        expr_ptr,
                        &self.builtin_types.vector_type as *const _ as *const AstType,
                    );
                }

                LuauBuiltinFunction::LBF_INTEGER_ADD
                | LuauBuiltinFunction::LBF_INTEGER_SUB
                | LuauBuiltinFunction::LBF_INTEGER_MOD
                | LuauBuiltinFunction::LBF_INTEGER_MUL
                | LuauBuiltinFunction::LBF_INTEGER_DIV
                | LuauBuiltinFunction::LBF_INTEGER_IDIV
                | LuauBuiltinFunction::LBF_INTEGER_UDIV
                | LuauBuiltinFunction::LBF_INTEGER_REM
                | LuauBuiltinFunction::LBF_INTEGER_UREM
                | LuauBuiltinFunction::LBF_INTEGER_MAX
                | LuauBuiltinFunction::LBF_INTEGER_MIN
                | LuauBuiltinFunction::LBF_INTEGER_BAND
                | LuauBuiltinFunction::LBF_INTEGER_BOR
                | LuauBuiltinFunction::LBF_INTEGER_BNOT
                | LuauBuiltinFunction::LBF_INTEGER_BXOR
                | LuauBuiltinFunction::LBF_INTEGER_LSHIFT
                | LuauBuiltinFunction::LBF_INTEGER_RSHIFT
                | LuauBuiltinFunction::LBF_INTEGER_ARSHIFT
                | LuauBuiltinFunction::LBF_INTEGER_LROTATE
                | LuauBuiltinFunction::LBF_INTEGER_RROTATE
                | LuauBuiltinFunction::LBF_INTEGER_EXTRACT
                | LuauBuiltinFunction::LBF_INTEGER_COUNTLZ
                | LuauBuiltinFunction::LBF_INTEGER_COUNTRZ
                | LuauBuiltinFunction::LBF_INTEGER_BSWAP
                | LuauBuiltinFunction::LBF_INTEGER_CLAMP
                | LuauBuiltinFunction::LBF_INTEGER_NEG
                | LuauBuiltinFunction::LBF_INTEGER_CREATE
                | LuauBuiltinFunction::LBF_BUFFER_READINTEGER => {
                    if !nux_luau_common::FFlag::LuauIntegerFastcalls.get() {
                        return true;
                    }
                    self.record_resolved_type_ast_expr_ast_type(
                        expr_ptr,
                        &self.builtin_types.integer_type as *const _ as *const AstType,
                    );
                }

                LuauBuiltinFunction::LBF_INTEGER_TONUMBER => {
                    if !nux_luau_common::FFlag::LuauIntegerFastcalls.get() {
                        return true;
                    }
                    self.record_resolved_type_ast_expr_ast_type(
                        expr_ptr,
                        &self.builtin_types.number_type as *const _ as *const AstType,
                    );
                }

                LuauBuiltinFunction::LBF_INTEGER_LT
                | LuauBuiltinFunction::LBF_INTEGER_LE
                | LuauBuiltinFunction::LBF_INTEGER_GT
                | LuauBuiltinFunction::LBF_INTEGER_GE
                | LuauBuiltinFunction::LBF_INTEGER_ULT
                | LuauBuiltinFunction::LBF_INTEGER_ULE
                | LuauBuiltinFunction::LBF_INTEGER_UGT
                | LuauBuiltinFunction::LBF_INTEGER_UGE
                | LuauBuiltinFunction::LBF_INTEGER_BTEST => {
                    if !nux_luau_common::FFlag::LuauIntegerFastcalls.get() {
                        return true;
                    }
                    self.record_resolved_type_ast_expr_ast_type(
                        expr_ptr,
                        &self.builtin_types.boolean_type as *const _ as *const AstType,
                    );
                }
            }
        } else if let Some(local_ref) =
            unsafe { ast_node_as::<AstExprLocal>(node.func as *mut AstNode).as_ref() }
        {
            if let Some(&type_ptr) = self.function_return_types.find(&local_ref.local) {
                self.record_resolved_type_ast_expr_ast_type(expr_ptr, type_ptr);
            }
        }

        true
    }
}

impl<'a, 'enc> AstVisitor for TypeMapVisitor<'a, 'enc> {
    fn visit_stat_block(&mut self, node: &AstStatBlock) -> bool {
        self.visit_ast_stat_block(node)
    }

    fn visit_stat_repeat(&mut self, node: &AstStatRepeat) -> bool {
        self.visit_ast_stat_repeat(node)
    }

    fn visit_stat_for(&mut self, node: &AstStatFor) -> bool {
        self.visit_ast_stat_for(node)
    }

    fn visit_stat_for_in(&mut self, node: &AstStatForIn) -> bool {
        self.visit_ast_stat_for_in(node)
    }

    fn visit_stat_local_function(&mut self, node: &AstStatLocalFunction) -> bool {
        self.visit_ast_stat_local_function(node)
    }

    fn visit_expr_function(&mut self, node: &AstExprFunction) -> bool {
        self.visit_ast_expr_function(node)
    }

    fn visit_expr_local(&mut self, node: &AstExprLocal) -> bool {
        self.visit_ast_expr_local(node)
    }

    fn visit_stat_local(&mut self, node: &AstStatLocal) -> bool {
        self.visit_ast_stat_local(node)
    }

    fn visit_expr_index_expr(&mut self, node: &AstExprIndexExpr) -> bool {
        self.visit_ast_expr_index_expr(node)
    }

    fn visit_expr_index_name(&mut self, node: &AstExprIndexName) -> bool {
        self.visit_ast_expr_index_name(node)
    }

    fn visit_expr_unary(&mut self, node: &AstExprUnary) -> bool {
        self.visit_ast_expr_unary(node)
    }

    fn visit_expr_binary(&mut self, node: &AstExprBinary) -> bool {
        self.visit_ast_expr_binary(node)
    }

    fn visit_expr_group(&mut self, node: &AstExprGroup) -> bool {
        self.visit_ast_expr_group(node)
    }

    fn visit_expr_type_assertion(&mut self, node: &AstExprTypeAssertion) -> bool {
        self.visit_ast_expr_type_assertion(node)
    }

    fn visit_expr_constant_bool(&mut self, node: &AstExprConstantBool) -> bool {
        self.visit_ast_expr_constant_bool(node)
    }

    fn visit_expr_constant_number(&mut self, node: &AstExprConstantNumber) -> bool {
        self.visit_ast_expr_constant_number(node)
    }

    fn visit_expr_constant_integer(&mut self, node: &AstExprConstantInteger) -> bool {
        self.visit_ast_expr_constant_integer(node)
    }

    fn visit_expr_constant_string(&mut self, node: &AstExprConstantString) -> bool {
        self.visit_ast_expr_constant_string(node)
    }

    fn visit_expr_interp_string(&mut self, node: &AstExprInterpString) -> bool {
        self.visit_ast_expr_interp_string(node)
    }

    fn visit_expr_if_else(&mut self, node: &AstExprIfElse) -> bool {
        self.visit_ast_expr_if_else(node)
    }

    fn visit_expr_call(&mut self, node: &AstExprCall) -> bool {
        self.visit_ast_expr_call(node)
    }
}
