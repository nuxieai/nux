use core::mem;
use core::ptr;

use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat_assign::AstStatAssign;
use nux_luau_ast::records::ast_stat_class::AstStatClass;
use nux_luau_ast::records::ast_stat_compound_assign::AstStatCompoundAssign;
use nux_luau_ast::records::ast_stat_function::AstStatFunction;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_ast::records::ast_stat_local_function::AstStatLocalFunction;
use nux_luau_ast::rtti::ast_node_as;

use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

use crate::enums::global::Global;
use crate::records::variable::Variable;

#[derive(Debug, Clone)]
pub struct ValueVisitor {
    pub(crate) globals: DenseHashMap<AstName, Global>,
    pub(crate) variables: DenseHashMap<*mut AstLocal, Variable>,
    pub(crate) class_locals: DenseHashMap<AstName, *mut AstLocal>,
    pub(crate) exported_functions: *mut DenseHashSet<*mut AstLocal>,
    pub(crate) exported_variables: *mut alloc::vec::Vec<*mut AstLocal>,
}

impl ValueVisitor {
    #[allow(clippy::self_named_constructors)]
    pub fn value_visitor(
        globals: &mut DenseHashMap<AstName, Global>,
        variables: &mut DenseHashMap<*mut AstLocal, Variable>,
        class_locals: &mut DenseHashMap<AstName, *mut AstLocal>,
    ) -> Self {
        let globals_owned = mem::replace(globals, DenseHashMap::new(AstName::new()));
        let variables_owned = mem::replace(variables, DenseHashMap::new(ptr::null_mut()));
        let class_locals_owned = mem::replace(class_locals, DenseHashMap::new(AstName::new()));
        ValueVisitor {
            globals: globals_owned,
            variables: variables_owned,
            class_locals: class_locals_owned,
            exported_functions: core::ptr::null_mut(),
            exported_variables: core::ptr::null_mut(),
        }
    }

    pub fn value_visitor_with_exports(
        globals: &mut DenseHashMap<AstName, Global>,
        variables: &mut DenseHashMap<*mut AstLocal, Variable>,
        class_locals: &mut DenseHashMap<AstName, *mut AstLocal>,
        exported_functions: &mut DenseHashSet<*mut AstLocal>,
        exported_variables: &mut alloc::vec::Vec<*mut AstLocal>,
    ) -> Self {
        let mut visitor = Self::value_visitor(globals, variables, class_locals);
        visitor.exported_functions = exported_functions;
        visitor.exported_variables = exported_variables;
        visitor
    }

    pub fn assign(&mut self, var: *mut AstExpr) {
        if var.is_null() {
            return;
        }

        let var_ptr = var as *mut AstNode;

        let local = unsafe { ast_node_as::<AstExprLocal>(var_ptr) };
        if !local.is_null() {
            let local_ptr = unsafe { (*local).local };
            // C++ `variables[lv->local].written = true`: operator[] creates the entry
            // if it doesn't exist, so use get_or_insert (find_mut would miss new keys,
            // e.g. a numeric for-loop variable assigned inside its body).
            if let Some(var) = self.variables.get_or_insert(local_ptr) {
                var.written = true;
            }
            return;
        }

        let global = unsafe { ast_node_as::<AstExprGlobal>(var_ptr) };
        if !global.is_null() {
            let name = unsafe { (*global).name };
            // C++ `globals[gv->name] = Global::Written`: operator[] overwrites; try_insert
            // would leave an existing Default entry unchanged.
            self.globals.set(name, Global::Written);
            return;
        }

        // C++ `var->visit(this)`: track assignments inside complex lvalues such as
        // `t[function() t = nil end] = 5` by dispatching through the node walker.
        unsafe { nux_luau_ast::visit::ast_expr_visit(var, self) };
    }

    pub fn visit_ast_stat_local(&mut self, node: &AstStatLocal) -> bool {
        let vars = node.vars.as_slice();
        let values = node.values.as_slice();

        // C++ `variables[vars[i]].init = values[i]`: operator[] creates the entry if
        // absent (default written/constant), but only overwrites `.init` if it exists.
        for (&var_ptr, &init_ptr) in vars.iter().zip(values.iter()) {
            if let Some(var) = self.variables.get_or_insert(var_ptr) {
                var.init = init_ptr;
            }
        }

        for &var_ptr in vars.get(values.len()..).unwrap_or(&[]) {
            if let Some(var) = self.variables.get_or_insert(var_ptr) {
                var.init = core::ptr::null_mut();
            }
        }

        if nux_luau_common::FFlag::LuauOptimizeExportTable.get()
            && !self.exported_variables.is_null()
        {
            unsafe {
                for &local in vars {
                    if (*local).is_exported {
                        (*self.exported_variables).push(local);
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
        for &var in node.vars.as_slice() {
            self.assign(var);
        }
        for &value in node.values.as_slice() {
            unsafe { nux_luau_ast::visit::ast_expr_visit(value, self) };
        }

        false
    }

    /// `ValueVisitor::visit(AstStatCompoundAssign*)` — mark the compound-assignment
    /// target written, then recurse into the value expression. Returns false: the
    /// children are traversed here, not by the generic walker.
    pub fn visit_ast_stat_compound_assign(&mut self, node: &AstStatCompoundAssign) -> bool {
        self.assign(node.var);
        unsafe { nux_luau_ast::visit::ast_expr_visit(node.value, self) };

        false
    }

    pub fn visit_ast_stat_local_function(&mut self, node: &AstStatLocalFunction) -> bool {
        if let Some(var) = self.variables.get_or_insert(node.name as *mut _) {
            var.init = node.func as *mut _;
        }

        if nux_luau_common::FFlag::LuauOptimizeExportTable.get()
            && !self.exported_functions.is_null()
        {
            unsafe {
                if (*node.name).is_exported {
                    (*self.exported_functions).insert(node.name);
                    (*self.exported_variables).push(node.name);
                }
            }
        }

        true
    }

    pub fn visit_ast_stat_function(&mut self, node: &AstStatFunction) -> bool {
        self.assign(node.name);
        // C++ `node->func->visit(this)` is the AST node's dispatch — it runs the
        // visit_expr_function callback (registers args) AND recurses into the
        // function body. Calling the bare callback skipped the body, so no local
        // declared inside the function was ever tracked (recordValue then panicked).
        unsafe { nux_luau_ast::visit::ast_expr_visit(node.func as *mut AstExpr, self) };
        false
    }

    pub fn visit_ast_expr_function(&mut self, node: &AstExprFunction) -> bool {
        // C++ `variables[arg].init = nullptr`: operator[] overwrites `.init` for an
        // existing entry (try_insert would leave it unchanged).
        for &arg in node.args.as_slice() {
            if !arg.is_null() {
                if let Some(var) = self.variables.get_or_insert(arg) {
                    var.init = core::ptr::null_mut();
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
        let local_name = unsafe { (*local).name };
        self.class_locals.set(local_name, local);
        if let Some(var) = self.variables.get_or_insert(local) {
            var.written = true;
        }

        true
    }
}

// Wire the generic `AstVisitor` dispatch (used by `var->visit(this)` /
// `dispatch_node`) to the concrete `visit_ast_*` overloads. Only the statements
// the C++ `ValueVisitor` overrides are listed; everything else uses the trait's
// default (recurse) behavior.
impl nux_luau_ast::records::ast_visitor::AstVisitor for ValueVisitor {
    fn visit_stat_local(&mut self, node: &AstStatLocal) -> bool {
        self.visit_ast_stat_local(node)
    }

    fn visit_stat_assign(&mut self, node: &AstStatAssign) -> bool {
        self.visit_ast_stat_assign(node)
    }

    fn visit_stat_compound_assign(&mut self, node: &AstStatCompoundAssign) -> bool {
        self.visit_ast_stat_compound_assign(node)
    }

    fn visit_stat_local_function(&mut self, node: &AstStatLocalFunction) -> bool {
        self.visit_ast_stat_local_function(node)
    }

    fn visit_stat_function(&mut self, node: &AstStatFunction) -> bool {
        self.visit_ast_stat_function(node)
    }

    fn visit_stat_class(&mut self, node: &AstStatClass) -> bool {
        self.visit_ast_stat_class(node)
    }

    fn visit_expr_function(&mut self, node: &AstExprFunction) -> bool {
        self.visit_ast_expr_function(node)
    }
}
