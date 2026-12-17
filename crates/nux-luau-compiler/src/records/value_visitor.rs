use core::mem;

use nux_luau_ast::arena::{AstArena, ExprId, FuncId, LocalId};
use nux_luau_ast::records::ast_expr::{AstExprKind, AstExprNode};
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_stat::AstStatNode;
use nux_luau_ast::records::ast_stat_assign::AstStatAssign;
use nux_luau_ast::records::ast_stat_class::AstStatClass;
use nux_luau_ast::records::ast_stat_compound_assign::AstStatCompoundAssign;
use nux_luau_ast::records::ast_stat_function::AstStatFunction;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_ast::records::ast_stat_local_function::AstStatLocalFunction;

use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

use crate::enums::global::Global;
use crate::records::variable::{VarInit, Variable};

#[derive(Debug)]
pub struct ValueVisitor<'a> {
    pub(crate) arena: &'a AstArena,
    pub(crate) globals: DenseHashMap<AstName, Global>,
    pub(crate) variables: DenseHashMap<LocalId, Variable>,
    pub(crate) class_locals: DenseHashMap<AstName, LocalId>,
    pub(crate) exported_functions: Option<&'a mut DenseHashSet<LocalId>>,
    pub(crate) exported_variables: Option<&'a mut alloc::vec::Vec<LocalId>>,
}

impl<'a> ValueVisitor<'a> {
    #[allow(clippy::self_named_constructors)]
    pub fn value_visitor(
        arena: &'a AstArena,
        globals: &mut DenseHashMap<AstName, Global>,
        variables: &mut DenseHashMap<LocalId, Variable>,
        class_locals: &mut DenseHashMap<AstName, LocalId>,
    ) -> Self {
        let globals_owned = mem::replace(globals, DenseHashMap::new(AstName::new()));
        let variables_owned = mem::replace(variables, DenseHashMap::new(LocalId::NONE));
        let class_locals_owned = mem::replace(class_locals, DenseHashMap::new(AstName::new()));
        ValueVisitor {
            arena,
            globals: globals_owned,
            variables: variables_owned,
            class_locals: class_locals_owned,
            exported_functions: None,
            exported_variables: None,
        }
    }

    pub fn value_visitor_with_exports(
        arena: &'a AstArena,
        globals: &mut DenseHashMap<AstName, Global>,
        variables: &mut DenseHashMap<LocalId, Variable>,
        class_locals: &mut DenseHashMap<AstName, LocalId>,
        exported_functions: &'a mut DenseHashSet<LocalId>,
        exported_variables: &'a mut alloc::vec::Vec<LocalId>,
    ) -> Self {
        let mut visitor = Self::value_visitor(arena, globals, variables, class_locals);
        visitor.exported_functions = Some(exported_functions);
        visitor.exported_variables = Some(exported_variables);
        visitor
    }

    pub fn assign(&mut self, var: ExprId) {
        let Some(node) = self.arena.expr(var) else {
            return;
        };

        match node.kind {
            AstExprKind::Local(local) => {
                // C++ `variables[lv->local].written = true`: operator[] creates the entry
                // if it doesn't exist, so use get_or_insert (find_mut would miss new keys,
                // e.g. a numeric for-loop variable assigned inside its body).
                if let Some(v) = self.variables.get_or_insert(local.local) {
                    v.written = true;
                }
            }
            AstExprKind::Global(global) => {
                // C++ `globals[gv->name] = Global::Written`: operator[] overwrites; try_insert
                // would leave an existing Default entry unchanged.
                self.globals.set(global.name, Global::Written);
            }
            _ => {
                // C++ `var->visit(this)`: track assignments inside complex lvalues such as
                // `t[function() t = nil end] = 5` by dispatching through the node walker.
                let arena = self.arena;
                nux_luau_ast::visit::ast_expr_visit(arena, var, self);
            }
        }
    }

    pub fn visit_ast_stat_local(&mut self, node: &AstStatLocal) -> bool {
        let vars = self.arena.locals(node.vars);
        let values = self.arena.exprs(node.values);

        // C++ `variables[vars[i]].init = values[i]`: operator[] creates the entry if
        // absent (default written/constant), but only overwrites `.init` if it exists.
        for (&var_id, &init_id) in vars.iter().zip(values.iter()) {
            if let Some(var) = self.variables.get_or_insert(var_id) {
                var.init = VarInit::from_expr(init_id);
            }
        }

        for &var_id in vars.get(values.len()..).unwrap_or(&[]) {
            if let Some(var) = self.variables.get_or_insert(var_id) {
                var.init = VarInit::None;
            }
        }

        if nux_luau_common::FFlag::LuauOptimizeExportTable.get() {
            if let Some(exported_variables) = self.exported_variables.as_deref_mut() {
                for &local_id in vars {
                    if self.arena.local(local_id).is_some_and(|l| l.is_exported) {
                        exported_variables.push(local_id);
                    }
                }
            }
        }

        true
    }

    /// `ValueVisitor::visit(AstStatAssign*)` — mark every assignment target written,
    /// then recurse into the value expressions (so nested assignments like
    /// `t[function() t = nil end] = 5` are tracked). Returns false: traversal of the
    /// children is performed here, not by the generic walker.
    pub fn visit_ast_stat_assign(&mut self, node: &AstStatAssign) -> bool {
        let arena = self.arena;
        for &var in arena.exprs(node.vars) {
            self.assign(var);
        }
        for &value in arena.exprs(node.values) {
            nux_luau_ast::visit::ast_expr_visit(arena, value, self);
        }

        false
    }

    /// `ValueVisitor::visit(AstStatCompoundAssign*)` — mark the compound-assignment
    /// target written, then recurse into the value expression. Returns false: the
    /// children are traversed here, not by the generic walker.
    pub fn visit_ast_stat_compound_assign(&mut self, node: &AstStatCompoundAssign) -> bool {
        self.assign(node.var);
        let arena = self.arena;
        nux_luau_ast::visit::ast_expr_visit(arena, node.value, self);

        false
    }

    pub fn visit_ast_stat_local_function(&mut self, node: &AstStatLocalFunction) -> bool {
        if let Some(var) = self.variables.get_or_insert(node.name) {
            var.init = VarInit::from_func(node.func);
        }

        if nux_luau_common::FFlag::LuauOptimizeExportTable.get() {
            if let (Some(exported_functions), Some(exported_variables)) = (
                self.exported_functions.as_deref_mut(),
                self.exported_variables.as_deref_mut(),
            ) {
                if self.arena.local(node.name).is_some_and(|l| l.is_exported) {
                    exported_functions.insert(node.name);
                    exported_variables.push(node.name);
                }
            }
        }

        true
    }

    pub fn visit_ast_stat_function(&mut self, node: &AstStatFunction) -> bool {
        self.assign(node.name);
        let arena = self.arena;
        nux_luau_ast::visit::ast_func_visit(arena, node.func, self);
        false
    }

    pub fn visit_ast_expr_function(&mut self, node: &AstExprFunction) -> bool {
        // C++ `variables[arg].init = nullptr`: operator[] overwrites `.init` for an
        // existing entry (try_insert would leave it unchanged).
        for &arg in self.arena.locals(node.args) {
            if arg.is_some() {
                if let Some(var) = self.variables.get_or_insert(arg) {
                    var.init = VarInit::None;
                }
            }
        }

        true
    }

    pub fn visit_ast_stat_class(&mut self, decl: &AstStatClass) -> bool {
        if !nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
            return false;
        }

        let local = decl.name;
        if let Some(local_name) = self.arena.local(local).map(|l| l.name) {
            self.class_locals.set(local_name, local);
        }
        if let Some(var) = self.variables.get_or_insert(local) {
            var.written = true;
        }

        true
    }
}

impl nux_luau_ast::records::ast_visitor::AstVisitor for ValueVisitor<'_> {
    fn visit_stat_local(&mut self, _node: &AstStatNode, stat: &AstStatLocal) -> bool {
        self.visit_ast_stat_local(stat)
    }

    fn visit_stat_assign(&mut self, _node: &AstStatNode, stat: &AstStatAssign) -> bool {
        self.visit_ast_stat_assign(stat)
    }

    fn visit_stat_compound_assign(
        &mut self,
        _node: &AstStatNode,
        stat: &AstStatCompoundAssign,
    ) -> bool {
        self.visit_ast_stat_compound_assign(stat)
    }

    fn visit_stat_local_function(
        &mut self,
        _node: &AstStatNode,
        stat: &AstStatLocalFunction,
    ) -> bool {
        self.visit_ast_stat_local_function(stat)
    }

    fn visit_stat_function(&mut self, _node: &AstStatNode, stat: &AstStatFunction) -> bool {
        self.visit_ast_stat_function(stat)
    }

    fn visit_stat_class(&mut self, _node: &AstStatNode, stat: &AstStatClass) -> bool {
        self.visit_ast_stat_class(stat)
    }

    fn visit_expr_function(
        &mut self,
        _id: ExprId,
        _func_id: FuncId,
        _node: &AstExprNode,
        func: &AstExprFunction,
    ) -> bool {
        self.visit_ast_expr_function(func)
    }
}
