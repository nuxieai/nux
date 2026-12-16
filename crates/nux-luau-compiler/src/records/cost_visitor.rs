//! Source: `Compiler/src/CostModel.cpp:103-419`

use crate::enums::type_constant_folding::Type;
use crate::functions::always_terminates::always_terminates;
use crate::functions::get_trip_count::get_trip_count;
use crate::functions::is_constant_false::is_constant_false;
use crate::functions::is_constant_true::is_constant_true;
use crate::records::constant::Constant;
use crate::records::cost::Cost;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_constant_bool::AstExprConstantBool;
use nux_luau_ast::records::ast_expr_constant_integer::AstExprConstantInteger;
use nux_luau_ast::records::ast_expr_constant_nil::AstExprConstantNil;
use nux_luau_ast::records::ast_expr_constant_number::AstExprConstantNumber;
use nux_luau_ast::records::ast_expr_constant_string::AstExprConstantString;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_group::AstExprGroup;
use nux_luau_ast::records::ast_expr_if_else::AstExprIfElse;
use nux_luau_ast::records::ast_expr_index_expr::AstExprIndexExpr;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_expr_instantiate::AstExprInstantiate;
use nux_luau_ast::records::ast_expr_interp_string::AstExprInterpString;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_ast::records::ast_expr_type_assertion::AstExprTypeAssertion;
use nux_luau_ast::records::ast_expr_unary::AstExprUnary;
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_stat::AstStat;
use nux_luau_ast::records::ast_stat_assign::AstStatAssign;
use nux_luau_ast::records::ast_stat_block::AstStatBlock;
use nux_luau_ast::records::ast_stat_compound_assign::AstStatCompoundAssign;
use nux_luau_ast::records::ast_stat_continue::AstStatContinue;
use nux_luau_ast::records::ast_stat_for::AstStatFor;
use nux_luau_ast::records::ast_stat_for_in::AstStatForIn;
use nux_luau_ast::records::ast_stat_if::AstStatIf;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_ast::records::ast_stat_repeat::AstStatRepeat;
use nux_luau_ast::records::ast_stat_while::AstStatWhile;
use nux_luau_ast::records::ast_visitor::AstVisitor;
use nux_luau_ast::rtti::ast_node_is;
use nux_luau_ast::visit::ast_stat_visit;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

#[derive(Debug)]
pub struct CostVisitor<'a> {
    pub(crate) builtins: &'a DenseHashMap<*mut AstExprCall, i32>,
    pub(crate) constants: &'a DenseHashMap<*mut AstExpr, Constant>,
    pub(crate) vars: DenseHashMap<*mut AstLocal, u64>,
    pub(crate) result: Cost,
}

impl<'a> CostVisitor<'a> {
    #[allow(clippy::self_named_constructors)]
    pub fn cost_visitor(
        builtins: &'a DenseHashMap<*mut AstExprCall, i32>,
        constants: &'a DenseHashMap<*mut AstExpr, Constant>,
    ) -> Self {
        Self {
            builtins,
            constants,
            vars: DenseHashMap::new(core::ptr::null_mut()),
            result: Cost::default(),
        }
    }
}

impl CostVisitor<'_> {
    pub(crate) fn assign(&mut self, expr: *mut AstExpr) {
        unsafe {
            if expr.is_null() {
                return;
            }

            let expr_local = nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(
                expr as *mut nux_luau_ast::records::ast_node::AstNode,
            );
            if expr_local.is_null() {
                return;
            }

            let local = (*expr_local).local;
            if local.is_null() {
                return;
            }

            let key = &local;
            if let Some(found) = self.vars.find_mut(key) {
                *found = 0;
            }
        }
    }

    pub fn get_number(&self, node: *mut AstExpr, result: &mut f64) -> bool {
        if let Some(constant) = self.constants.find(&node) {
            if constant.r#type == Type::Type_Number {
                *result = constant.data.as_number();
                return true;
            }
        }
        false
    }

    pub fn loop_item(&mut self, body: *mut AstStatBlock, iter_cost: Cost, factor: i32) {
        let before = self.result;

        self.result = Cost::default();

        if !body.is_null() {
            self.visit_ast_stat_block(body as *mut core::ffi::c_void);
        }

        self.result =
            before.operator_add(&self.result.operator_add(&iter_cost).operator_mul(factor));
    }

    pub fn model(&mut self, node: *mut AstExpr) -> Cost {
        if self.constants.find(&node).is_some() {
            return Cost::new(0, Cost::kLiteral);
        }

        let node_ptr = node as *mut nux_luau_ast::records::ast_node::AstNode;

        if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprGroup>(node_ptr).as_mut() }
        {
            self.model(expr.expr)
        } else if nux_luau_ast::rtti::ast_node_is::<AstExprConstantNil>(node_ptr)
            || nux_luau_ast::rtti::ast_node_is::<AstExprConstantBool>(node_ptr)
            || nux_luau_ast::rtti::ast_node_is::<AstExprConstantNumber>(node_ptr)
            || nux_luau_ast::rtti::ast_node_is::<AstExprConstantString>(node_ptr)
            || nux_luau_ast::rtti::ast_node_is::<AstExprConstantInteger>(node_ptr)
        {
            Cost::new(0, Cost::kLiteral)
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(node_ptr).as_mut() }
        {
            let constant = self.vars.find(&expr.local).copied().unwrap_or(0);
            Cost::new(0, constant)
        } else if nux_luau_ast::rtti::ast_node_is::<AstExprGlobal>(node_ptr) {
            Cost::new(1, 0)
        } else if nux_luau_ast::rtti::ast_node_is::<AstExprVarargs>(node_ptr) {
            Cost::new(3, 0)
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprCall>(node_ptr).as_mut() }
        {
            let bfid = self.builtins.find(&(expr as *mut AstExprCall));
            let builtin = bfid.copied().unwrap_or(0)
                != nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction::LBF_NONE
                    as i32;
            let builtin_short = builtin && expr.args.size <= 3;

            let mut cost = Cost::new(if builtin { 2 } else { 3 }, 0);

            if !builtin {
                cost = cost.add(&self.model(expr.func));
            }

            for arg in expr.args.iter() {
                let ac = self.model(*arg);
                let arg_cost = if ac.model == 0 && !builtin_short {
                    Cost::new(1, 0)
                } else {
                    ac
                };
                cost = cost.add(&arg_cost);
            }

            cost
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprIndexName>(node_ptr).as_mut() }
        {
            self.model(expr.expr).add(&Cost::new(1, 0))
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprIndexExpr>(node_ptr).as_mut() }
        {
            self.model(expr.expr)
                .add(&self.model(expr.index))
                .add(&Cost::new(1, 0))
        } else if nux_luau_ast::rtti::ast_node_is::<AstExprFunction>(node_ptr) {
            Cost::new(10, 0)
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprTable>(node_ptr).as_mut() }
        {
            let mut cost = Cost::new(10, 0);

            for item in expr.items.iter() {
                if !item.key.is_null() {
                    cost = cost.add(&self.model(item.key));
                }

                cost = cost.add(&self.model(item.value));
                cost = cost.add(&Cost::new(1, 0));
            }

            cost
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprUnary>(node_ptr).as_mut() }
        {
            Cost::fold(&self.model(expr.expr), &Cost::new(0, Cost::kLiteral))
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprBinary>(node_ptr).as_mut() }
        {
            Cost::fold(&self.model(expr.left), &self.model(expr.right))
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprTypeAssertion>(node_ptr).as_mut() }
        {
            self.model(expr.expr)
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprIfElse>(node_ptr).as_mut() }
        {
            self.model(expr.condition)
                .add(&self.model(expr.true_expr))
                .add(&self.model(expr.false_expr))
                .add(&Cost::new(2, 0))
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprInterpString>(node_ptr).as_mut() }
        {
            let mut cost = Cost::new(3, 0);
            for inner_expression in expr.expressions.iter() {
                cost = cost.add(&self.model(*inner_expression));
            }
            cost
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprInstantiate>(node_ptr).as_mut() }
        {
            self.model(expr.expr)
        } else {
            nux_luau_common::LUAU_ASSERT!(false, "Unknown expression type");
            Cost::default()
        }
    }

    pub fn visit_ast_expr(&mut self, node: *mut AstExpr) -> bool {
        if node.is_null() {
            return false;
        }

        let cost = self.model(node);
        // C++ `result += model(node)` — saturating add that zeroes the constant mask.
        self.result.add_assign(&cost);

        false
    }

    pub fn visit_ast_stat_for(&mut self, node: *mut core::ffi::c_void) -> bool {
        unsafe {
            let stat_for: &mut AstStatFor = &mut *(node as *mut AstStatFor);

            // C++ `result += model(...)` uses Cost::operator+= (per-byte saturating add,
            // zeroes the constant mask). Raw u64 `+=` here both mis-tracked the constant
            // mask and overflowed once a multiplied loop cost approached u64::MAX.
            let c_from = self.model(stat_for.from);
            self.result.add_assign(&c_from);

            let c_to = self.model(stat_for.to);
            self.result.add_assign(&c_to);

            if !stat_for.step.is_null() {
                let c_step = self.model(stat_for.step);
                self.result.add_assign(&c_step);
            }

            let mut trip_count = -1;
            let mut from_val = 0.0;
            let mut to_val = 0.0;
            let mut step_val = 1.0;

            if self.get_number(stat_for.from, &mut from_val)
                && self.get_number(stat_for.to, &mut to_val)
                && (stat_for.step.is_null() || self.get_number(stat_for.step, &mut step_val))
            {
                trip_count = get_trip_count(from_val, to_val, step_val);
            }

            let factor = if trip_count < 0 { 3 } else { trip_count };
            self.loop_item(
                stat_for.body,
                Cost {
                    model: 1,
                    constant: 0,
                },
                factor,
            );
        }

        false
    }

    pub fn visit_ast_stat_for_in(&mut self, node: *mut core::ffi::c_void) -> bool {
        unsafe {
            let node = &*(node as *mut AstStatForIn);

            for expr_ptr in node.values.as_slice() {
                let cost = self.model(*expr_ptr);
                // C++ `result += model(...)` — saturating add (Cost::operator+=).
                self.result.add_assign(&cost);
            }

            self.loop_item(
                node.body,
                Cost {
                    model: 1,
                    constant: 0,
                },
                3,
            );
        }

        false
    }

    pub fn visit_ast_stat_while(&mut self, node: *mut core::ffi::c_void) -> bool {
        unsafe {
            let node = &*(node as *mut AstStatWhile);

            let condition = self.model(node.condition);
            // C++ `loop(node->body, condition)` uses the default factor of 3, not 1.
            self.loop_item(node.body, condition, 3);
        }

        false
    }

    pub fn visit_ast_stat_repeat(&mut self, node: *mut core::ffi::c_void) -> bool {
        unsafe {
            let node = &*(node as *mut AstStatRepeat);

            let condition = self.model(node.condition);

            // C++ `loop(node->body, condition)` uses the default factor of 3, not 1.
            self.loop_item(node.body, condition, 3);
        }

        false
    }

    pub fn visit_ast_stat_if(&mut self, node: *mut core::ffi::c_void) -> bool {
        unsafe {
            let node = &*(node as *mut AstStatIf);

            // C++ uses isConstantFalse/isConstantTrue (full truthiness over the constant
            // map), not getNumber — a folded boolean/string/nil condition must also prune
            // the dead branch. getNumber only recognised Type_Number and so over-modelled
            // const-conditional bodies (e.g. `if a == 1 then ...`).
            if is_constant_false(self.constants, node.condition) {
                if !node.elsebody.is_null() {
                    ast_stat_visit(node.elsebody, self);
                }
                return false;
            }

            if is_constant_true(self.constants, node.condition) {
                if !node.thenbody.is_null() {
                    ast_stat_visit(node.thenbody as *mut AstStat, self);
                }
                return false;
            }

            // unconditional 'else' may require a jump after the 'if' body
            // note: this ignores cases when 'then' always terminates and also assumes comparison requires an extra instruction which may be false
            let mut else_is_if = false;
            if !node.elsebody.is_null() {
                else_is_if = ast_node_is::<AstStatIf>(
                    &*(node.elsebody as *mut nux_luau_ast::records::ast_node::AstNode),
                );
            }

            let discount = if !node.elsebody.is_null() && !else_is_if {
                1
            } else {
                0
            };
            // C++ `result += 1 + (elsebody && !elsebody->is<AstStatIf>())` via operator+=.
            self.result
                .add_assign(&Cost::new(1i32.saturating_add(discount), 0));

            true
        }
    }

    pub fn visit_ast_stat_local(&mut self, node: *mut core::ffi::c_void) -> bool {
        unsafe {
            let node = &*(node as *mut AstStatLocal);

            for i in 0..node.values.len() {
                let expr_ptr = *node
                    .values
                    .as_slice()
                    .get(i)
                    .unwrap_or(&core::ptr::null_mut());
                let arg = self.model(expr_ptr);

                if arg.constant != 0 && i < node.vars.len() {
                    let var_ptr = *node
                        .vars
                        .as_slice()
                        .get(i)
                        .unwrap_or(&core::ptr::null_mut());
                    self.vars.try_insert(var_ptr, arg.constant);
                }

                self.result.operator_add_assign(&arg);
            }
        }

        false
    }

    pub fn visit_ast_stat_assign(&mut self, node: *mut core::ffi::c_void) -> bool {
        unsafe {
            let node = &*(node as *mut AstStatAssign);

            for i in 0..node.vars.len() {
                let var_ptr = *node
                    .vars
                    .as_slice()
                    .get(i)
                    .unwrap_or(&core::ptr::null_mut());
                self.assign(var_ptr);
            }

            let mut i = 0;
            while i < node.vars.len() || i < node.values.len() {
                let mut ac = Cost::default();
                if i < node.vars.len() {
                    let var_ptr = *node
                        .vars
                        .as_slice()
                        .get(i)
                        .unwrap_or(&core::ptr::null_mut());
                    ac = ac.add(&self.model(var_ptr));
                }
                if i < node.values.len() {
                    let val_ptr = *node
                        .values
                        .as_slice()
                        .get(i)
                        .unwrap_or(&core::ptr::null_mut());
                    ac = ac.add(&self.model(val_ptr));
                }

                // local->local or constant->local assignment is not free
                if ac.model == 0 {
                    self.result.operator_add_assign(&Cost::new(1, 0));
                } else {
                    self.result.operator_add_assign(&ac);
                }

                i = i.saturating_add(1);
            }
        }

        false
    }

    pub fn visit_ast_stat_compound_assign(&mut self, node: *mut core::ffi::c_void) -> bool {
        if node.is_null() {
            return true;
        }

        unsafe {
            let node = &*(node as *mut AstStatCompoundAssign);

            // assign(node->var)
            self.assign(node.var);

            // if lhs is not a local, setting it requires an extra table operation
            let is_local = ast_node_is::<AstExprLocal>(
                &*(node.var as *mut nux_luau_ast::records::ast_node::AstNode),
            );
            let cost_increment = if is_local { 1 } else { 2 };
            self.result
                .operator_add_assign(&Cost::new(cost_increment, 0));
        }

        true
    }

    pub fn visit_ast_stat_break(&mut self, _node: *mut core::ffi::c_void) -> bool {
        self.result.add_assign(&Cost::new(1, 0));
        false
    }

    pub fn visit_ast_stat_continue(&mut self, node: *mut core::ffi::c_void) -> bool {
        let _node = node as *mut AstStatContinue;
        self.result.add_assign(&Cost::new(1, 0));

        false
    }

    pub fn visit_ast_stat_block(&mut self, node: *mut core::ffi::c_void) -> bool {
        unsafe {
            if node.is_null() {
                return false;
            }

            let block = &*(node as *const AstStatBlock);

            for i in 0..block.body.size {
                let stat = *block.body.data.add(i);

                ast_stat_visit(stat, self);

                // C++ stops modelling a block once a statement unconditionally terminates
                // (return/break/continue, or an if whose branches all terminate); the rest
                // is dead. The placeholder always-false here over-counted post-return code.
                if always_terminates(self.constants, stat) {
                    break;
                }
            }
        }

        false
    }
}

// The CostVisitor's accumulation lives in the inherent visit_ast_* methods (one
// per CostModel.cpp visit() override). The AstVisitor trait dispatch must delegate
// to them; returning false here (as the original stubs did) skipped ALL cost
// accumulation, so every function modelled to cost 0 and loops always unrolled.
// Statement kinds C++ doesn't override (return/expr/function/...) fall through to
// the trait defaults (descend), and their child expressions are charged via
// visit_expr -> visit_ast_expr -> model().
impl AstVisitor for CostVisitor<'_> {
    fn visit_expr(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr(node as *mut AstExpr)
    }

    fn visit_stat_for(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_for(node)
    }

    fn visit_stat_for_in(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_for_in(node)
    }

    fn visit_stat_while(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_while(node)
    }

    fn visit_stat_repeat(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_repeat(node)
    }

    fn visit_stat_if(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_if(node)
    }

    fn visit_stat_local(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_local(node)
    }

    fn visit_stat_assign(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_assign(node)
    }

    fn visit_stat_compound_assign(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_compound_assign(node)
    }

    fn visit_stat_break(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_break(node)
    }

    fn visit_stat_continue(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_continue(node)
    }

    fn visit_stat_block(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_stat_block(node)
    }
}
