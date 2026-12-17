//! Source: `Compiler/src/CostModel.cpp:103-419`

use crate::enums::type_constant_folding::Type;
use crate::functions::always_terminates::always_terminates;
use crate::functions::get_trip_count::get_trip_count;
use crate::functions::is_constant_false::is_constant_false;
use crate::functions::is_constant_true::is_constant_true;
use crate::records::constant::Constant;
use crate::records::cost::Cost;
use nux_luau_ast::arena::{AstArena, BlockId, LocalId};
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_constant_bool::AstExprConstantBool;
use nux_luau_ast::records::ast_expr_constant_integer::AstExprConstantInteger;
use nux_luau_ast::records::ast_expr_constant_nil::AstExprConstantNil;
use nux_luau_ast::records::ast_expr_constant_number::AstExprConstantNumber;
use nux_luau_ast::records::ast_expr_constant_string::AstExprConstantString;
use nux_luau_ast::records::ast_expr_error::AstExprError;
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
use nux_luau_ast::records::ast_stat::{AstStatKind, AstStatNode};
use nux_luau_ast::records::ast_stat_assign::AstStatAssign;
use nux_luau_ast::records::ast_stat_block::AstStatBlock;
use nux_luau_ast::records::ast_stat_break::AstStatBreak;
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
use nux_luau_ast::visit::{ast_stat_block_visit, ast_stat_visit};
use nux_luau_common::records::dense_hash_map::DenseHashMap;

#[derive(Debug)]
pub struct CostVisitor<'a> {
    pub(crate) arena: &'a AstArena,
    pub(crate) builtins: &'a DenseHashMap<*mut AstExprCall, i32>,
    pub(crate) constants: &'a DenseHashMap<*mut AstExpr, Constant>,
    pub(crate) vars: DenseHashMap<LocalId, u64>,
    pub(crate) result: Cost,
}

impl<'a> CostVisitor<'a> {
    #[allow(clippy::self_named_constructors)]
    pub fn cost_visitor(
        arena: &'a AstArena,
        builtins: &'a DenseHashMap<*mut AstExprCall, i32>,
        constants: &'a DenseHashMap<*mut AstExpr, Constant>,
    ) -> Self {
        Self {
            arena,
            builtins,
            constants,
            vars: DenseHashMap::new(LocalId::NONE),
            result: Cost::default(),
        }
    }
}

impl CostVisitor<'_> {
    pub(crate) fn assign(&mut self, expr: *mut AstExpr) {
        if expr.is_null() {
            return;
        }

        let local = unsafe {
            let expr_local = nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(
                expr as *mut nux_luau_ast::records::ast_node::AstNode,
            );
            if expr_local.is_null() {
                return;
            }
            (*expr_local).local
        };

        if local.is_none() {
            return;
        }

        if let Some(found) = self.vars.find_mut(&local) {
            *found = 0;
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

    pub fn loop_item(&mut self, body: BlockId, iter_cost: Cost, factor: i32) {
        let before = self.result;

        self.result = Cost::default();

        if let Some(&body_block) = self.arena.block(body) {
            self.visit_ast_stat_block(&body_block);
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
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprGroup>(node_ptr).as_ref() }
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
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(node_ptr).as_ref() }
        {
            let constant = self.vars.find(&expr.local).copied().unwrap_or(0);
            Cost::new(0, constant)
        } else if nux_luau_ast::rtti::ast_node_is::<AstExprGlobal>(node_ptr) {
            Cost::new(1, 0)
        } else if nux_luau_ast::rtti::ast_node_is::<AstExprVarargs>(node_ptr) {
            Cost::new(3, 0)
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprCall>(node_ptr).as_ref() }
        {
            let bfid = self
                .builtins
                .find(&(core::ptr::from_ref(expr) as *mut AstExprCall));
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
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprIndexName>(node_ptr).as_ref() }
        {
            self.model(expr.expr).add(&Cost::new(1, 0))
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprIndexExpr>(node_ptr).as_ref() }
        {
            self.model(expr.expr)
                .add(&self.model(expr.index))
                .add(&Cost::new(1, 0))
        } else if nux_luau_ast::rtti::ast_node_is::<AstExprFunction>(node_ptr) {
            Cost::new(10, 0)
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprTable>(node_ptr).as_ref() }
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
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprUnary>(node_ptr).as_ref() }
        {
            Cost::fold(&self.model(expr.expr), &Cost::new(0, Cost::kLiteral))
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprBinary>(node_ptr).as_ref() }
        {
            Cost::fold(&self.model(expr.left), &self.model(expr.right))
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprTypeAssertion>(node_ptr).as_ref() }
        {
            self.model(expr.expr)
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprIfElse>(node_ptr).as_ref() }
        {
            self.model(expr.condition)
                .add(&self.model(expr.true_expr))
                .add(&self.model(expr.false_expr))
                .add(&Cost::new(2, 0))
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprInterpString>(node_ptr).as_ref() }
        {
            let mut cost = Cost::new(3, 0);
            for inner_expression in expr.expressions.iter() {
                cost = cost.add(&self.model(*inner_expression));
            }
            cost
        } else if let Some(expr) =
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprInstantiate>(node_ptr).as_ref() }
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

    pub fn visit_ast_stat_for(&mut self, stat_for: &AstStatFor) -> bool {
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

        false
    }

    pub fn visit_ast_stat_for_in(&mut self, node: &AstStatForIn) -> bool {
        for &expr_ptr in node.values.as_slice() {
            let cost = self.model(expr_ptr);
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

        false
    }

    pub fn visit_ast_stat_while(&mut self, node: &AstStatWhile) -> bool {
        let condition = self.model(node.condition);
        // C++ `loop(node->body, condition)` uses the default factor of 3, not 1.
        self.loop_item(node.body, condition, 3);

        false
    }

    pub fn visit_ast_stat_repeat(&mut self, node: &AstStatRepeat) -> bool {
        let condition = self.model(node.condition);

        // C++ `loop(node->body, condition)` uses the default factor of 3, not 1.
        self.loop_item(node.body, condition, 3);

        false
    }

    pub fn visit_ast_stat_if(&mut self, node: &AstStatIf) -> bool {
        // C++ uses isConstantFalse/isConstantTrue (full truthiness over the constant
        // map), not getNumber — a folded boolean/string/nil condition must also prune
        // the dead branch. getNumber only recognised Type_Number and so over-modelled
        // const-conditional bodies (e.g. `if a == 1 then ...`).
        if is_constant_false(self.constants, node.condition) {
            if node.elsebody.is_some() {
                let arena = self.arena;
                ast_stat_visit(arena, node.elsebody, self);
            }
            return false;
        }
        if is_constant_true(self.constants, node.condition) {
            if node.thenbody.is_some() {
                let arena = self.arena;
                ast_stat_block_visit(arena, node.thenbody, self);
            }
            return false;
        }

        // unconditional 'else' may require a jump after the 'if' body
        // note: this ignores cases when 'then' always terminates and also assumes comparison requires an extra instruction which may be false
        let else_is_if = matches!(
            self.arena.stat(node.elsebody).map(|n| n.kind),
            Some(AstStatKind::If(_))
        );

        let discount = if node.elsebody.is_some() && !else_is_if {
            1
        } else {
            0
        };
        // C++ `result += 1 + (elsebody && !elsebody->is<AstStatIf>())` via operator+=.
        self.result
            .add_assign(&Cost::new(1i32.saturating_add(discount), 0));

        true
    }

    pub fn visit_ast_stat_local(&mut self, node: &AstStatLocal) -> bool {
        let vars = self.arena.locals(node.vars);
        for (i, &expr_ptr) in node.values.as_slice().iter().enumerate() {
            let arg = self.model(expr_ptr);

            if arg.constant != 0 {
                if let Some(&var_id) = vars.get(i) {
                    self.vars.try_insert(var_id, arg.constant);
                }
            }

            self.result.operator_add_assign(&arg);
        }

        false
    }

    pub fn visit_ast_stat_assign(&mut self, node: &AstStatAssign) -> bool {
        let vars = node.vars.as_slice();
        let values = node.values.as_slice();

        for &var_ptr in vars {
            self.assign(var_ptr);
        }

        let count = vars.len().max(values.len());
        for i in 0..count {
            let mut ac = Cost::default();
            if let Some(&var_ptr) = vars.get(i) {
                ac = ac.add(&self.model(var_ptr));
            }
            if let Some(&val_ptr) = values.get(i) {
                ac = ac.add(&self.model(val_ptr));
            }

            // local->local or constant->local assignment is not free
            if ac.model == 0 {
                self.result.operator_add_assign(&Cost::new(1, 0));
            } else {
                self.result.operator_add_assign(&ac);
            }
        }

        false
    }

    pub fn visit_ast_stat_compound_assign(&mut self, node: &AstStatCompoundAssign) -> bool {
        // assign(node->var)
        self.assign(node.var);

        // if lhs is not a local, setting it requires an extra table operation
        let is_local =
            ast_node_is::<AstExprLocal>(node.var as *mut nux_luau_ast::records::ast_node::AstNode);
        let cost_increment = if is_local { 1 } else { 2 };
        self.result
            .operator_add_assign(&Cost::new(cost_increment, 0));

        true
    }

    pub fn visit_ast_stat_break(&mut self, _node: &AstStatBreak) -> bool {
        self.result.add_assign(&Cost::new(1, 0));
        false
    }

    pub fn visit_ast_stat_continue(&mut self, _node: &AstStatContinue) -> bool {
        self.result.add_assign(&Cost::new(1, 0));

        false
    }

    pub fn visit_ast_stat_block(&mut self, block: &AstStatBlock) -> bool {
        let arena = self.arena;
        for &stat in arena.stats(block.body) {
            ast_stat_visit(arena, stat, self);

            // C++ stops modelling a block once a statement unconditionally terminates
            // (return/break/continue, or an if whose branches all terminate); the rest
            // is dead. The placeholder always-false here over-counted post-return code.
            if always_terminates(arena, self.constants, stat) {
                break;
            }
        }

        false
    }
}

macro_rules! cost_visitor_expr_hooks {
    ($($method:ident => $ty:ty),* $(,)?) => {
        $(
            fn $method(&mut self, node: &$ty) -> bool {
                // Concrete-node reference retains provenance over the full concrete
                // `AstExpr*` struct (unlike `&node.base` in `visit_expr`), so
                // `model`'s read-only RTTI downcasts stay within provenance bounds.
                self.visit_ast_expr(core::ptr::from_ref(node) as *mut AstExpr)
            }
        )*
    };
}

// The CostVisitor's accumulation lives in the inherent visit_ast_* methods (one
// per CostModel.cpp visit() override). The AstVisitor trait dispatch must delegate
// to them; returning false here (as the original stubs did) skipped ALL cost
// accumulation, so every function modelled to cost 0 and loops always unrolled.
// Statement kinds C++ doesn't override (return/expr/function/...) fall through to
// the trait defaults (descend), and their child expressions are charged via
// visit_expr_* -> visit_ast_expr -> model().
impl AstVisitor for CostVisitor<'_> {
    cost_visitor_expr_hooks!(
        visit_expr_group => AstExprGroup,
        visit_expr_constant_nil => AstExprConstantNil,
        visit_expr_constant_bool => AstExprConstantBool,
        visit_expr_constant_number => AstExprConstantNumber,
        visit_expr_constant_integer => AstExprConstantInteger,
        visit_expr_constant_string => AstExprConstantString,
        visit_expr_local => AstExprLocal,
        visit_expr_global => AstExprGlobal,
        visit_expr_varargs => AstExprVarargs,
        visit_expr_call => AstExprCall,
        visit_expr_index_name => AstExprIndexName,
        visit_expr_index_expr => AstExprIndexExpr,
        visit_expr_function => AstExprFunction,
        visit_expr_table => AstExprTable,
        visit_expr_unary => AstExprUnary,
        visit_expr_binary => AstExprBinary,
        visit_expr_type_assertion => AstExprTypeAssertion,
        visit_expr_if_else => AstExprIfElse,
        visit_expr_interp_string => AstExprInterpString,
        visit_expr_instantiate => AstExprInstantiate,
        visit_expr_error => AstExprError,
    );

    fn visit_stat_for(&mut self, _node: &AstStatNode, stat: &AstStatFor) -> bool {
        self.visit_ast_stat_for(stat)
    }

    fn visit_stat_for_in(&mut self, _node: &AstStatNode, stat: &AstStatForIn) -> bool {
        self.visit_ast_stat_for_in(stat)
    }

    fn visit_stat_while(&mut self, _node: &AstStatNode, stat: &AstStatWhile) -> bool {
        self.visit_ast_stat_while(stat)
    }

    fn visit_stat_repeat(&mut self, _node: &AstStatNode, stat: &AstStatRepeat) -> bool {
        self.visit_ast_stat_repeat(stat)
    }

    fn visit_stat_if(&mut self, _node: &AstStatNode, stat: &AstStatIf) -> bool {
        self.visit_ast_stat_if(stat)
    }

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

    fn visit_stat_break(&mut self, _node: &AstStatNode, stat: &AstStatBreak) -> bool {
        self.visit_ast_stat_break(stat)
    }

    fn visit_stat_continue(&mut self, _node: &AstStatNode, stat: &AstStatContinue) -> bool {
        self.visit_ast_stat_continue(stat)
    }

    fn visit_stat_block(&mut self, _node: &AstStatNode, stat: &AstStatBlock) -> bool {
        self.visit_ast_stat_block(stat)
    }
}
