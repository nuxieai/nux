//! Source: `Compiler/src/ConstantFolding.cpp:944-1396`

use crate::enums::table_constant_kind::TableConstantKind;
use crate::enums::type_constant_folding::Type;
use crate::records::compile_error::CompileError;
use crate::records::compile_options::with_c_str_bytes;
use crate::records::constant::{CompileConstantSlot, ConstStringPool, Constant, ConstantData};
use crate::records::variable::Variable;
use crate::type_aliases::expr_constant_change_log::ExprConstantChangeLog;
use crate::type_aliases::library_member_constant_callback::LibraryMemberConstantCallback;
use crate::type_aliases::local_constant_change_log::LocalConstantChangeLog;
use alloc::string::String;
use alloc::vec::Vec;
use nux_luau_ast::arena::{AstArena, LocalId};
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_visitor::AstVisitor;
use nux_luau_ast::records::location::Location;
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

#[derive(Debug)]
pub(crate) struct ConstantVisitor<'a, 'pool> {
    pub(crate) arena: &'a AstArena,
    pub(crate) constants: &'a mut DenseHashMap<*mut AstExpr, Constant>,
    pub(crate) variables: &'a mut DenseHashMap<LocalId, Variable>,
    pub(crate) locals: &'a mut DenseHashMap<LocalId, Constant>,
    pub(crate) const_strings: &'a mut ConstStringPool<'pool>,
    pub(crate) builtins: Option<&'a DenseHashMap<*mut AstExprCall, i32>>,
    pub(crate) fold_library_k: &'a DenseHashSet<AstName>,
    pub(crate) vector_double_precision: bool,
    pub(crate) library_member_constant_cb: LibraryMemberConstantCallback,
    pub(crate) string_table: &'a mut AstNameTable,
    pub(crate) constant_tables: Vec<DenseHashMap<AstName, Constant>>,
    pub(crate) was_empty: bool,
    pub(crate) builtin_args: Vec<Constant>,
    pub(crate) constant_table_locals: &'a DenseHashMap<LocalId, TableConstantKind>,
    pub(crate) table_locals: DenseHashMap<LocalId, Constant>,
    pub(crate) expr_change_log: Option<&'a mut ExprConstantChangeLog>,
    pub(crate) local_change_log: Option<&'a mut LocalConstantChangeLog>,
    pub(crate) error: Option<CompileError>,
}

impl<'a, 'pool> ConstantVisitor<'a, 'pool> {
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::self_named_constructors)]
    pub(crate) fn constant_visitor(
        arena: &'a AstArena,
        constants: &'a mut DenseHashMap<*mut AstExpr, Constant>,
        variables: &'a mut DenseHashMap<LocalId, Variable>,
        locals: &'a mut DenseHashMap<LocalId, Constant>,
        const_strings: &'a mut ConstStringPool<'pool>,
        builtins: Option<&'a DenseHashMap<*mut AstExprCall, i32>>,
        fold_library_k: &'a DenseHashSet<AstName>,
        vector_double_precision: bool,
        library_member_constant_cb: LibraryMemberConstantCallback,
        string_table: &'a mut AstNameTable,
        constant_table_locals: &'a DenseHashMap<LocalId, TableConstantKind>,
        expr_change_log: Option<&'a mut ExprConstantChangeLog>,
        local_change_log: Option<&'a mut LocalConstantChangeLog>,
    ) -> Self {
        let constant_tables = Vec::with_capacity(16);
        let table_locals = DenseHashMap::new(LocalId::NONE);
        let was_empty = constants.empty() && locals.empty();

        Self {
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
            constant_tables,
            was_empty,
            builtin_args: Vec::new(),
            constant_table_locals,
            table_locals,
            expr_change_log,
            local_change_log,
            error: None,
        }
    }

    fn analyze(&mut self, node: *mut AstExpr) -> Constant {
        let mut result = Constant::default();
        if node.is_null() || self.error.is_some() {
            return result;
        }
        let ast_node = node as *mut AstNode;

        if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<nux_luau_ast::records::ast_expr_group::AstExprGroup>(
                ast_node,
            )
            .as_ref()
        } {
            result = self.analyze(expr.expr);
        } else if nux_luau_ast::rtti::ast_node_is::<
            nux_luau_ast::records::ast_expr_constant_nil::AstExprConstantNil,
        >(ast_node)
        {
            result.r#type = Type::Type_Nil;
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<
                nux_luau_ast::records::ast_expr_constant_bool::AstExprConstantBool,
            >(ast_node)
            .as_ref()
        } {
            result.r#type = Type::Type_Boolean;
            result.data = ConstantData::Boolean(expr.value);
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<
                nux_luau_ast::records::ast_expr_constant_number::AstExprConstantNumber,
            >(ast_node)
            .as_ref()
        } {
            result.r#type = Type::Type_Number;
            result.data = ConstantData::Number(expr.value);
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<
                nux_luau_ast::records::ast_expr_constant_integer::AstExprConstantInteger,
            >(ast_node)
            .as_ref()
        } {
            result.r#type = Type::Type_Integer;
            result.data = ConstantData::Integer64(expr.value);
        } else if let Some(bytes) = unsafe {
            // SAFETY: `ConstantVisitor` and `fold_constants` are crate-private
            // and only invoked during `compile_or_throw_inner`, where the
            // parser's AST arena outlives `Compiler::const_strings` (`'pool`).
            nux_luau_ast::rtti::ast_node_as::<
                nux_luau_ast::records::ast_expr_constant_string::AstExprConstantString,
            >(ast_node)
            .as_ref()
            .map(|expr| {
                if expr.value.is_empty() || expr.value.data.is_null() {
                    &[][..]
                } else {
                    core::slice::from_raw_parts::<'pool, u8>(
                        expr.value.data.cast::<u8>(),
                        expr.value.size,
                    )
                }
            })
        } {
            // Reuse the existing entry when re-folding an unrolled loop or
            // inlined body instead of appending a duplicate borrowed slice.
            if let Some(&existing) = self.constants.find(&node) {
                if existing.r#type == Type::Type_String {
                    result = existing;
                }
            }
            if result.r#type == Type::Type_Unknown {
                if let Some(id) = self.const_strings.push_borrowed(bytes) {
                    result.r#type = Type::Type_String;
                    result.data = ConstantData::String(id);
                }
            }
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<nux_luau_ast::records::ast_expr_local::AstExprLocal>(
                ast_node,
            )
            .as_ref()
        } {
            if let Some(l) = self.locals.find(&expr.local) {
                result = *l;
            } else if let Some(l) = self.table_locals.find(&expr.local) {
                result = *l;
            }
        } else if nux_luau_ast::rtti::ast_node_is::<
            nux_luau_ast::records::ast_expr_global::AstExprGlobal,
        >(ast_node)
            || nux_luau_ast::rtti::ast_node_is::<
                nux_luau_ast::records::ast_expr_varargs::AstExprVarargs,
            >(ast_node)
        {
            // nope
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprCall>(ast_node).as_ref() }
        {
            self.analyze(expr.func);

            let expr_ptr = expr as *const AstExprCall as *mut AstExprCall;
            let bfid = self.builtins.and_then(|b| b.find(&expr_ptr).copied());
            let args = expr.args.as_slice();

            if let Some(bfid_val) = bfid.filter(|&v| v != 0) {
                let offset = self.builtin_args.len();
                let mut can_fold = true;

                self.builtin_args.reserve(args.len());

                for &arg in args {
                    let ac = self.analyze(arg);

                    if ac.r#type == Type::Type_Unknown || ac.r#type == Type::Type_Table {
                        can_fold = false;
                    } else {
                        self.builtin_args.push(ac);
                    }
                }

                if can_fold {
                    nux_luau_common::LUAU_ASSERT!(
                        self.builtin_args.len() == offset.saturating_add(args.len())
                    );
                    if let Some(arg_slice) = self.builtin_args.get(offset..) {
                        result = crate::functions::fold_builtin::fold_builtin(
                            self.const_strings,
                            bfid_val,
                            arg_slice,
                            self.vector_double_precision,
                        );
                    }
                }

                self.builtin_args.resize(offset, Constant::default());
            } else {
                for &arg in args {
                    self.analyze(arg);
                }
            }
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<
                nux_luau_ast::records::ast_expr_index_name::AstExprIndexName,
            >(ast_node)
            .as_ref()
        } {
            let value = self.analyze(expr.expr);
            if value.r#type == Type::Type_Table {
                let table_index = value.data.as_table();
                nux_luau_common::LUAU_ASSERT!(table_index < self.constant_tables.len());
                if let Some(props) = self.constant_tables.get(table_index) {
                    if let Some(prop) = props.find(&expr.index) {
                        result = *prop;
                    }
                }
            } else if value.r#type == Type::Type_Vectorf {
                let [vx, vy, vz, _] = value.data.as_vectorf();
                match self.string_table.as_bytes(expr.index) {
                    b"x" | b"X" => {
                        result.r#type = Type::Type_Number;
                        result.data = ConstantData::Number(vx as f64);
                    }
                    b"y" | b"Y" => {
                        result.r#type = Type::Type_Number;
                        result.data = ConstantData::Number(vy as f64);
                    }
                    b"z" | b"Z" => {
                        result.r#type = Type::Type_Number;
                        result.data = ConstantData::Number(vz as f64);
                    }
                    _ => {}
                }

                // Do not handle 'w' component because it isn't known if the runtime will be configured in 3-wide or 4-wide mode
                // In 3-wide, access to 'w' will call unspecified metamethod or fail
            } else if value.r#type == Type::Type_Vectord {
                let [vx, vy, vz, _] = value.data.as_vectord();
                match self.string_table.as_bytes(expr.index) {
                    b"x" | b"X" => {
                        result.r#type = Type::Type_Number;
                        result.data = ConstantData::Number(vx);
                    }
                    b"y" | b"Y" => {
                        result.r#type = Type::Type_Number;
                        result.data = ConstantData::Number(vy);
                    }
                    b"z" | b"Z" => {
                        result.r#type = Type::Type_Number;
                        result.data = ConstantData::Number(vz);
                    }
                    _ => {}
                }

                // Do not handle 'w' component because it isn't known if the runtime will be configured in 3-wide or 4-wide mode
                // In 3-wide, access to 'w' will call unspecified metamethod or fail
            } else if !self.fold_library_k.empty() {
                if let Some(eg) = unsafe {
                    nux_luau_ast::rtti::ast_node_as::<
                        nux_luau_ast::records::ast_expr_global::AstExprGlobal,
                    >(expr.expr as *mut AstNode)
                    .as_ref()
                } {
                    if self.fold_library_k.contains(&eg.name) {
                        if self.string_table.eq_str(eg.name, "math") {
                            result = crate::functions::fold_builtin_math::fold_builtin_math(
                                self.string_table,
                                expr.index,
                            );
                        }

                        if let Some(cb) = self.library_member_constant_cb {
                            if result.r#type == Type::Type_Unknown {
                                let mut slot = CompileConstantSlot {
                                    constant: result,
                                    const_strings: self.const_strings,
                                };
                                let constant_ptr = (&mut slot
                                    as *mut CompileConstantSlot<'_, 'pool>)
                                    .cast::<crate::type_aliases::compile_constant::CompileConstant>(
                                    );
                                with_c_str_bytes(self.string_table.as_bytes(eg.name), |lib_ptr| {
                                    with_c_str_bytes(
                                        self.string_table.as_bytes(expr.index),
                                        |mem_ptr| unsafe { cb(lib_ptr, mem_ptr, constant_ptr) },
                                    );
                                });
                                result = slot.constant;

                                if matches!(result.data, ConstantData::StringLengthOverflow) {
                                    self.error.get_or_insert_with(|| {
                                        CompileError::new(
                                            Location::default(),
                                            String::from(
                                                "Exceeded custom string constant length limit",
                                            ),
                                        )
                                    });
                                    result = Constant::default();
                                } else if self.vector_double_precision
                                    && result.r#type == Type::Type_Vectorf
                                {
                                    let [v0, v1, v2, v3] = result.data.as_vectorf();
                                    result.r#type = Type::Type_Vectord;
                                    result.data = ConstantData::Vectord([
                                        v0 as f64, v1 as f64, v2 as f64, v3 as f64,
                                    ]);
                                } else if !self.vector_double_precision
                                    && result.r#type == Type::Type_Vectord
                                {
                                    let [v0, v1, v2, v3] = result.data.as_vectord();
                                    result.r#type = Type::Type_Vectorf;
                                    result.data = ConstantData::Vectorf([
                                        v0 as f32, v1 as f32, v2 as f32, v3 as f32,
                                    ]);
                                }
                            }
                        }
                    }
                }
            }
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<
                nux_luau_ast::records::ast_expr_index_expr::AstExprIndexExpr,
            >(ast_node)
            .as_ref()
        } {
            let index_val = self.analyze(expr.index);
            let table_val = self.analyze(expr.expr);

            if table_val.r#type == Type::Type_Table && index_val.r#type == Type::Type_String {
                let table_index = table_val.data.as_table();
                nux_luau_common::LUAU_ASSERT!(table_index < self.constant_tables.len());
                let index_bytes = self.const_strings.get(index_val.as_const_str());
                if !index_bytes.is_empty() {
                    if let Some(props) = self.constant_tables.get(table_index) {
                        let index_name = self.string_table.get_or_add_bytes(index_bytes);
                        if let Some(prop) = props.find(&index_name) {
                            result = *prop;
                        }
                    }
                }
            }
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<
                nux_luau_ast::records::ast_expr_function::AstExprFunction,
            >(ast_node)
            .as_ref()
        } {
            let arena = self.arena;
            nux_luau_ast::visit::ast_stat_block_visit(
                arena,
                expr.body,
                self as &mut dyn AstVisitor,
            );
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<nux_luau_ast::records::ast_expr_table::AstExprTable>(
                ast_node,
            )
            .as_ref()
        } {
            let mut props = DenseHashMap::new(AstName::new());
            let items = expr.items.as_slice();
            for item in items {
                let value_val = self.analyze(item.value);
                if self.error.is_some() {
                    return Constant::default();
                }

                if !item.key.is_null() {
                    let key_val = self.analyze(item.key);
                    if self.error.is_some() {
                        return Constant::default();
                    }

                    if key_val.r#type == Type::Type_String
                        && value_val.r#type != Type::Type_Unknown
                        && value_val.r#type != Type::Type_Table
                    {
                        let key_bytes = self.const_strings.get(key_val.as_const_str());
                        if !key_bytes.is_empty() {
                            let const_key = self.string_table.get_or_add_bytes(key_bytes);
                            props.try_insert(const_key, value_val);
                        }
                    }
                }
            }

            if props.size() == items.len() {
                result.r#type = Type::Type_Table;
                result.data = ConstantData::Table(self.constant_tables.len());
                self.constant_tables.push(props);
            }
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<nux_luau_ast::records::ast_expr_unary::AstExprUnary>(
                ast_node,
            )
            .as_ref()
        } {
            let arg = self.analyze(expr.expr);

            if arg.r#type != Type::Type_Unknown {
                crate::functions::fold_unary::fold_unary(&mut result, expr.op, &arg);
            }
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<nux_luau_ast::records::ast_expr_binary::AstExprBinary>(
                ast_node,
            )
            .as_ref()
        } {
            let la = self.analyze(expr.left);
            let ra = self.analyze(expr.right);
            if self.error.is_some() {
                return Constant::default();
            }

            if la.r#type != Type::Type_Unknown {
                crate::functions::fold_binary::fold_binary(
                    &mut result,
                    expr.op,
                    &la,
                    &ra,
                    self.const_strings,
                );
            }
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<
                nux_luau_ast::records::ast_expr_type_assertion::AstExprTypeAssertion,
            >(ast_node)
            .as_ref()
        } {
            result = self.analyze(expr.expr);
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<nux_luau_ast::records::ast_expr_if_else::AstExprIfElse>(
                ast_node,
            )
            .as_ref()
        } {
            let cond = self.analyze(expr.condition);
            let true_expr = self.analyze(expr.true_expr);
            let false_expr = self.analyze(expr.false_expr);
            if self.error.is_some() {
                return Constant::default();
            }

            if cond.r#type != Type::Type_Unknown {
                result = if cond.is_truthful() {
                    true_expr
                } else {
                    false_expr
                };
            }
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<
                nux_luau_ast::records::ast_expr_interp_string::AstExprInterpString,
            >(ast_node)
            .as_ref()
        } {
            // C++ analyzes EVERY sub-expression (no early break) so that constants
            // are recorded for all of them — including local references nested in
            // later, non-constant interpolations. A `break` here left those refs
            // unfolded; a constant local whose declaration is then elided
            // (areLocalsRedundant) would reach compile_expr with no register and
            // trip the upvalue assert.
            let mut only_constant_sub_expr = true;
            for &sub in expr.expressions.as_slice() {
                if self.analyze(sub).r#type != Type::Type_String {
                    only_constant_sub_expr = false;
                }
                if self.error.is_some() {
                    return Constant::default();
                }
            }

            if only_constant_sub_expr {
                crate::functions::fold_interp_string::fold_interp_string(
                    &mut result,
                    expr,
                    self.constants,
                    self.const_strings,
                );
            }
        } else if let Some(expr) = unsafe {
            nux_luau_ast::rtti::ast_node_as::<
                nux_luau_ast::records::ast_expr_instantiate::AstExprInstantiate,
            >(ast_node)
            .as_ref()
        } {
            result = self.analyze(expr.expr);
        } else {
            nux_luau_common::LUAU_ASSERT!(false, "Unknown expression type");
        }

        if self.error.is_some() {
            return Constant::default();
        }
        self.record_expr_constant(node, result);

        result
    }

    fn record_expr_constant(&mut self, key: *mut AstExpr, value: Constant) {
        if value.r#type == Type::Type_Table {
            // Table constants are recorded in a separate map
        } else if value.r#type != Type::Type_Unknown {
            self.log_expr_change(key, None);
            self.constants.set(key, value);
        } else if self.was_empty {
            // No need to clear out entries if we started with empty maps
        } else if let Some(old) = self.constants.find(&key).copied() {
            self.log_expr_change(key, Some(old));
            // C++ `old->type = Type_Unknown`: clear the STALE entry. try_insert is a no-op
            // when the key exists, so the stale constant survived across inline re-folds.
            self.constants.set(key, Constant::default());
        }
    }

    fn record_local_constant(&mut self, key: LocalId, value: Constant) {
        if value.r#type == Type::Type_Table {
            // Table constants are recorded in a separate map
        } else if value.r#type != Type::Type_Unknown {
            self.log_local_change(key, None);
            self.locals.set(key, value);
        } else if self.was_empty {
            // No need to clear out entries if we started with empty maps
        } else if let Some(old) = self.locals.find(&key).copied() {
            self.log_local_change(key, Some(old));
            self.locals.set(key, Constant::default());
        }
    }

    fn log_expr_change(&mut self, key: *mut AstExpr, existing: Option<Constant>) {
        if let Some(log) = self.expr_change_log.as_deref_mut() {
            let old = existing
                .or_else(|| self.constants.find(&key).copied())
                .unwrap_or_default();
            let was_absent = existing.is_none() && self.constants.find(&key).is_none();

            log.push(crate::records::expr_constant_change::ExprConstantChange {
                key,
                old_value: old,
                was_absent,
            });
        }
    }

    fn log_local_change(&mut self, key: LocalId, existing: Option<Constant>) {
        if let Some(log) = self.local_change_log.as_deref_mut() {
            let old = existing
                .or_else(|| self.locals.find(&key).copied())
                .unwrap_or_default();
            let was_absent = existing.is_none() && self.locals.find(&key).is_none();

            log.push(crate::records::local_constant_change::LocalConstantChange {
                key,
                old_value: old,
                was_absent,
            });
        }
    }

    fn record_value(&mut self, local: LocalId, value: Constant) {
        let Some(v) = self.variables.find_mut(&local) else {
            nux_luau_common::LUAU_ASSERT!(false, "local missing from variables map");
            return;
        };

        if !v.written {
            if value.r#type == Type::Type_Table {
                v.constant = false;
                self.table_locals.try_insert(local, value);
            } else {
                v.constant = value.r#type != Type::Type_Unknown;
                self.record_local_constant(local, value);
            }
        }
    }

    fn visit_stat_local(
        &mut self,
        node: &nux_luau_ast::records::ast_stat_local::AstStatLocal,
    ) -> bool {
        if self.error.is_some() {
            return false;
        }
        let vars = self.arena.locals(node.vars);
        let values = node.values.as_slice();

        for (&local, &rhs) in vars.iter().zip(values.iter()) {
            let arg = self.analyze(rhs);
            if self.error.is_some() {
                return false;
            }

            if arg.r#type == Type::Type_Table {
                let kind = self.constant_table_locals.find(&local);
                if matches!(kind, Some(&TableConstantKind::ConstantTable)) {
                    self.record_value(local, arg);
                } else {
                    self.record_value(local, Constant::default());
                }
            } else {
                self.record_value(local, arg);
            }
        }

        if vars.len() > values.len() {
            let mult_ret = values.last().copied().is_some_and(|l| {
                nux_luau_ast::rtti::ast_node_is::<AstExprCall>(l as *mut AstNode)
                    || nux_luau_ast::rtti::ast_node_is::<
                        nux_luau_ast::records::ast_expr_varargs::AstExprVarargs,
                    >(l as *mut AstNode)
            });

            if !mult_ret {
                for &local in vars.get(values.len()..).unwrap_or(&[]) {
                    let nil = Constant {
                        r#type: Type::Type_Nil,
                        data: Default::default(),
                    };
                    self.record_value(local, nil);
                }
            }
        } else {
            for &rhs in values.get(vars.len()..).unwrap_or(&[]) {
                self.analyze(rhs);
                if self.error.is_some() {
                    return false;
                }
            }
        }

        false
    }
}

macro_rules! constant_visitor_expr_hooks {
    ($($method:ident => $ty:path),* $(,)?) => {
        $(
            fn $method(&mut self, node: &$ty) -> bool {
                // Concrete-node reference retains provenance over the full concrete
                // `AstExpr*` struct (unlike `&node.base` in `visit_expr`), so
                // `analyze`'s read-only RTTI downcasts stay within provenance bounds.
                self.analyze(core::ptr::from_ref(node) as *mut AstExpr);
                false
            }
        )*
    };
}

impl AstVisitor for ConstantVisitor<'_, '_> {
    fn visit_node(&mut self, _node: &AstNode) -> bool {
        self.error.is_none()
    }

    fn visit_stat(&mut self, _node: &nux_luau_ast::records::ast_stat::AstStatNode) -> bool {
        self.error.is_none()
    }

    constant_visitor_expr_hooks!(
        visit_expr_group => nux_luau_ast::records::ast_expr_group::AstExprGroup,
        visit_expr_constant_nil => nux_luau_ast::records::ast_expr_constant_nil::AstExprConstantNil,
        visit_expr_constant_bool => nux_luau_ast::records::ast_expr_constant_bool::AstExprConstantBool,
        visit_expr_constant_number => nux_luau_ast::records::ast_expr_constant_number::AstExprConstantNumber,
        visit_expr_constant_integer => nux_luau_ast::records::ast_expr_constant_integer::AstExprConstantInteger,
        visit_expr_constant_string => nux_luau_ast::records::ast_expr_constant_string::AstExprConstantString,
        visit_expr_local => nux_luau_ast::records::ast_expr_local::AstExprLocal,
        visit_expr_global => nux_luau_ast::records::ast_expr_global::AstExprGlobal,
        visit_expr_varargs => nux_luau_ast::records::ast_expr_varargs::AstExprVarargs,
        visit_expr_call => AstExprCall,
        visit_expr_index_name => nux_luau_ast::records::ast_expr_index_name::AstExprIndexName,
        visit_expr_index_expr => nux_luau_ast::records::ast_expr_index_expr::AstExprIndexExpr,
        visit_expr_function => nux_luau_ast::records::ast_expr_function::AstExprFunction,
        visit_expr_table => nux_luau_ast::records::ast_expr_table::AstExprTable,
        visit_expr_unary => nux_luau_ast::records::ast_expr_unary::AstExprUnary,
        visit_expr_binary => nux_luau_ast::records::ast_expr_binary::AstExprBinary,
        visit_expr_type_assertion => nux_luau_ast::records::ast_expr_type_assertion::AstExprTypeAssertion,
        visit_expr_if_else => nux_luau_ast::records::ast_expr_if_else::AstExprIfElse,
        visit_expr_interp_string => nux_luau_ast::records::ast_expr_interp_string::AstExprInterpString,
        visit_expr_instantiate => nux_luau_ast::records::ast_expr_instantiate::AstExprInstantiate,
        visit_expr_error => nux_luau_ast::records::ast_expr_error::AstExprError,
    );

    fn visit_stat_local(
        &mut self,
        _node: &nux_luau_ast::records::ast_stat::AstStatNode,
        stat: &nux_luau_ast::records::ast_stat_local::AstStatLocal,
    ) -> bool {
        self.visit_stat_local(stat);
        false
    }
}
