//! Source: `Compiler/src/Types.cpp:253-951`

use crate::enums::global::Global;
use crate::functions::is_matching_global::is_matching_global;
use crate::functions::is_matching_global_member::is_matching_global_member;
use crate::records::builtin_ast_types::BuiltinAstTypes;
use crate::records::compile_options::HostVectorType;
use crate::type_aliases::library_member_type_callback::LibraryMemberTypeCallback;
use alloc::vec::Vec;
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
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_name::AstName;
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
    pub(crate) function_types: &'a mut DenseHashMap<*mut AstExprFunction, Vec<u8>>,
    pub(crate) local_types: &'a mut DenseHashMap<*mut AstLocal, LuauBytecodeType>,
    pub(crate) expr_types: &'a mut DenseHashMap<*mut AstExpr, LuauBytecodeType>,
    pub(crate) host_vector_type: HostVectorType,
    pub(crate) userdata_types: &'a DenseHashMap<AstName, u8>,
    pub(crate) builtin_types: &'a BuiltinAstTypes,
    pub(crate) builtin_calls: &'a DenseHashMap<*mut AstExprCall, i32>,
    pub(crate) globals: &'a DenseHashMap<AstName, Global>,
    pub(crate) library_member_type_cb: LibraryMemberTypeCallback,
    pub(crate) bytecode: &'a mut BytecodeBuilder<'enc>,

    pub(crate) type_aliases: DenseHashMap<AstName, *mut AstStatTypeAlias>,
    pub(crate) type_alias_stack: Vec<(AstName, *mut AstStatTypeAlias)>,
    pub(crate) resolved_locals: DenseHashMap<*mut AstLocal, *const AstType>,
    pub(crate) resolved_exprs: DenseHashMap<*mut AstExpr, *const AstType>,
    pub(crate) function_return_types: DenseHashMap<*mut AstLocal, *const AstType>,
}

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

    pub fn push_type_aliases(&mut self, block: *mut AstStatBlock) -> usize {
        let alias_stack_top = self.type_alias_stack.len();

        unsafe {
            let body = &(*block).body;

            for stat_ptr in body.as_slice() {
                let stat = &mut **stat_ptr;

                let stat_as_node = stat as *mut AstStat as *mut AstNode;

                if nux_luau_ast::rtti::ast_node_is::<AstStatTypeAlias>(&*stat_as_node) {
                    let alias_ptr = ast_node_as::<AstStatTypeAlias>(stat_as_node);
                    if alias_ptr.is_null() {
                        continue;
                    }

                    let alias_ref: &mut AstStatTypeAlias = &mut *alias_ptr;

                    let prev_alias =
                        if let Some(alias_ptr) = self.type_aliases.find(&alias_ref.name).copied() {
                            alias_ptr
                        } else {
                            core::ptr::null_mut()
                        };

                    self.type_alias_stack.push((alias_ref.name, prev_alias));

                    // C++ `prevAlias = alias` overwrites typeAliases[name]; try_insert was a
                    // no-op when a same-named alias already existed (a nested redefinition),
                    // leaving the outer alias in scope.
                    self.type_aliases.set(alias_ref.name, alias_ptr);
                }
            }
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

        unsafe {
            let type_ref = ast_node_as::<AstTypeReference>(&mut *(ty as *mut AstType as *mut _));
            if !type_ref.is_null() {
                let ref_node = &*type_ref;

                if ref_node.prefix.is_some() {
                    return ty;
                }

                let alias = if let Some(alias_ptr) = self.type_aliases.find(&ref_node.name).copied()
                {
                    alias_ptr
                } else {
                    core::ptr::null_mut()
                };

                if !alias.is_null() {
                    let alias_ref: &AstStatTypeAlias = &*alias;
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
            self.bytecode,
            &mut seen_aliases,
        );

        self.expr_types.set(expr, bty);
        bty
    }

    pub fn record_resolved_type_ast_local_ast_type(
        &mut self,
        local: *mut AstLocal,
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
            self.bytecode,
            &mut seen_aliases,
        );

        if bty != LBC_TYPE_ANY {
            self.local_types.set(local, bty);
        }

        bty
    }

    pub fn try_get_table_indexer(&self, expr: *mut AstExpr) -> *mut AstTableIndexer {
        unsafe {
            if let Some(type_ptr) = self.resolved_exprs.find(&expr) {
                if !(*type_ptr).is_null() {
                    let node_ptr = *type_ptr as *mut AstNode;
                    let table_ty = ast_node_as::<AstTypeTable>(node_ptr);
                    if !table_ty.is_null() {
                        return (*table_ty).indexer;
                    }
                }
            }
        }
        core::ptr::null_mut()
    }

    pub fn visit_ast_stat_block(&mut self, node: *mut AstStatBlock) -> bool {
        unsafe {
            if node.is_null() {
                return false;
            }

            let block = &mut *node;

            let alias_stack_top = self.push_type_aliases(node);

            for stat_ptr in block.body.as_slice() {
                let stat: &mut AstStat = &mut **stat_ptr;
                visit::ast_stat_visit(stat, self);
            }

            self.pop_type_aliases(alias_stack_top);
        }

        false
    }

    pub fn visit_ast_stat_repeat(&mut self, node: *mut AstStatRepeat) -> bool {
        unsafe {
            if node.is_null() {
                return false;
            }

            let repeat = &mut *node;

            let alias_stack_top = self.push_type_aliases(repeat.body);

            for stat_ptr in (*repeat.body).body.as_slice() {
                let stat: &mut AstStat = &mut **stat_ptr;
                visit::ast_stat_visit(stat, self);
            }

            if !repeat.condition.is_null() {
                visit::ast_expr_visit(repeat.condition, self);
            }

            self.pop_type_aliases(alias_stack_top);
        }

        false
    }

    pub fn visit_ast_stat_for(&mut self, node: *mut AstStatFor) -> bool {
        unsafe {
            if !node.is_null() {
                let n = &*node;
                let ty = &self.builtin_types.number_type as *const _ as *const AstType;
                self.record_resolved_type_ast_local_ast_type(n.var, ty);
            }
        }
        true
    }

    pub fn visit_ast_stat_for_in(&mut self, node: *mut AstStatForIn) -> bool {
        let Some(node_ref) = (unsafe { node.as_ref() }) else {
            return false;
        };

        let values = node_ref.values.as_slice();
        let vars = node_ref.vars.as_slice();

        for &expr_ptr in values {
            if !expr_ptr.is_null() {
                unsafe { visit::ast_expr_visit(expr_ptr, self) };
            }
        }

        // This is similar to how Compiler matches builtin iteration, but we also handle generalized iteration case
        if let ([var0, var1], [value_ptr]) = (vars, values) {
            let call = unsafe { ast_node_as::<AstExprCall>(*value_ptr as *mut AstNode) };
            if let Some(call_ref) = unsafe { call.as_ref() } {
                if let [arg] = *call_ref.args.as_slice() {
                    let func = call_ref.func;

                    if is_matching_global(self.globals, func, c"ipairs".as_ptr()) {
                        if let Some(indexer) = unsafe { self.try_get_table_indexer(arg).as_ref() } {
                            self.record_resolved_type_ast_local_ast_type(
                                *var0,
                                &self.builtin_types.number_type as *const _ as *const AstType,
                            );
                            self.record_resolved_type_ast_local_ast_type(
                                *var1,
                                indexer.result_type,
                            );
                        }
                    } else if is_matching_global(self.globals, func, c"pairs".as_ptr()) {
                        if let Some(indexer) = unsafe { self.try_get_table_indexer(arg).as_ref() } {
                            self.record_resolved_type_ast_local_ast_type(*var0, indexer.index_type);
                            self.record_resolved_type_ast_local_ast_type(
                                *var1,
                                indexer.result_type,
                            );
                        }
                    }
                } else if let Some(indexer) =
                    unsafe { self.try_get_table_indexer(*value_ptr).as_ref() }
                {
                    self.record_resolved_type_ast_local_ast_type(*var0, indexer.index_type);
                    self.record_resolved_type_ast_local_ast_type(*var1, indexer.result_type);
                }
            } else if let Some(indexer) = unsafe { self.try_get_table_indexer(*value_ptr).as_ref() }
            {
                self.record_resolved_type_ast_local_ast_type(*var0, indexer.index_type);
                self.record_resolved_type_ast_local_ast_type(*var1, indexer.result_type);
            }
        }

        for &var_ptr in vars {
            if let Some(var) = unsafe { var_ptr.as_ref() } {
                if !var.annotation.is_null() {
                    self.record_resolved_type_ast_local_ast_type(var_ptr, var.annotation);
                }
            }
        }

        if !node_ref.body.is_null() {
            unsafe {
                visit::ast_stat_visit(node_ref.body as *mut AstStat, self);
            }
        }

        false
    }

    pub fn visit_ast_stat_local_function(&mut self, node: *mut AstStatLocalFunction) -> bool {
        unsafe {
            if node.is_null() {
                return true;
            }

            let n = &*node;
            if !n.func.is_null() && !(*n.func).return_annotation.is_null() {
                let return_annotation = (*n.func).return_annotation;
                let type_pack =
                    ast_node_as::<AstTypePackExplicit>(return_annotation as *mut AstNode);

                if !type_pack.is_null() {
                    let type_list = &(*type_pack).type_list;
                    if let Some(&first_type) = type_list.types.as_slice().first() {
                        self.function_return_types.try_insert(n.name, first_type);
                    }
                }
            }
        }

        true // Let generic visitor step into all expressions
    }

    pub fn visit_ast_expr_function(&mut self, node: *mut AstExprFunction) -> bool {
        let type_str = crate::functions::get_function_type::get_function_type(
            node,
            &self.type_aliases,
            self.host_vector_type,
            self.userdata_types,
            &mut *self.bytecode,
        );
        if !type_str.is_empty() {
            self.function_types.set(node, type_str);
        }
        true
    }

    pub fn visit_ast_expr_local(&mut self, node: *mut AstExprLocal) -> bool {
        unsafe {
            if node.is_null() {
                return false;
            }

            let local = (*node).local;
            if local.is_null() {
                return false;
            }

            if !(*local).annotation.is_null() {
                let annotation = (*local).annotation;
                let ty =
                    self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, annotation);

                if ty != LBC_TYPE_ANY {
                    self.local_types.try_insert(local, ty);
                }
            } else if let Some(type_ptr) = self.resolved_locals.find(&local) {
                let ty =
                    self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, *type_ptr);
                self.local_types.try_insert(local, ty);
            }

            false
        }
    }

    pub fn visit_ast_stat_local(&mut self, node: *mut AstStatLocal) -> bool {
        unsafe {
            if node.is_null() {
                return false;
            }

            let node_ref = &*node;

            // Visit all value expressions
            for &expr_ptr in node_ref.values.as_slice() {
                if !expr_ptr.is_null() {
                    visit::ast_expr_visit(expr_ptr, self);
                }
            }

            // Propagate types from values to variables
            let vars = node_ref.vars.as_slice();
            let values = node_ref.values.as_slice();

            for (i, &var_ptr) in vars.iter().enumerate() {
                if var_ptr.is_null() {
                    continue;
                }

                let var = &*var_ptr;

                // Propagate from the value that's being assigned
                // This simple propagation doesn't handle type packs in tail position
                if var.annotation.is_null() {
                    if let Some(&value_ptr) = values.get(i) {
                        if !value_ptr.is_null() {
                            if let Some(&type_ptr) = self.resolved_exprs.find(&value_ptr) {
                                self.resolved_locals.try_insert(var_ptr, type_ptr);
                            }
                        }
                    }
                }
            }
        }

        false
    }

    pub fn visit_ast_expr_index_expr(&mut self, node: *mut AstExprIndexExpr) -> bool {
        unsafe {
            let expr = (*node).expr;
            let index = (*node).index;

            visit::ast_expr_visit(expr, self);
            visit::ast_expr_visit(index, self);

            if !self.try_get_table_indexer(expr).is_null() {
                let indexer = self.try_get_table_indexer(expr);
                let result_type = (*indexer).result_type;
                self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, result_type);
            }
        }

        false
    }

    pub fn visit_ast_expr_index_name(&mut self, node: *mut AstExprIndexName) -> bool {
        unsafe {
            if node.is_null() {
                return false;
            }

            let node_ref = &*node;

            visit::ast_expr_visit(node_ref.expr, self);

            if let Some(&type_ptr) = self.resolved_exprs.find(&node_ref.expr) {
                let table_ty_ptr = ast_node_as::<AstTypeTable>(type_ptr as *mut AstNode);

                if !table_ty_ptr.is_null() {
                    let table_ty = &*table_ty_ptr;
                    for i in 0..table_ty.props.size {
                        let prop = &*table_ty.props.data.add(i);
                        if prop.name.value == node_ref.index.value {
                            self.record_resolved_type_ast_expr_ast_type(
                                node as *mut _,
                                prop.r#type,
                            );
                            return false;
                        }
                    }
                }
            }

            if let Some(&type_bc) = self.expr_types.find(&node_ref.expr) {
                if type_bc == LBC_TYPE_VECTOR {
                    let index_ptr = node_ref.index.value;

                    let is_xyz = core::ffi::CStr::from_ptr(index_ptr).to_bytes() == b"X"
                        || core::ffi::CStr::from_ptr(index_ptr).to_bytes() == b"Y"
                        || core::ffi::CStr::from_ptr(index_ptr).to_bytes() == b"Z"
                        || core::ffi::CStr::from_ptr(index_ptr).to_bytes() == b"x"
                        || core::ffi::CStr::from_ptr(index_ptr).to_bytes() == b"y"
                        || core::ffi::CStr::from_ptr(index_ptr).to_bytes() == b"z";

                    if is_xyz {
                        self.record_resolved_type_ast_expr_ast_type(
                            node as *mut _,
                            &self.builtin_types.number_type as *const _ as *const AstType,
                        );
                        return false;
                    }
                }
            }

            if is_matching_global_member(self.globals, node, c"vector".as_ptr(), c"zero".as_ptr())
                || is_matching_global_member(
                    self.globals,
                    node,
                    c"vector".as_ptr(),
                    c"one".as_ptr(),
                )
            {
                self.record_resolved_type_ast_expr_ast_type(
                    node as *mut _,
                    &self.builtin_types.vector_type as *const _ as *const AstType,
                );
                return false;
            }

            if let Some(library_member_type_cb) = self.library_member_type_cb {
                let object_ptr = ast_node_as::<AstExprGlobal>(node_ref.expr as *mut AstNode);
                if !object_ptr.is_null() {
                    let object = &*object_ptr;
                    let raw_ty = library_member_type_cb(object.name.value, node_ref.index.value);
                    let ty = LuauBytecodeType(raw_ty as u16);

                    if ty != LBC_TYPE_ANY {
                        match ty {
                            LBC_TYPE_BOOLEAN => {
                                self.resolved_exprs.try_insert(
                                    node as *mut AstExpr,
                                    &self.builtin_types.boolean_type as *const _ as *const AstType,
                                );
                            }
                            LBC_TYPE_NUMBER => {
                                self.resolved_exprs.try_insert(
                                    node as *mut AstExpr,
                                    &self.builtin_types.number_type as *const _ as *const AstType,
                                );
                            }
                            LBC_TYPE_INTEGER => {
                                self.resolved_exprs.try_insert(
                                    node as *mut AstExpr,
                                    &self.builtin_types.integer_type as *const _ as *const AstType,
                                );
                            }
                            LBC_TYPE_STRING => {
                                self.resolved_exprs.try_insert(
                                    node as *mut AstExpr,
                                    &self.builtin_types.string_type as *const _ as *const AstType,
                                );
                            }
                            LBC_TYPE_VECTOR => {
                                self.resolved_exprs.try_insert(
                                    node as *mut AstExpr,
                                    &self.builtin_types.vector_type as *const _ as *const AstType,
                                );
                            }
                            _ => {}
                        }

                        self.expr_types.try_insert(node as *mut AstExpr, ty);
                        return false;
                    }
                }
            }

            false
        }
    }

    pub fn visit_ast_expr_unary(&mut self, node: *mut AstExprUnary) -> bool {
        unsafe {
            if node.is_null() {
                return false;
            }

            let node_ref = &*node;
            let expr = node_ref.expr;

            visit::ast_expr_visit(expr, self);

            match node_ref.op {
                AstExprUnaryOp::Not => {
                    self.record_resolved_type_ast_expr_ast_type(
                        node as *mut AstExpr,
                        &self.builtin_types.boolean_type as *const _ as *const AstType,
                    );
                }
                AstExprUnaryOp::Minus => {
                    let type_ptr = self.resolved_exprs.find(&expr);
                    let bc_type_ptr = self.expr_types.find(&expr);

                    if let (Some(&ty), Some(&bc_ty)) = (type_ptr, bc_type_ptr) {
                        if bc_ty == LBC_TYPE_VECTOR || bc_ty == LBC_TYPE_NUMBER {
                            self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, ty);
                        }
                    }
                }
                AstExprUnaryOp::Len => {
                    self.record_resolved_type_ast_expr_ast_type(
                        node as *mut AstExpr,
                        &self.builtin_types.number_type as *const _ as *const AstType,
                    );
                }
            }

            false
        }
    }

    pub fn visit_ast_expr_binary(&mut self, node: *mut AstExprBinary) -> bool {
        let Some(node_ref) = (unsafe { node.as_ref() }) else {
            return false;
        };

        let left = node_ref.left;
        let right = node_ref.right;

        unsafe {
            visit::ast_expr_visit(left, self);
            visit::ast_expr_visit(right, self);
        }

        let op = node_ref.op;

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
                node as *mut AstExpr,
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
            self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, left_type);
        } else if right_bc_type == LBC_TYPE_VECTOR {
            self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, right_type);
        }

        false
    }

    pub fn visit_ast_expr_group(&mut self, node: *mut AstExprGroup) -> bool {
        unsafe {
            let expr = (*node).expr;

            visit::ast_expr_visit(expr, self);

            if let Some(&ty_ptr) = self.resolved_exprs.find(&expr) {
                self.record_resolved_type_ast_expr_ast_type(node as *mut _, ty_ptr);
            }
        }

        false
    }

    pub fn visit_ast_expr_type_assertion(&mut self, node: *mut AstExprTypeAssertion) -> bool {
        unsafe {
            let node_ref = &*node;

            visit::ast_expr_visit(node_ref.expr, self);

            self.record_resolved_type_ast_expr_ast_type(
                node as *mut AstExpr,
                node_ref.annotation as *const _,
            );
        }

        false
    }

    pub fn visit_ast_expr_constant_bool(&mut self, node: *mut AstExprConstantBool) -> bool {
        self.record_resolved_type_ast_expr_ast_type(
            node as *mut _,
            &self.builtin_types.boolean_type as *const _ as *const AstType,
        );

        false
    }

    pub fn visit_ast_expr_constant_number(&mut self, node: *mut AstExprConstantNumber) -> bool {
        if node.is_null() {
            return false;
        }

        // builtin_types.number_type is an AstTypeReference (or similar wrapper).
        // The record_resolved_type_ast_expr_ast_type method expects *const AstType.
        // In Luau AST, AstTypeReference contains a base AstType at offset 0.
        let ty_ptr = &self.builtin_types.number_type as *const _ as *const AstType;

        self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, ty_ptr);

        false
    }

    pub fn visit_ast_expr_constant_integer(&mut self, node: *mut AstExprConstantInteger) -> bool {
        if node.is_null() {
            return false;
        }

        // Corresponds to: recordResolvedType(node, &builtinTypes.integerType);
        // builtin_types.integer_type is an AstTypeReference; we need to cast its address to the base AstType pointer.
        let integer_ty = &self.builtin_types.integer_type as *const _ as *const AstType;

        self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, integer_ty);

        false
    }

    pub fn visit_ast_expr_constant_string(&mut self, node: *mut AstExprConstantString) -> bool {
        if node.is_null() {
            return false;
        }

        self.record_resolved_type_ast_expr_ast_type(
            node as *mut _,
            &self.builtin_types.string_type as *const _ as *const AstType,
        );

        false
    }

    pub fn visit_ast_expr_interp_string(&mut self, node: *mut AstExprInterpString) -> bool {
        self.record_resolved_type_ast_expr_ast_type(
            node as *mut AstExpr,
            &self.builtin_types.string_type as *const _ as *const AstType,
        );
        false
    }

    pub fn visit_ast_expr_if_else(&mut self, node: *mut AstExprIfElse) -> bool {
        unsafe {
            if node.is_null() {
                return false;
            }

            let node_ref = &*node;

            visit::ast_expr_visit(node_ref.condition, self);
            visit::ast_expr_visit(node_ref.true_expr, self);
            visit::ast_expr_visit(node_ref.false_expr, self);

            let true_type_ptr = self.resolved_exprs.find(&node_ref.true_expr);
            let true_bc_type_ptr = self.expr_types.find(&node_ref.true_expr);
            let false_bc_type_ptr = self.expr_types.find(&node_ref.false_expr);

            if let (Some(&true_type), Some(&true_bc_type), Some(&false_bc_type)) =
                (true_type_ptr, true_bc_type_ptr, false_bc_type_ptr)
            {
                // Optimistic check that both expressions are of the same kind, as AstType* cannot be compared
                if true_bc_type == false_bc_type {
                    self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, true_type);
                }
            }
        }

        false
    }

    pub fn visit_ast_expr_call(&mut self, node: *mut AstExprCall) -> bool {
        unsafe {
            if node.is_null() {
                return true;
            }

            let node_ref = &*node;
            let builtin_calls_entry = self.builtin_calls.find(&node);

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
                            node as *mut AstExpr,
                            &self.builtin_types.number_type as *const _ as *const AstType,
                        );
                    }

                    LuauBuiltinFunction::LBF_TYPE
                    | LuauBuiltinFunction::LBF_STRING_CHAR
                    | LuauBuiltinFunction::LBF_TYPEOF
                    | LuauBuiltinFunction::LBF_STRING_SUB
                    | LuauBuiltinFunction::LBF_TOSTRING => {
                        self.record_resolved_type_ast_expr_ast_type(
                            node as *mut AstExpr,
                            &self.builtin_types.string_type as *const _ as *const AstType,
                        );
                    }

                    LuauBuiltinFunction::LBF_MATH_ISNAN
                    | LuauBuiltinFunction::LBF_MATH_ISINF
                    | LuauBuiltinFunction::LBF_MATH_ISFINITE
                    | LuauBuiltinFunction::LBF_RAWEQUAL => {
                        self.record_resolved_type_ast_expr_ast_type(
                            node as *mut AstExpr,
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
                            node as *mut AstExpr,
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
                            node as *mut AstExpr,
                            &self.builtin_types.integer_type as *const _ as *const AstType,
                        );
                    }

                    LuauBuiltinFunction::LBF_INTEGER_TONUMBER => {
                        if !nux_luau_common::FFlag::LuauIntegerFastcalls.get() {
                            return true;
                        }
                        self.record_resolved_type_ast_expr_ast_type(
                            node as *mut AstExpr,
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
                            node as *mut AstExpr,
                            &self.builtin_types.boolean_type as *const _ as *const AstType,
                        );
                    }
                }
            } else if !node_ref.func.is_null() {
                let local_ptr = ast_node_as::<AstExprLocal>(node_ref.func as *mut AstNode);
                if !local_ptr.is_null() {
                    let local = (*local_ptr).local;
                    if let Some(&type_ptr) = self.function_return_types.find(&local) {
                        self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, type_ptr);
                    }
                }
            }
        }

        true
    }
}

impl<'a, 'enc> AstVisitor for TypeMapVisitor<'a, 'enc> {
    fn visit_stat_block(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_block(node as *mut AstStatBlock)
    }

    fn visit_stat_repeat(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_repeat(node as *mut AstStatRepeat)
    }

    fn visit_stat_for(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_for(node as *mut AstStatFor)
    }

    fn visit_stat_for_in(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_for_in(node as *mut AstStatForIn)
    }

    fn visit_stat_local_function(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_local_function(node as *mut AstStatLocalFunction)
    }

    fn visit_expr_function(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_function(node as *mut AstExprFunction)
    }

    fn visit_expr_local(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_local(node as *mut AstExprLocal)
    }

    fn visit_stat_local(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_local(node as *mut AstStatLocal)
    }

    fn visit_expr_index_expr(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_index_expr(node as *mut AstExprIndexExpr)
    }

    fn visit_expr_index_name(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_index_name(node as *mut AstExprIndexName)
    }

    fn visit_expr_unary(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_unary(node as *mut AstExprUnary)
    }

    fn visit_expr_binary(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_binary(node as *mut AstExprBinary)
    }

    fn visit_expr_group(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_group(node as *mut AstExprGroup)
    }

    fn visit_expr_type_assertion(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_type_assertion(node as *mut AstExprTypeAssertion)
    }

    fn visit_expr_constant_bool(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_constant_bool(node as *mut AstExprConstantBool)
    }

    fn visit_expr_constant_number(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_constant_number(node as *mut AstExprConstantNumber)
    }

    fn visit_expr_constant_integer(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_constant_integer(node as *mut AstExprConstantInteger)
    }

    fn visit_expr_constant_string(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_constant_string(node as *mut AstExprConstantString)
    }

    fn visit_expr_interp_string(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_interp_string(node as *mut AstExprInterpString)
    }

    fn visit_expr_if_else(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_if_else(node as *mut AstExprIfElse)
    }

    fn visit_expr_call(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_call(node as *mut AstExprCall)
    }
}
